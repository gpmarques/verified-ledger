use super::{amount, deletions, index, operation, poll, replace_one, size, Reference, MAX, OPS};
use ephyra::{Gen, GenExt, Source};
use ledger_client::{
    ApplyOutcome, CasResult, ClientError, Config, LedgerClient, LedgerStore, StoreError,
};
use ledger_core::{AccountRecord, Op};
use std::collections::VecDeque;
use std::future::pending;
use std::sync::Mutex;
use std::task::Poll;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Fault {
    Ok,
    Conflict,
    TimeoutBeforeCommit,
    TimeoutAfterCommit,
    DelayedLateCommit,
    GetTimeout,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Cut {
    None,
    Get,
    BeforeSend,
    BeforeCommit,
    AfterCommit,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Attempt {
    fault: Fault,
    cut: Cut,
}

const CLEAN: Attempt = Attempt {
    fault: Fault::Ok,
    cut: Cut::None,
};

#[derive(Clone, Debug, PartialEq, Eq)]
struct Call {
    id: u8,
    attempts: Vec<Attempt>,
    before_poll: bool,
    release_early: bool,
    retry_first: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct Schedule {
    balance: u64,
    catalog: [Op; OPS],
    calls: Vec<Call>,
}

#[ephyra::generator]
fn fault_support(schedule: &Schedule) -> bool {
    schedule.calls.len() <= 32
        && schedule
            .calls
            .iter()
            .all(|call| usize::from(call.id) < OPS && (1..=5).contains(&call.attempts.len()))
}

fn draw_call(s: &mut Source) -> Call {
    use Fault::*;
    Call {
        id: index(s),
        attempts: (0..s.int(1..=5))
            .map(|_| Attempt {
                fault: *s.pick(&[
                    Ok,
                    Conflict,
                    TimeoutBeforeCommit,
                    TimeoutAfterCommit,
                    DelayedLateCommit,
                    GetTimeout,
                ]),
                cut: if s.bool() {
                    Cut::None
                } else {
                    *s.pick(&[
                        Cut::Get,
                        Cut::BeforeSend,
                        Cut::BeforeCommit,
                        Cut::AfterCommit,
                    ])
                },
            })
            .collect(),
        before_poll: s.bool_with(0.1),
        release_early: s.bool(),
        retry_first: s.bool(),
    }
}

#[ephyra::shrinker]
fn shrink(schedule: &Schedule) -> Vec<Schedule> {
    deletions(&schedule.calls)
        .map(|calls| Schedule {
            calls,
            ..schedule.clone()
        })
        .chain(schedule.calls.iter().enumerate().flat_map(|(i, call)| {
            deletions(&call.attempts)
                .filter(|attempts| !attempts.is_empty())
                .map(move |attempts| {
                    let mut smaller = schedule.clone();
                    smaller.calls[i].attempts = attempts;
                    smaller
                })
                .chain(call.retry_first.then(|| {
                    let mut smaller = schedule.clone();
                    smaller.calls[i].retry_first = false;
                    smaller
                }))
        }))
        .collect()
}

#[ephyra::generator(fault_support)]
fn fault_schedules() -> impl Gen<Value = Schedule> {
    (|s: &mut Source| Schedule {
        balance: amount(s),
        catalog: std::array::from_fn(|_| operation(s)),
        calls: (0..size(s)).map(|_| draw_call(s)).collect(),
    })
    .with_shrink(shrink)
    .with_mutate(|schedule, s| {
        let mut next = schedule.clone();
        match s.int(0..=2) {
            0 => next.balance = amount(s),
            1 => next.catalog[s.index(OPS)] = operation(s),
            _ => replace_one(s, &mut next.calls, draw_call),
        }
        next
    })
}

enum Read {
    Reply,
    Timeout,
    Pause,
}
enum Write {
    Reply,
    Conflict(AccountRecord),
    TimeoutBefore,
    TimeoutAfter,
    Late,
    PauseBeforeSend,
    PauseBeforeCommit { late: bool },
    PauseAfterCommit,
}

enum Request {
    Get {
        release: bool,
        answer: Read,
    },
    Cas {
        version: u64,
        next: AccountRecord,
        answer: Write,
    },
}

struct Transport(Mutex<Store>);
struct Store {
    record: AccountRecord,
    script: VecDeque<Request>,
    late: Vec<(u64, AccountRecord)>,
    sent: (usize, usize),
}

impl Store {
    fn commit(&mut self, version: u64, record: AccountRecord) -> CasResult {
        if self.record.version != version {
            return CasResult::Conflict;
        }
        self.record = record;
        CasResult::Applied
    }

    fn release(&mut self) {
        for (version, record) in std::mem::take(&mut self.late) {
            self.commit(version, record);
        }
    }
}

impl LedgerStore for &Transport {
    async fn get(&self) -> Result<AccountRecord, StoreError> {
        {
            let mut store = self.0.try_lock().unwrap();
            let Some(Request::Get { release, answer }) = store.script.pop_front() else {
                panic!("unexpected get");
            };
            store.sent.0 += 1;
            if release {
                store.release();
            }
            match answer {
                Read::Reply => return Ok(store.record.clone()),
                Read::Timeout => return Err(StoreError::Timeout),
                Read::Pause => {}
            }
        }
        pending().await
    }

    async fn cas(&self, version: u64, next: AccountRecord) -> Result<CasResult, StoreError> {
        {
            let mut store = self.0.try_lock().unwrap();
            let Some(Request::Cas {
                version: expected_version,
                next: expected,
                answer,
            }) = store.script.pop_front()
            else {
                panic!("unexpected cas");
            };
            assert_eq!(version, expected_version);
            assert_eq!(next, expected);
            if !matches!(answer, Write::PauseBeforeSend) {
                store.sent.1 += 1;
            }
            match answer {
                Write::Reply => return Ok(store.commit(version, next)),
                Write::Conflict(competing) => {
                    assert_eq!(store.commit(version, competing), CasResult::Applied);
                    return Ok(store.commit(version, next));
                }
                Write::TimeoutBefore => return Err(StoreError::Timeout),
                Write::TimeoutAfter => {
                    assert_eq!(store.commit(version, next), CasResult::Applied);
                    return Err(StoreError::Timeout);
                }
                Write::Late | Write::PauseBeforeCommit { late: true } => {
                    store.late.push((version, next));
                    if matches!(answer, Write::Late) {
                        return Err(StoreError::Timeout);
                    }
                }
                Write::PauseAfterCommit => {
                    assert_eq!(store.commit(version, next), CasResult::Applied)
                }
                Write::PauseBeforeSend | Write::PauseBeforeCommit { late: false } => {}
            }
        }
        pending().await
    }
}

type Outcome = Result<ApplyOutcome, ClientError>;

struct Harness<'a> {
    store: &'a Transport,
    model: Reference,
    late: Vec<(u64, Reference)>,
}

fn safe_op(balance: u64) -> Op {
    if balance == MAX {
        Op::Withdraw(1)
    } else {
        Op::Deposit(1)
    }
}

fn release(model: &mut Reference, late: &mut Vec<(u64, Reference)>) {
    for (version, next) in std::mem::take(late) {
        if model.0.version == version {
            *model = next;
        }
    }
}

impl Harness<'_> {
    fn schedule(
        &mut self,
        id: u64,
        op: Op,
        attempts: &[Attempt],
        release_early: bool,
        script: &mut Vec<Request>,
    ) -> Poll<Outcome> {
        use ApplyOutcome::*;
        for &Attempt { fault, cut } in attempts {
            if release_early {
                release(&mut self.model, &mut self.late);
            }
            let answer = match (cut, fault) {
                (Cut::Get, _) => Read::Pause,
                (_, Fault::GetTimeout) => Read::Timeout,
                _ => Read::Reply,
            };
            script.push(Request::Get {
                release: release_early,
                answer,
            });
            if matches!(cut, Cut::Get) {
                return Poll::Pending;
            }
            if matches!(fault, Fault::GetTimeout) {
                continue;
            }

            let version = self.model.0.version;
            let next = match self.model.propose(id, op) {
                Err(reason) => return Poll::Ready(Ok(Rejected(reason))),
                Ok(None) => {
                    return Poll::Ready(Ok(AlreadyApplied {
                        current_balance: self.model.0.balance,
                        version,
                    }))
                }
                Ok(Some(next)) => next,
            };
            let answer = match (cut, fault) {
                (Cut::BeforeSend, _) => Write::PauseBeforeSend,
                (Cut::BeforeCommit, _) => Write::PauseBeforeCommit {
                    late: fault == Fault::DelayedLateCommit,
                },
                (Cut::AfterCommit, Fault::Ok | Fault::TimeoutAfterCommit) => {
                    Write::PauseAfterCommit
                }
                (_, Fault::Ok) => Write::Reply,
                (_, Fault::Conflict) => {
                    // A conflict needs a real intervening write, not a spurious CAS reply.
                    self.model = self
                        .model
                        .propose(MAX - version, safe_op(self.model.0.balance))
                        .unwrap()
                        .unwrap();
                    Write::Conflict(self.model.0.clone())
                }
                (_, Fault::TimeoutBeforeCommit) => Write::TimeoutBefore,
                (_, Fault::TimeoutAfterCommit) => Write::TimeoutAfter,
                (_, Fault::DelayedLateCommit) => Write::Late,
                (_, Fault::GetTimeout) => unreachable!(),
            };
            let result = match answer {
                Write::Reply => Some(Poll::Ready(Ok(Applied {
                    new_balance: next.0.balance,
                    version: next.0.version,
                }))),
                Write::PauseBeforeSend
                | Write::PauseBeforeCommit { .. }
                | Write::PauseAfterCommit => Some(Poll::Pending),
                _ => None,
            };
            script.push(Request::Cas {
                version,
                next: next.0.clone(),
                answer,
            });
            match script.last().unwrap() {
                Request::Cas {
                    answer: Write::Reply | Write::TimeoutAfter | Write::PauseAfterCommit,
                    ..
                } => self.model = next,
                Request::Cas {
                    answer: Write::Late | Write::PauseBeforeCommit { late: true },
                    ..
                } => self.late.push((version, next)),
                _ => {}
            }
            if let Some(result) = result {
                return result;
            }
        }
        Poll::Ready(Err(ClientError::RetriesExhausted))
    }

    fn call(
        &mut self,
        client: &LedgerClient<&Transport>,
        id: u64,
        op: Op,
        attempts: &[Attempt],
        before_poll: bool,
        release_early: bool,
    ) {
        let mut script = Vec::new();
        let expected = if before_poll {
            Poll::Pending
        } else {
            self.schedule(id, op, attempts, release_early, &mut script)
        };
        let sent = {
            let mut store = self.store.0.try_lock().unwrap();
            let mut sent = store.sent;
            for request in &script {
                match request {
                    Request::Get { .. } => sent.0 += 1,
                    Request::Cas {
                        answer: Write::PauseBeforeSend,
                        ..
                    } => {}
                    Request::Cas { .. } => sent.1 += 1,
                }
            }
            store.script = script.into();
            sent
        };
        {
            let mut future = std::pin::pin!(client.apply(id, op));
            if !before_poll {
                assert_eq!(poll(future.as_mut()), expected);
            }
            self.check(sent);
        }
        self.check(sent);
    }

    fn check(&self, sent: (usize, usize)) {
        let actual = self.store.0.try_lock().unwrap();
        assert!(actual.script.is_empty());
        assert_eq!(actual.sent, sent);
        assert_eq!(actual.record, self.model.0);
        assert_eq!(actual.late.len(), self.late.len());
        for ((version, next), (expected_version, expected)) in actual.late.iter().zip(&self.late) {
            assert_eq!((version, next), (expected_version, &expected.0));
        }
    }

    fn release_late(&mut self) {
        let sent = {
            let mut actual = self.store.0.try_lock().unwrap();
            actual.release();
            actual.sent
        };
        release(&mut self.model, &mut self.late);
        self.check(sent);
    }
}

#[ephyra::test(gen = fault_schedules(), tests = 256)]
fn faults_and_cancellation_match_reference(schedule: Schedule) {
    let model = Reference::new(schedule.balance, 0);
    let store = Transport(Mutex::new(Store {
        record: model.0.clone(),
        script: VecDeque::new(),
        late: Vec::new(),
        sent: (0, 0),
    }));
    let mut harness = Harness {
        store: &store,
        model,
        late: Vec::new(),
    };
    for (i, call) in schedule.calls.into_iter().enumerate() {
        let op = schedule.catalog[usize::from(call.id)];
        let id = u64::from(call.id);
        let client = LedgerClient::new(&store, Config::new(call.attempts.len()).unwrap());
        harness.call(
            &client,
            id,
            op,
            &call.attempts,
            call.before_poll,
            call.release_early,
        );
        if call.release_early {
            harness.release_late();
        }
        // Both recoveries reuse the client whose future may have been dropped.
        let order = [call.retry_first, !call.retry_first];
        for (step, retry) in order.into_iter().enumerate() {
            if step == 1 {
                harness.release_late();
            }
            let (recovery_id, recovery_op) = if retry {
                (id, op)
            } else {
                ((OPS + i) as u64, safe_op(harness.model.0.balance))
            };
            harness.call(&client, recovery_id, recovery_op, &[CLEAN], false, false);
        }
    }
}
