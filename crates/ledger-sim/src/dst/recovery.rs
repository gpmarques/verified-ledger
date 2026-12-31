use super::{assert_legal, simulation, trace, Seed, INITIAL, SEEDS};
use crate::dst::tcp::{apply, client, observe_apply, Node, SLOTS, TIMEOUT};
use ledger_client::{ApplyOutcome::*, ClientError::RetriesExhausted};
use ledger_core::{AccountRecord, Op::Deposit};
use rand::{rngs::SmallRng, SeedableRng};
use std::fmt::Debug;
use std::future::Future;
use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};
use std::sync::Arc;
use tokio::time::sleep;

fn assert_record(node: &Node, balance: u64, ids: &[u64]) {
    assert_eq!(
        *node.record.lock().unwrap(),
        AccountRecord {
            balance,
            version: ids.len() as u64,
            applied_ops: ids.to_vec(),
        }
    );
}

async fn cancel<T: Debug>(
    node: &Node,
    attempt: impl Future<Output = T>,
    requests: usize,
    balance: u64,
    ids: &[u64],
) {
    {
        tokio::pin!(attempt);
        tokio::select! {
            biased;
            result = &mut attempt => panic!("expected pending, got {result:?}"),
            () = node.stalled.notified() => (),
        }
        assert_eq!(node.requests.load(Relaxed), requests);
        assert_record(node, balance, ids);
    } // Drop the future itself, not just its pinned reference.
    sleep(TIMEOUT * 2).await; // Give a detached retry time to run beyond the RPC deadline.
    assert_eq!(node.requests.load(Relaxed), requests, "request after drop");
    assert_record(node, balance, ids);
}

fn assert_witness(node: &Node, id: usize, expected: &[&str]) {
    let events = node.trace.lock().unwrap();
    let actual: Vec<_> = events
        .iter()
        .filter(|e| e.slot / SLOTS == id)
        .map(|e| e.tag)
        .collect();
    assert_eq!(actual, expected, "op {id}: {events:?}");
}

fn run(seed: u64, stall_get: Option<usize>, body: impl AsyncFnOnce(Arc<Node>) + 'static) {
    let mut node = Node::new(INITIAL, [Deposit(3); 9]);
    node.stall_get = stall_get;
    let node = Arc::new(node);
    let mut sim = simulation(SmallRng::seed_from_u64(seed));
    sim.host("store", {
        let node = node.clone();
        move || node.clone().serve()
    });
    sim.client("client", {
        let node = node.clone();
        async move {
            body(node).await;
            Ok(())
        }
    });
    sim.run().unwrap();
    assert_legal(&trace(&node));
}

