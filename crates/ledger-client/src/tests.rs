use super::*;
use std::collections::VecDeque;
use std::future::pending;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Mutex;
use std::task::{Context, Poll, Waker};

fn run<F: Future<Output = ()>>(body: impl Fn() -> F + Send + Sync + 'static) {
    #[cfg(feature = "shuttle")]
    shuttle::check(move || shuttle::future::block_on(body()));
    #[cfg(not(feature = "shuttle"))]
    tokio::runtime::Builder::new_current_thread()
        .build()
        .unwrap()
        .block_on(body());
}

#[derive(Clone, Copy, Debug)]
enum Step {
    Get,
    GetTimeout,
    Cas,
    Conflict,
    TimeoutBeforeCommit,
    TimeoutAfterCommit,
    PendingGet,
    PendingBeforeSend,
    PendingBeforeCommit,
    PendingAfterCommit,
}

struct ScriptedStore {
    store: InMemoryStore,
    steps: Mutex<VecDeque<Step>>,
    reads: AtomicUsize,
    cas_sent: AtomicUsize,
}

impl ScriptedStore {
    fn client(steps: impl IntoIterator<Item = Step>, attempts: usize) -> LedgerClient<Self> {
        let store = Self {
            store: InMemoryStore::new(10),
            steps: Mutex::new(steps.into_iter().collect()),
            reads: AtomicUsize::new(0),
            cas_sent: AtomicUsize::new(0),
        };
        LedgerClient::new(store, Config::new(attempts).unwrap())
    }

    fn requests(&self) -> (usize, usize) {
        (
            self.reads.load(Ordering::Relaxed),
            self.cas_sent.load(Ordering::Relaxed),
        )
    }

    fn step(&self) -> Step {
        self.steps
            .lock()
            .unwrap()
            .pop_front()
            .expect("unexpected store call")
    }

    async fn assert_record(&self, balance: u64, applied_ops: &[u64]) {
        let record = self.store.get().await.unwrap();
        assert_eq!(record.balance, balance);
        assert_eq!(record.version, applied_ops.len() as u64);
        assert_eq!(record.applied_ops, applied_ops);
        assert!(
            self.steps.lock().unwrap().is_empty(),
            "unconsumed store calls"
        );
    }
}

impl LedgerStore for ScriptedStore {
    async fn get(&self) -> Result<AccountRecord, StoreError> {
        self.reads.fetch_add(1, Ordering::Relaxed);
        match self.step() {
            Step::Get => self.store.get().await,
            Step::GetTimeout => Err(StoreError::Timeout),
            Step::PendingGet => pending().await,
            step => panic!("expected get, got {step:?}"),
        }
    }

    async fn cas(
        &self,
        expected_version: u64,
        next: AccountRecord,
    ) -> Result<CasResult, StoreError> {
        let step = self.step();
        if matches!(step, Step::PendingBeforeSend) {
            return pending().await;
        }
        self.cas_sent.fetch_add(1, Ordering::Relaxed);
        match step {
            Step::Cas => self.store.cas(expected_version, next).await,
            Step::Conflict => {
                let record = self.store.get().await?;
                let Decision::Write(competing) = plan(&record, 99, Op::Deposit(1)) else {
                    panic!("expected a competing write");
                };
                assert_eq!(
                    self.store.cas(expected_version, competing).await?,
                    CasResult::Applied
                );
                self.store.cas(expected_version, next).await
            }
            Step::TimeoutBeforeCommit => Err(StoreError::Timeout),
            Step::PendingBeforeCommit => pending().await,
            step @ (Step::TimeoutAfterCommit | Step::PendingAfterCommit) => {
                assert_eq!(
                    self.store.cas(expected_version, next).await?,
                    CasResult::Applied
                );
                match step {
                    Step::TimeoutAfterCommit => Err(StoreError::Timeout),
                    _ => pending().await,
                }
            }
            step => panic!("expected cas, got {step:?}"),
        }
    }
}

#[test]
fn config_rejects_zero_retries() {
    assert_eq!(Config::new(0).unwrap_err(), ConfigError);
}

#[test]
fn retries_after_cas_conflict_and_succeeds() {
    run(|| async {
        use Step::*;
        let client = ScriptedStore::client([Get, Conflict, Get, Cas], 2);
        assert_eq!(
            client.apply(1, Op::Deposit(3)).await,
            Ok(ApplyOutcome::Applied {
                new_balance: 14,
                version: 2
            })
        );
        client.store.assert_record(14, &[99, 1]).await;
    });
}

