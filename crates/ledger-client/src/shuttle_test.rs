use crate::{ApplyOutcome::*, Config, InMemoryStore, LedgerClient};
use ledger_core::{Op::*, RejectReason::InsufficientFunds};
use shuttle::{future::block_on, scheduler::RandomScheduler, sync::Arc, thread, Runner};

#[test]
fn shared_client_preserves_ledger_under_shuttle() {
    const INITIAL: u64 = 5;
    const SCHEDULES: usize = 256;
    let ops = [
        Deposit(8),
        Withdraw(3),
        Withdraw(2),
        Deposit(2),
        Withdraw(100),
    ];

    let scheduler = RandomScheduler::new_from_seed(0, SCHEDULES);
    let completed = Runner::new(scheduler, Default::default()).run(move || {
        let client = Arc::new(LedgerClient::new(
            InMemoryStore::new(INITIAL),
            Config::new(8).unwrap(),
        ));
        let threads = [[0, 1, 4], [1, 3, 0], [2, 0, 1]].map(|ids| {
            let client = client.clone();
            thread::spawn(move || {
                ids.map(|id| (id, block_on(client.apply(id as u64, ops[id])).unwrap()))
            })
        });
        let mut writes = Vec::new();
        let mut reads = Vec::new();
        for thread in threads {
            let mut observed_version = 0;
            for (id, outcome) in thread.join().unwrap() {
                let version = match outcome {
                    Applied {
                        new_balance,
                        version,
                    } => {
                        writes.push((version, id, new_balance));
                        version
                    }
                    AlreadyApplied {
                        current_balance,
                        version,
                    } => {
                        reads.push((version, id, current_balance));
                        version
                    }
                    Rejected(reason) => {
                        assert_eq!((id, reason), (4, InsufficientFunds));
                        continue;
                    }
                };
                assert!(version >= observed_version);
                observed_version = version;
            }
        }

        writes.sort_unstable();
        assert_eq!(writes.len(), 4);
        let mut balance = INITIAL;
        let mut versions = [None; 4];
        for (i, &(version, id, reported)) in writes.iter().enumerate() {
            assert_eq!(version, i as u64 + 1);
            assert_eq!(
                versions[id].replace(version),
                None,
                "op {id} committed twice"
            );
            balance = match ops[id] {
                Deposit(amount) => balance.checked_add(amount),
                Withdraw(amount) => balance.checked_sub(amount),
            }
            .unwrap();
            assert_eq!(reported, balance);
        }
        for (version, id, reported) in reads {
            assert!(versions[id].unwrap() <= version);
            assert_eq!(writes[version as usize - 1].2, reported);
        }
        // Read the shared client's final record through deduplication, not a second store handle.
        for (id, op) in ops.into_iter().take(4).enumerate() {
            assert_eq!(
                block_on(client.apply(id as u64, op)),
                Ok(AlreadyApplied {
                    current_balance: balance,
                    version: 4,
                })
            );
        }
    });
    assert_eq!(completed, SCHEDULES);
    println!("Shuttle passed {completed} schedules");
}