#[test]
fn seeded_tcp_drop_apply_at_each_await_passes_monitor() {
    type Case<'a> = (Option<usize>, &'a [&'a str], usize, &'a [&'a str]);
    let cases: &[Case<'_>] = &[
        (Some(0), &[], 1, &["read", "commit"]),
        (
            None,
            &["cancel-drop"],
            2,
            &["read", "drop", "read", "commit"],
        ),
        (
            None,
            &["cancel-lost"],
            2,
            &["read", "lost", "read", "already"],
        ),
        (
            None,
            &["cancel-late", "overlap"],
            2,
            &[
                "read", "late", "read", "lost", "conflict", "read", "already",
            ],
        ),
        (Some(1), &["drop"], 3, &["read", "drop", "read", "commit"]),
    ];
    for seed in 0..SEEDS {
        let _seed = Seed(seed);
        for &(stall_get, faults, requests, witness) in cases {
            run(seed, stall_get, async move |node| {
                let slot = AtomicUsize::new(0);
                let client = client(&node, 0, &slot, 2, faults);
                let lost = faults == ["cancel-lost"];
                let late = faults.starts_with(&["cancel-late"]);
                let (balance, ids): (_, &[_]) = if lost {
                    (INITIAL + 3, &[0])
                } else {
                    (INITIAL, &[])
                };
                cancel(&node, client.apply(0, node.ops[0]), requests, balance, ids).await;
                if late {
                    // Veil represents a detached CAS as a timeout with delivery still possible.
                    node.event(0, "late", "");
                }
                let retry = if lost || late {
                    AlreadyApplied {
                        current_balance: INITIAL + 3,
                        version: 1,
                    }
                } else {
                    Applied {
                        new_balance: INITIAL + 3,
                        version: 1,
                    }
                };
                assert_eq!(observe_apply(&node, &client, &slot, 0).await, Ok(retry));
                assert_record(&node, INITIAL + 3, &[0]);
                assert_witness(&node, 0, witness);

                slot.store(SLOTS, Relaxed);
                assert_eq!(
                    observe_apply(&node, &client, &slot, 1).await,
                    Ok(Applied {
                        new_balance: INITIAL + 6,
                        version: 2
                    })
                );
                assert_record(&node, INITIAL + 6, &[0, 1]);
            });
        }
    }
}

#[test]
fn seeded_tcp_drop_after_read_before_cas_send_passes_monitor() {
    for seed in 0..SEEDS {
        let _seed = Seed(seed);
        run(seed, None, async |node| {
            let slot = AtomicUsize::new(0);
            let client = client(&node, 0, &slot, 2, &["cancel-before-send"]);
            cancel(&node, client.apply(0, node.ops[0]), 1, INITIAL, &[]).await;
            // The read was the only frame the server received. Close its model slot
            // with a timeout transition; there was no CAS frame on the wire.
            assert_witness(&node, 0, &["read"]);
            node.event(0, "drop", "");

            slot.store(SLOTS, Relaxed);
            assert_eq!(
                observe_apply(&node, &client, &slot, 1).await,
                Ok(Applied {
                    new_balance: INITIAL + 3,
                    version: 1,
                })
            );
            assert_record(&node, INITIAL + 3, &[1]);

            slot.store(1, Relaxed); // Use a fresh slot for the retry.
            assert_eq!(
                observe_apply(&node, &client, &slot, 0).await,
                Ok(Applied {
                    new_balance: INITIAL + 6,
                    version: 2,
                })
            );
            assert_record(&node, INITIAL + 6, &[1, 0]);
            assert_witness(&node, 0, &["read", "drop", "read", "commit"]);
        });
    }
}

#[test]
fn seeded_tcp_recovery_after_exhaustion_and_cancel_passes_monitor() {
    for seed in 0..SEEDS {
        let _seed = Seed(seed);
        run(seed, None, async |node| {
            // Two dropped requests consume the entire first call's budget.
            assert_eq!(
                apply(&node, 0, 0, 2, &["drop", "drop"]).await,
                Err(RetriesExhausted)
            );
            assert_record(&node, INITIAL, &[]);

            // The drop transitions closed both slots, so the next call can reuse them.
            let slot = AtomicUsize::new(0);
            let client = client(&node, 0, &slot, 2, &["lose", "cancel-drop"]);
            let (winner, ()) = tokio::join!(
                apply(&node, 1, 0, 1, &["win"]),
                cancel(&node, client.apply(0, node.ops[0]), 10, INITIAL + 3, &[1])
            );
            assert_eq!(
                winner,
                Ok(Applied {
                    new_balance: INITIAL + 3,
                    version: 1
                })
            );

            // No faults remain. The original ID must finish on its first round trip.
            assert_eq!(
                observe_apply(&node, &client, &slot, 0).await,
                Ok(Applied {
                    new_balance: INITIAL + 6,
                    version: 2
                })
            );
            assert_eq!(node.requests.load(Relaxed), 12);
            assert_record(&node, INITIAL + 6, &[1, 0]);
            assert_witness(
                &node,
                0,
                &[
                    "read", "drop", "read", "drop", "read", "conflict", "read", "drop", "read",
                    "commit",
                ],
            );

            slot.store(2 * SLOTS, Relaxed);
            assert_eq!(
                observe_apply(&node, &client, &slot, 2).await,
                Ok(Applied {
                    new_balance: INITIAL + 9,
                    version: 3,
                })
            );
            assert_record(&node, INITIAL + 9, &[1, 0, 2]);
        });
    }
}
