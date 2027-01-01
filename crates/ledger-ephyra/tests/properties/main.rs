#![forbid(unsafe_code)]

mod faults;
mod planner;
mod shared;

use ephyra::Source;
use ledger_core::{AccountRecord, Op, RejectReason};
use std::future::{poll_fn, Future};
use std::pin::Pin;
use std::task::{Context, Poll, Waker};

const MAX: u64 = u64::MAX;
const OPS: usize = 8;

// Use wide, signed arithmetic so the oracle does not share the planner's overflow logic.
#[derive(Clone, Debug)]
struct Reference(AccountRecord);

impl Reference {
    fn new(balance: u64, version: u64) -> Self {
        Self(AccountRecord {
            balance,
            version,
            applied_ops: Vec::new(),
        })
    }

    fn propose(&self, id: u64, op: Op) -> Result<Option<Self>, RejectReason> {
        if self.0.applied_ops.contains(&id) {
            return Ok(None);
        }
        let delta = match op {
            Op::Deposit(n) => i128::from(n),
            Op::Withdraw(n) => -i128::from(n),
        };
        if delta == 0 {
            return Err(RejectReason::InvalidAmount);
        }
        let balance = i128::from(self.0.balance) + delta;
        if balance < 0 {
            return Err(RejectReason::InsufficientFunds);
        }
        let balance = u64::try_from(balance).map_err(|_| RejectReason::Overflow)?;
        let version =
            u64::try_from(u128::from(self.0.version) + 1).map_err(|_| RejectReason::Overflow)?;
        let mut applied_ops = self.0.applied_ops.clone();
        applied_ops.push(id);
        Ok(Some(Self(AccountRecord {
            balance,
            version,
            applied_ops,
        })))
    }
}

fn amount(source: &mut Source) -> u64 {
    match source.int(0..=3) {
        0 => *source.pick(&[0, 1, MAX - 1, MAX]),
        1 => source.int(..),
        _ => source.int(0..=32),
    }
}

fn operation(source: &mut Source) -> Op {
    let n = amount(source);
    if source.bool() {
        Op::Deposit(n)
    } else {
        Op::Withdraw(n)
    }
}

fn size(source: &mut Source) -> usize {
    source.int(0..=source.size().min(32))
}

fn index(source: &mut Source) -> u8 {
    source.index(OPS) as u8
}

fn poll<F: Future>(future: Pin<&mut F>) -> Poll<F::Output> {
    future.poll(&mut Context::from_waker(Waker::noop()))
}

fn ready<F: Future>(future: F) -> F::Output {
    match poll(std::pin::pin!(future)) {
        Poll::Ready(value) => value,
        Poll::Pending => panic!("expected an immediately ready future"),
    }
}

async fn pause() {
    let mut first = true;
    poll_fn(|cx| {
        if std::mem::take(&mut first) {
            cx.waker().wake_by_ref();
            Poll::Pending
        } else {
            Poll::Ready(())
        }
    })
    .await;
}

// The canonical shrink deletes one event at a time without changing surviving IDs.
fn deletions<T: Clone>(events: &[T]) -> impl Iterator<Item = Vec<T>> + '_ {
    (0..events.len()).map(|i| {
        let mut shorter = events.to_vec();
        shorter.remove(i);
        shorter
    })
}

fn replace_one<T: Clone>(
    source: &mut Source,
    events: &mut Vec<T>,
    draw: impl FnOnce(&mut Source) -> T,
) {
    let value = draw(source);
    if events.is_empty() || (events.len() < 32 && source.bool()) {
        let i = source.index(events.len() + 1);
        events.insert(i, value);
    } else {
        let i = source.index(events.len());
        events[i] = value;
    }
}
