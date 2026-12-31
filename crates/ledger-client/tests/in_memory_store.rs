use ledger_client::{ApplyOutcome, Config, InMemoryStore, LedgerClient};
use ledger_core::Op;

#[test]
fn public_in_memory_store_works_on_tokio() {
    tokio::runtime::Builder::new_current_thread()
        .build()
        .unwrap()
        .block_on(async {
            let client = LedgerClient::new(InMemoryStore::new(10), Config::new(1).unwrap());
            assert_eq!(
                client.apply(1, Op::Deposit(3)).await,
                Ok(ApplyOutcome::Applied {
                    new_balance: 13,
                    version: 1,
                })
            );
        });
}
