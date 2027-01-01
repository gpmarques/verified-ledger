use super::{
    amount, deletions, index, operation, pause, poll, ready, replace_one, size, Reference, OPS,
};
use ephyra::{Gen, GenExt, Source};
use ledger_client::{
    ApplyOutcome, CasResult, ClientError, Config, InMemoryStore, LedgerClient, LedgerStore,
    StoreError,
};
use ledger_core::{AccountRecord, Op};
use std::sync::Mutex;
use std::task::Poll;

const CLIENTS: usize = 3;

#[derive(Clone, Debug, PartialEq, Eq)]
struct Wave {
    order: usize,
    calls: [Option<u8>; CLIENTS],
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Interleaving {
    balance: u64,
    catalog: [Op; OPS],
    budgets: [usize; CLIENTS],
    waves: Vec<Wave>,
}

#[ephyra::generator]
fn shared_support(trace: &Interleaving) -> bool {
    trace.waves.len() <= 32
        && trace
            .budgets
            .iter()
            .all(|budget| (1..=CLIENTS).contains(budget))
        && trace.waves.iter().all(|wave| {
            wave.order < CLIENTS && wave.calls.iter().flatten().all(|&id| usize::from(id) < OPS)
        })
}

fn wave(s: &mut Source) -> Wave {
    Wave {
        order: s.index(CLIENTS),
        calls: std::array::from_fn(|_| s.bool_with(0.8).then(|| index(s))),
    }
}

#[ephyra::shrinker]
fn shrink(trace: &Interleaving) -> Vec<Interleaving> {
    deletions(&trace.waves)
        .map(|waves| Interleaving {
            waves,
            ..trace.clone()
        })
        .chain(trace.waves.iter().enumerate().flat_map(|(i, wave)| {
            wave.calls.iter().enumerate().filter_map(move |(j, id)| {
                id.map(|_| {
                    let mut shorter = trace.clone();
                    shorter.waves[i].calls[j] = None;
                    shorter
                })
            })
        }))
        .collect()
}

#[ephyra::generator(shared_support)]
fn interleavings() -> impl Gen<Value = Interleaving> {
    (|s: &mut Source| Interleaving {
        balance: amount(s),
        catalog: std::array::from_fn(|_| operation(s)),
        budgets: std::array::from_fn(|_| s.int(1..=CLIENTS)),
        waves: (0..size(s)).map(|_| wave(s)).collect(),
    })
    .with_shrink(shrink)
    .with_mutate(|trace, s| {
        let mut next = trace.clone();
        match s.int(0..=3) {
            0 => next.balance = amount(s),
            1 => next.catalog[s.index(OPS)] = operation(s),
            2 => next.budgets[s.index(CLIENTS)] = s.int(1..=CLIENTS),
            _ => replace_one(s, &mut next.waves, wave),
        }
        next
    })
}

#[derive(Clone, Copy, Default)]
struct Progress {
    reads: usize,
    version: u64,
    conflicts: usize,
}

struct Overlap<'a> {
    shared: &'a InMemoryStore,
    progress: &'a Mutex<Progress>,
}

impl LedgerStore for Overlap<'_> {
    async fn get(&self) -> Result<AccountRecord, StoreError> {
        let record = self.shared.get().await?;
        {
            let mut progress = self.progress.try_lock().unwrap();
            progress.reads += 1;
            progress.version = record.version;
        }
        // Let other clients read the same version before any can attempt a CAS.
        pause().await;
        Ok(record)
    }

    async fn cas(&self, version: u64, next: AccountRecord) -> Result<CasResult, StoreError> {
        // Both store calls complete in this poll, before another client can write.
        let before = self.shared.get().await?.version;
        let result = self.shared.cas(version, next).await?;
        if result == CasResult::Conflict {
            assert!(version < before, "CAS conflicted without a competing write");
            self.progress.try_lock().unwrap().conflicts += 1;
        }
        Ok(result)
    }
}

#[ephyra::test(gen = interleavings(), tests = 256)]
fn overlapping_clients_match_reference(trace: Interleaving) {
    let shared = InMemoryStore::new(trace.balance);
    let progress: [_; CLIENTS] = std::array::from_fn(|_| Mutex::new(Progress::default()));
    let clients: [_; CLIENTS] = std::array::from_fn(|i| {
        LedgerClient::new(
            Overlap {
                shared: &shared,
                progress: &progress[i],
            },
            Config::new(trace.budgets[i]).unwrap(),
        )
    });
    let mut history = vec![Reference::new(trace.balance, 0)];
    for wave in trace.waves {
        let mut calls: Vec<_> = (0..CLIENTS)
            .map(|i| (wave.order + i) % CLIENTS)
            .filter_map(|i| {
                let id = wave.calls[i]?;
                *progress[i].try_lock().unwrap() = Progress::default();
                let op = trace.catalog[usize::from(id)];
                let id = u64::from(id);
                Some((i, id, op, Some(Box::pin(clients[i].apply(id, op)))))
            })
            .collect();
        let mut results = Vec::new();
        for _ in 0..=CLIENTS {
            for (i, id, op, future) in &mut calls {
                if let Some(in_flight) = future {
                    if let Poll::Ready(result) = poll(in_flight.as_mut()) {
                        let Progress {
                            reads,
                            version,
                            conflicts,
                        } = *progress[*i].try_lock().unwrap();
                        let budget = trace.budgets[*i];
                        assert!((1..=budget).contains(&reads));
                        if result == Err(ClientError::RetriesExhausted) {
                            assert_eq!(reads, budget);
                            assert_eq!(conflicts, budget);
                        }
                        results.push((*id, *op, version as usize, result));
                        *future = None;
                    }
                }
            }
        }
        assert_eq!(results.len(), calls.len(), "client stopped making progress");
        let last = ready(shared.get()).unwrap();
        let base = history.len() - 1;
        for &id in &last.applied_ops[base..] {
            let op = trace.catalog[id as usize];
            history.push(history.last().unwrap().propose(id, op).unwrap().unwrap());
        }
        assert_eq!(last, history.last().unwrap().0);

        let mut applied = Vec::new();
        for (id, op, read, result) in results {
            assert!((base..history.len()).contains(&read));
            let proposed = history[read].propose(id, op);
            if result == Err(ClientError::RetriesExhausted) {
                assert!(matches!(proposed, Ok(Some(_))));
                continue;
            }
            let expected = match proposed {
                Err(reason) => ApplyOutcome::Rejected(reason),
                Ok(None) => ApplyOutcome::AlreadyApplied {
                    current_balance: history[read].0.balance,
                    version: history[read].0.version,
                },
                Ok(Some(next)) => {
                    assert_eq!(next.0, history[read + 1].0);
                    applied.push((read, id));
                    ApplyOutcome::Applied {
                        new_balance: next.0.balance,
                        version: next.0.version,
                    }
                }
            };
            assert_eq!(result, Ok(expected));
        }
        applied.sort_unstable();
        assert_eq!(
            applied,
            (base..)
                .zip(last.applied_ops[base..].iter().copied())
                .collect::<Vec<_>>()
        );
    }
}
