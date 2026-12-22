# Ledger specification

One account holds a balance. Each operation has a unique `op_id`. The store uses `op_id` to tell a new operation from a retry.

## Data model

```text
AccountRecord { balance: u64, version: u64, applied_ops: Vec<u64> }
Op = Deposit(u64) | Withdraw(u64)
```

A `u64` holds whole numbers from `0` to `u64::MAX`.

The store starts with `AccountRecord { balance: initial_balance, version: 0, applied_ops: [] }`. Setup supplies `initial_balance` as a valid `u64`. Only a committed `cas` changes the stored record. Reads, conflicts, rejections, and timeouts do not change it.

## Part 1: Properties (guarantees)

- P1 (Safety: no overdraft or wrap). The balance stays between `0` and `u64::MAX`. Neither the balance nor the version wraps past that range.
- P2 (Safety: monotonic version). The store version starts at `0`. Each committed write raises it by exactly `1`. It never decreases.
- P3 (Safety: exactly-once effect). Each distinct `op_id` changes the balance at most once, even after a conflict or timeout. If `applied_ops` contains the ID, later plans return `AlreadyApplied`.
- P4 (Liveness: eventual completion). A single `apply` call has a finite retry budget (`max_retries`). If a client keeps retrying an eligible operation with the same `op_id`, and eventually gets an unobstructed `get` plus, if needed, an unobstructed `cas` round-trip, the call returns `Applied` or `AlreadyApplied`. An eligible operation is valid, fits the balance and version limits, and, for a withdrawal, has enough funds. If a call returns `ClientError::RetriesExhausted`, the caller retries with the same `op_id`.
- P5 (Cancellation safety). Dropping an in-flight `apply(op_id, op)` future before `cas` is sent cannot change the store. Dropping it after `cas` is sent starts no new request, though the already-sent `cas` may still commit. The drop leaves client state uncorrupted, so later operations can proceed. A later retry with the same `op_id` safely deduplicates through P3.

## Part 2: Assumptions

- A1. No one deletes the account record or changes it outside this protocol.
- A2. A valid amount is greater than `0`. The planner rejects a new operation with amount `0`.
- A3. Callers give each distinct operation a globally unique `op_id`. They reuse an ID only to retry that same operation. The store keeps applied IDs for as long as retries can arrive.

### Assumption to property map

| Assumption | Properties that depend on it | What breaks if violated |
| --- | --- | --- |
| A1 | P1, P2, P3, P4, P5 | Deleting the record or editing it outside the protocol can reset the balance, version, or applied IDs. Bounds, monotonicity, exactly-once, liveness, and cancellation all fail. |
| A2 | P4 | A zero amount can look like a successful no-op with no progress. The planner rejects it, so P4 covers valid amounts only. |
| A3 | P3, P4, P5 | Reusing an ID for a different operation suppresses a real operation. Losing applied IDs breaks retry deduplication and eventual completion after a timeout. |

## Part 3: Protocol and component boundaries

### `ledger-core`

The core does no input or output and uses `#![forbid(unsafe_code)]`.

```text
plan(record: &AccountRecord, op_id: u64, op: Op) -> Decision
```

The planner returns `AlreadyApplied` first if the record contains the ID. Otherwise, it returns `Reject(InvalidAmount)` for zero and `Reject(InsufficientFunds)` for a withdrawal above the balance. It returns `Reject(Overflow)` if the deposit or the version increase would exceed `u64::MAX`. On success, it returns `Write(next_record)`. The new record adjusts the balance, raises the version by `1`, and appends the ID.

### `ledger-client`

The client handles asynchronous store calls.

```text
apply(op_id: u64, op: Op) -> Result<ApplyOutcome, ClientError>
```

1. Read the record with `store.get()`.
2. Pass the record, ID, and operation to `core::plan(...)`.
3. If the plan returns `Write(next)`, call `store.cas(record.version, next)`. Otherwise, return the planner result without writing.
4. If the store returns `Applied`, return success. If the write returns `CasResult::Conflict` or either store call returns `StoreError::Timeout`, start again from the read. If the call reaches its configured retry limit, return a client error.

### `LedgerStore` trait

```text
get() -> Result<AccountRecord, StoreError>
cas(expected_version: u64, next: AccountRecord) -> Result<CasResult, StoreError>
```

## Part 4: Store semantics

- S1 (Linearizable reads). Each `get()` returns the latest committed record at a point between the start and end of the call.
- S2 (Strictly serializable compare-and-set, or CAS). The store compares versions and writes as one step. If the current version equals `expected_version`, it commits `next` and returns `Applied`. Otherwise, it changes nothing and returns `Conflict`. A dropped request or reply gives `StoreError::Timeout`. After a timeout, the caller cannot tell from that result whether the write committed.

| Result | Meaning |
| --- | --- |
| `Applied` | The `cas` committed `next` atomically. |
| `Conflict` | `expected_version` did not match. This attempt did not commit. |
| `Timeout` | Ambiguous. The write may have committed, may still commit later, or may not commit. |
| `ClientError::RetriesExhausted` | The `apply` call used its retry budget. This does not prove the operation failed to commit. Retry with the same `op_id`; P3 deduplicates. |
