#![forbid(unsafe_code)]

#[cfg(test)]
mod dst;

#[cfg(test)]
fn signed(op: ledger_core::Op) -> i128 {
    match op {
        ledger_core::Op::Deposit(amount) => i128::from(amount),
        ledger_core::Op::Withdraw(amount) => -i128::from(amount),
    }
}
