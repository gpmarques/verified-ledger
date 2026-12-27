use ledger_core::{plan, AccountRecord, Decision, Op, RejectReason};
use proptest::prelude::*;

fn written(decision: Decision) -> AccountRecord {
    match decision {
        Decision::Write(record) => record,
        other => panic!("expected a write, got {other:?}"),
    }
}

#[test]
fn deposit_and_withdraw_happy_path() {
    let initial = AccountRecord::new(10);
    assert_eq!(initial.version, 0);
    assert!(initial.applied_ops.is_empty());

    let deposited = written(plan(&initial, 1, Op::Deposit(7)));
    assert_eq!((deposited.balance, deposited.version), (17, 1));
    assert_eq!(deposited.applied_ops, [1]);

    let withdrawn = written(plan(&deposited, 2, Op::Withdraw(17)));
    assert_eq!((withdrawn.balance, withdrawn.version), (0, 2));
    assert_eq!(withdrawn.applied_ops, [1, 2]);
}

#[test]
fn reject_zero_amount() {
    let mut record = AccountRecord::new(10);
    record.version = u64::MAX;
    for op in [Op::Deposit(0), Op::Withdraw(0)] {
        assert_eq!(
            plan(&record, 1, op),
            Decision::Reject(RejectReason::InvalidAmount)
        );
    }
}

#[test]
fn reject_overdraft() {
    let mut record = AccountRecord::new(10);
    assert_eq!(
        plan(&record, 1, Op::Withdraw(11)),
        Decision::Reject(RejectReason::InsufficientFunds)
    );
    record.version = u64::MAX;
    assert_eq!(
        plan(&record, 1, Op::Withdraw(11)),
        Decision::Reject(RejectReason::InsufficientFunds)
    );
}

#[test]
fn reject_balance_and_version_overflow() {
    let record = AccountRecord::new(u64::MAX);
    assert_eq!(
        plan(&record, 1, Op::Deposit(1)),
        Decision::Reject(RejectReason::Overflow)
    );

    let near_max = AccountRecord {
        balance: 10,
        version: u64::MAX - 1,
        applied_ops: Vec::new(),
    };
    let applied = written(plan(&near_max, 1, Op::Deposit(1)));
    assert_eq!((applied.balance, applied.version), (11, u64::MAX));
    assert_eq!(
        plan(&applied, 2, Op::Deposit(1)),
        Decision::Reject(RejectReason::Overflow)
    );
}

#[test]
fn deduplicate_existing_op_id() {
    let op = Op::Withdraw(10);
    let drained = written(plan(&AccountRecord::new(10), 1, op));
    assert_eq!(plan(&drained, 1, op), Decision::AlreadyApplied);
    assert_eq!(plan(&drained, 1, Op::Withdraw(0)), Decision::AlreadyApplied);
}

fn value() -> impl Strategy<Value = u64> {
    prop_oneof![Just(0), Just(1), Just(u64::MAX), any::<u64>()]
}

fn operation() -> impl Strategy<Value = Op> {
    prop_oneof![
        value().prop_map(Op::Deposit),
        value().prop_map(Op::Withdraw)
    ]
}

fn delta(op: Op) -> i128 {
    match op {
        Op::Deposit(amount) => i128::from(amount),
        Op::Withdraw(amount) => -i128::from(amount),
    }
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(256))]

    #[test]
    fn prop_plan_preserves_invariants(
        balance in value(),
        version in value(),
        applied_ops in prop::collection::vec(0_u64..8, 0..=16),
        id in 0_u64..8,
        op in operation(),
    ) {
        let record = AccountRecord { balance, version, applied_ops };
        let decision = plan(&record, id, op);
        if record.applied_ops.contains(&id) {
            prop_assert_eq!(decision, Decision::AlreadyApplied);
        } else if let Decision::Write(next) = decision {
            prop_assert_ne!(delta(op), 0);
            prop_assert_eq!(i128::from(next.balance), i128::from(balance) + delta(op));
            prop_assert_eq!(u128::from(next.version), u128::from(version) + 1);
            prop_assert!(next.applied_ops.starts_with(&record.applied_ops));
            prop_assert_eq!(next.applied_ops.len(), record.applied_ops.len() + 1);
            prop_assert_eq!(next.applied_ops.last(), Some(&id));
        } else {
            prop_assert!(matches!(decision, Decision::Reject(_)));
        }
    }

    #[test]
    fn prop_random_sequence_matches_reference(
        initial_balance in value(),
        ops in prop::collection::vec(operation(), 8),
        ids in prop::collection::vec(0_usize..8, 0..=64),
    ) {
        let mut record = AccountRecord::new(initial_balance);
        let mut balance = i128::from(initial_balance);
        let mut applied = Vec::new();

        for index in ids {
            let id = index as u64;
            let op = ops[index];
            let next_balance = balance + delta(op);
            let expected = if applied.contains(&id) {
                Decision::AlreadyApplied
            } else if next_balance == balance {
                Decision::Reject(RejectReason::InvalidAmount)
            } else if next_balance < 0 {
                Decision::Reject(RejectReason::InsufficientFunds)
            } else if next_balance > i128::from(u64::MAX) {
                Decision::Reject(RejectReason::Overflow)
            } else {
                balance = next_balance;
                applied.push(id);
                Decision::Write(AccountRecord {
                    balance: balance as u64,
                    version: applied.len() as u64,
                    applied_ops: applied.clone(),
                })
            };

            let actual = plan(&record, id, op);
            prop_assert_eq!(&actual, &expected);
            if let Decision::Write(next) = actual {
                record = next;
            }
        }
    }
}