#[test]
fn deduplicates_after_timeout_with_committed_write() {
    run(|| async {
        use Step::*;
        let client = ScriptedStore::client([Get, TimeoutAfterCommit, Get], 2);
        assert_eq!(
            client.apply(1, Op::Withdraw(7)).await,
            Ok(ApplyOutcome::AlreadyApplied {
                current_balance: 3,
                version: 1
            })
        );
        client.store.assert_record(3, &[1]).await;
    });
}

#[test]
fn retries_after_timeout_before_commit_and_succeeds() {
    run(|| async {
        use Step::*;
        let client = ScriptedStore::client([Get, TimeoutBeforeCommit, Get, Cas], 2);
        assert_eq!(
            client.apply(1, Op::Deposit(3)).await,
            Ok(ApplyOutcome::Applied {
                new_balance: 13,
                version: 1
            })
        );
        client.store.assert_record(13, &[1]).await;
    });
}

#[test]
fn returns_retries_exhausted_and_recovers_on_same_op_id() {
    run(|| async {
        use Step::*;
        let client = ScriptedStore::client([GetTimeout, Get, TimeoutAfterCommit, Get], 2);
        let op = Op::Deposit(3);
        assert_eq!(
            client.apply(1, op).await,
            Err(ClientError::RetriesExhausted)
        );
        assert_eq!(client.store.store.get().await.unwrap().applied_ops, [1]);
        assert_eq!(
            client.apply(1, op).await,
            Ok(ApplyOutcome::AlreadyApplied {
                current_balance: 13,
                version: 1
            })
        );
        client.store.assert_record(13, &[1]).await;
    });
}

#[test]
fn drop_apply_at_each_await_and_recover() {
    run(|| async {
        use Step::*;
        let cases = [
            ([].as_slice(), (0, 0), 10, [].as_slice()),
            ([PendingGet].as_slice(), (1, 0), 10, &[]),
            (&[Get, PendingBeforeSend], (1, 0), 10, &[]),
            (&[Get, PendingBeforeCommit], (1, 1), 10, &[]),
            (&[Get, PendingAfterCommit], (1, 1), 13, &[1]),
            (&[Get, TimeoutBeforeCommit, PendingGet], (2, 1), 10, &[]),
            (
                &[Get, Conflict, Get, PendingBeforeCommit],
                (2, 2),
                11,
                &[99],
            ),
        ];
        for (steps, (reads, cas_sent), balance, ids) in cases {
            let client = ScriptedStore::client(steps.iter().copied(), 2);
            let mut cx = Context::from_waker(Waker::noop());
            let mut attempt = Box::pin(client.apply(1, Op::Deposit(3)));
            if !steps.is_empty() {
                assert_eq!(attempt.as_mut().poll(&mut cx), Poll::Pending);
            }
            assert_eq!(client.store.requests(), (reads, cas_sent));
            client.store.assert_record(balance, ids).await;
            drop(attempt);
            client.store.assert_record(balance, ids).await;
            assert_eq!(
                client.store.requests(),
                (reads, cas_sent),
                "drop issued a new request"
            );

            client.store.steps.lock().unwrap().extend([Get, Cas]);
            let version = ids.len() as u64 + 1;
            assert_eq!(
                std::pin::pin!(client.apply(2, Op::Deposit(5))).poll(&mut cx),
                Poll::Ready(Ok(ApplyOutcome::Applied {
                    new_balance: balance + 5,
                    version,
                }))
            );
            let mut final_ids = ids.to_vec();
            final_ids.push(2);
            client.store.assert_record(balance + 5, &final_ids).await;

            let retry = if ids.contains(&1) {
                client.store.steps.lock().unwrap().push_back(Get);
                ApplyOutcome::AlreadyApplied {
                    current_balance: balance + 5,
                    version,
                }
            } else {
                client.store.steps.lock().unwrap().extend([Get, Cas]);
                final_ids.push(1);
                ApplyOutcome::Applied {
                    new_balance: balance + 8,
                    version: version + 1,
                }
            };
            assert_eq!(
                std::pin::pin!(client.apply(1, Op::Deposit(3))).poll(&mut cx),
                Poll::Ready(Ok(retry))
            );
            let committed = ids.contains(&1);
            client
                .store
                .assert_record(balance + if committed { 5 } else { 8 }, &final_ids)
                .await;
            assert_eq!(
                client.store.requests(),
                (reads + 2, cas_sent + if committed { 1 } else { 2 })
            );
        }
    });
}

#[test]
fn returns_rejected_without_writing() {
    run(|| async {
        let client = ScriptedStore::client([Step::Get], 1);
        assert_eq!(
            client.apply(1, Op::Withdraw(11)).await,
            Ok(ApplyOutcome::Rejected(RejectReason::InsufficientFunds))
        );
        client.store.assert_record(10, &[]).await;
    });
}
