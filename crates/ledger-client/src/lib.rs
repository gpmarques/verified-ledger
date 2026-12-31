#![forbid(unsafe_code)]

use ledger_core::{plan, AccountRecord, Decision, Op, RejectReason};
#[cfg(all(test, feature = "shuttle"))]
use shuttle::sync::Mutex;
use std::future::Future;
#[cfg(not(all(test, feature = "shuttle")))]
use std::sync::Mutex;
use std::sync::PoisonError;

#[derive(Debug)]
pub struct Config {
    max_retries: usize,
}

#[derive(Debug, PartialEq, Eq)]
pub struct ConfigError;

impl Config {
    /// Sets the total attempts per call, including the first.
    pub fn new(max_retries: usize) -> Result<Self, ConfigError> {
        if max_retries == 0 {
            return Err(ConfigError);
        }
        Ok(Self { max_retries })
    }
}

#[derive(Debug, PartialEq, Eq)]
pub enum StoreError {
    Timeout,
}

#[derive(Debug, PartialEq, Eq)]
pub enum CasResult {
    Applied,
    Conflict,
}

#[derive(Debug, PartialEq, Eq)]
pub enum ApplyOutcome {
    Applied { new_balance: u64, version: u64 },
    AlreadyApplied { current_balance: u64, version: u64 },
    Rejected(RejectReason),
}

#[derive(Debug, PartialEq, Eq)]
pub enum ClientError {
    RetriesExhausted,
}

pub trait LedgerStore {
    fn get(&self) -> impl Future<Output = Result<AccountRecord, StoreError>> + Send;

    fn cas(
        &self,
        expected_version: u64,
        next: AccountRecord,
    ) -> impl Future<Output = Result<CasResult, StoreError>> + Send;
}

pub struct InMemoryStore {
    record: Mutex<AccountRecord>,
}

impl InMemoryStore {
    pub fn new(initial_balance: u64) -> Self {
        Self {
            record: Mutex::new(AccountRecord::new(initial_balance)),
        }
    }
}

impl LedgerStore for InMemoryStore {
    async fn get(&self) -> Result<AccountRecord, StoreError> {
        Ok(self
            .record
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone())
    }

    async fn cas(
        &self,
        expected_version: u64,
        next: AccountRecord,
    ) -> Result<CasResult, StoreError> {
        // The lock only protects reads and whole-record replacement.
        let mut record = self.record.lock().unwrap_or_else(PoisonError::into_inner);
        if record.version != expected_version {
            return Ok(CasResult::Conflict);
        }
        *record = next;
        Ok(CasResult::Applied)
    }
}

pub struct LedgerClient<S: LedgerStore> {
    store: S,
    config: Config,
}

impl<S: LedgerStore> LedgerClient<S> {
    pub fn new(store: S, config: Config) -> Self {
        Self { store, config }
    }

    pub async fn apply(&self, op_id: u64, op: Op) -> Result<ApplyOutcome, ClientError> {
        for _ in 0..self.config.max_retries {
            let record = match self.store.get().await {
                Ok(record) => record,
                Err(StoreError::Timeout) => continue,
            };
            match plan(&record, op_id, op) {
                Decision::AlreadyApplied => {
                    return Ok(ApplyOutcome::AlreadyApplied {
                        current_balance: record.balance,
                        version: record.version,
                    });
                }
                Decision::Reject(reason) => return Ok(ApplyOutcome::Rejected(reason)),
                Decision::Write(next) => {
                    let new_balance = next.balance;
                    let new_version = next.version;
                    match self.store.cas(record.version, next).await {
                        Ok(CasResult::Applied) => {
                            return Ok(ApplyOutcome::Applied {
                                new_balance,
                                version: new_version,
                            });
                        }
                        Ok(CasResult::Conflict) | Err(StoreError::Timeout) => continue,
                    }
                }
            }
        }
        Err(ClientError::RetriesExhausted)
    }
}

#[cfg(all(test, feature = "shuttle"))]
mod shuttle_test;
#[cfg(test)]
mod tests;
