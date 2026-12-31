use super::*;
use std::collections::VecDeque;
use std::sync::Mutex;

fn run<F: Future<Output = ()>>(body: impl Fn() -> F + Send + Sync + 'static) {
    #[cfg(feature = "shuttle")]
    shuttle::check(move || shuttle::future::block_on(body()));
    #[cfg(not(feature = "shuttle"))]
    tokio::runtime::Builder::new_current_thread()
        .build()
        .unwrap()
        .block_on(body());
}

#[derive(Debug)]
enum Step {
    Get,
    GetTimeout,
    Cas,
    Conflict,
    TimeoutBeforeCommit,
    TimeoutAfterCommit,
}

struct ScriptedStore {
    store: InMemoryStore,
    steps: Mutex<VecDeque<Step>>,
}

impl ScriptedStore {
    fn client(steps: impl IntoIterator<Item = Step>, attempts: usize) -> LedgerClient<Self> {
        let store = Self {
            store: InMemoryStore::new(10),
            steps: Mutex::new(steps.into_iter().collect()),
        };
        LedgerClient::new(store, Config::new(attempts).unwrap())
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
        match self.step() {
            Step::Get => self.store.get().await,
            Step::GetTimeout => Err(StoreError::Timeout),
            step => panic!("expected get, got {step:?}"),
        }
    }

    async fn cas(
        &self,
        expected_version: u64,
        next: AccountRecord,
    ) -> Result<CasResult, StoreError> {
        match self.step() {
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
            Step::TimeoutAfterCommit => {
                assert_eq!(
                    self.store.cas(expected_version, next).await?,
                    CasResult::Applied
                );
                Err(StoreError::Timeout)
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
