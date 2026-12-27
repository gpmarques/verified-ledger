#![forbid(unsafe_code)]

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AccountRecord {
    pub balance: u64,
    pub version: u64,
    pub applied_ops: Vec<u64>,
}

impl AccountRecord {
    pub fn new(initial_balance: u64) -> Self {
        Self {
            balance: initial_balance,
            version: 0,
            applied_ops: Vec::new(),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Op {
    Deposit(u64),
    Withdraw(u64),
}

#[derive(Debug, PartialEq, Eq)]
pub enum RejectReason {
    InvalidAmount,
    InsufficientFunds,
    Overflow,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Decision {
    AlreadyApplied,
    Reject(RejectReason),
    Write(AccountRecord),
}

fn contains_op_id(record: &AccountRecord, op_id: u64) -> bool {
    // shortcut: scan retained IDs linearly; index them if histories get large.
    let mut index = 0usize;
    while index < record.applied_ops.len() {
        if record.applied_ops[index] == op_id {
            return true;
        }
        index += 1;
    }
    false
}

pub fn plan(record: &AccountRecord, op_id: u64, op: Op) -> Decision {
    if contains_op_id(record, op_id) {
        return Decision::AlreadyApplied;
    }

    let balance = match op {
        Op::Deposit(0) | Op::Withdraw(0) => return Decision::Reject(RejectReason::InvalidAmount),
        Op::Deposit(amount) => match record.balance.checked_add(amount) {
            Some(balance) => balance,
            None => return Decision::Reject(RejectReason::Overflow),
        },
        Op::Withdraw(amount) => match record.balance.checked_sub(amount) {
            Some(balance) => balance,
            None => return Decision::Reject(RejectReason::InsufficientFunds),
        },
    };
    let Some(version) = record.version.checked_add(1) else {
        return Decision::Reject(RejectReason::Overflow);
    };

    let mut applied_ops = record.applied_ops.clone();
    applied_ops.push(op_id);
    Decision::Write(AccountRecord {
        balance,
        version,
        applied_ops,
    })
}
