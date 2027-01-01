use super::{amount, deletions, index, operation, replace_one, size, Reference, MAX, OPS};
use ephyra::{Gen, GenExt, Source};
use ledger_core::{plan, AccountRecord, Decision, Op};

#[derive(Clone, Debug, PartialEq, Eq)]
struct Trace {
    balance: u64,
    version: u64,
    catalog: [Op; OPS],
    calls: Vec<u8>,
}

#[ephyra::generator]
fn planner_support(trace: &Trace) -> bool {
    trace.calls.len() <= 32 && trace.calls.iter().all(|&id| usize::from(id) < OPS)
}

#[ephyra::shrinker]
fn shrink(trace: &Trace) -> Vec<Trace> {
    deletions(&trace.calls)
        .map(|calls| Trace {
            calls,
            ..trace.clone()
        })
        .chain((trace.balance != 0).then(|| Trace {
            balance: 0,
            ..trace.clone()
        }))
        .chain((trace.version != 0).then(|| Trace {
            version: 0,
            ..trace.clone()
        }))
        .collect()
}

fn version(s: &mut Source) -> u64 {
    if s.bool_with(0.75) {
        *s.pick(&[0, MAX - 1, MAX])
    } else {
        s.int(..)
    }
}

#[ephyra::generator(planner_support)]
fn planner_traces() -> impl Gen<Value = Trace> {
    (|s: &mut Source| Trace {
        balance: amount(s),
        version: version(s),
        catalog: std::array::from_fn(|_| operation(s)),
        calls: (0..size(s)).map(|_| index(s)).collect(),
    })
    .with_shrink(shrink)
    .with_mutate(|trace, s| {
        let mut next = trace.clone();
        match s.int(0..=3) {
            0 => next.balance = amount(s),
            1 => next.catalog[s.index(OPS)] = operation(s),
            2 => next.version = version(s),
            _ => replace_one(s, &mut next.calls, index),
        }
        next
    })
}

#[ephyra::test(gen = planner_traces(), tests = 256)]
fn planner_matches_reference(trace: Trace) {
    let mut record = AccountRecord::new(trace.balance);
    assert_eq!(record, Reference::new(trace.balance, 0).0);
    record.version = trace.version;
    let mut model = Reference::new(trace.balance, trace.version);
    for id in trace.calls {
        let op = trace.catalog[usize::from(id)];
        let id = u64::from(id);
        let expected = match model.propose(id, op) {
            Ok(Some(next)) => {
                model = next;
                Decision::Write(model.0.clone())
            }
            Ok(None) => Decision::AlreadyApplied,
            Err(reason) => Decision::Reject(reason),
        };
        let actual = plan(&record, id, op);
        assert_eq!(actual, expected);
        if let Decision::Write(next) = actual {
            record = next;
        }
        assert_eq!(record, model.0);
    }
}
