mod recovery;
mod tcp;

use crate::signed;
use ledger_client::{
    ApplyOutcome::{AlreadyApplied, Applied, Rejected},
    ClientError::RetriesExhausted,
};
use ledger_core::{
    Op::{Deposit, Withdraw},
    RejectReason::{InsufficientFunds, InvalidAmount, Overflow},
};
use rand::{rngs::SmallRng, Rng, SeedableRng};
use std::fmt::Write as _;
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::sync::{Arc, OnceLock};
use std::time::Duration;
use tcp::{apply, snapshot, Node, SLOTS};
use tokio::sync::Barrier;

const INITIAL: u64 = 12;
const SEEDS: u64 = 32;

struct Seed(u64);

impl Drop for Seed {
    fn drop(&mut self) {
        if std::thread::panicking() {
            eprintln!("Turmoil seed: {}", self.0);
        }
    }
}

fn simulation(rng: SmallRng) -> turmoil::Sim<'static> {
    turmoil::Builder::new()
        .simulation_duration(Duration::from_secs(2))
        .min_message_latency(Duration::from_millis(1))
        .max_message_latency(Duration::from_millis(4))
        .enable_random_order()
        .build_with_rng(Box::new(rng))
}

fn run(seed: u64) -> String {
    let mut rng = SmallRng::seed_from_u64(seed);
    let node = Arc::new(Node::new(
        INITIAL,
        [
            Deposit(rng.gen_range(1..=7)),
            Withdraw(rng.gen_range(1..=8)),
            Deposit(0),
            Withdraw(100),
            Deposit(rng.gen_range(1..=7)),
            Withdraw(rng.gen_range(1..=3)),
            Deposit(3),
            Deposit(1),
            Deposit(u64::MAX),
        ],
    ));
    let winner = rng.gen_range(0..=1);
    let mut sim = simulation(rng);
    sim.host("store", {
        let node = node.clone();
        move || node.clone().serve()
    });

    let concurrent = Arc::new(Barrier::new(4));
    for (id, name) in ["deposit", "withdraw", "invalid", "overdraft"]
        .into_iter()
        .enumerate()
    {
        let node = node.clone();
        let concurrent = concurrent.clone();
        sim.client(name, async move {
            match id {
                0 | 1 => {
                    let fault = if id == winner { "win" } else { "lose" };
                    assert!(matches!(
                        apply(&node, id, 0, 2, &[fault]).await,
                        Ok(Applied { .. })
                    ));
                }
                2 => assert_eq!(
                    apply(&node, id, 0, 1, &[]).await,
                    Ok(Rejected(InvalidAmount))
                ),
                3 => assert_eq!(
                    apply(&node, id, 0, 1, &[]).await,
                    Ok(Rejected(InsufficientFunds))
                ),
                _ => unreachable!(),
            }
            concurrent.wait().await;
            if id == 0 {
                assert!(matches!(
                    apply(&node, 4, 0, 2, &["lost"]).await,
                    Ok(AlreadyApplied { .. })
                ));
                assert!(matches!(
                    apply(&node, 5, 0, 3, &["late", "overlap"]).await,
                    Ok(AlreadyApplied { .. })
                ));
                assert!(matches!(
                    apply(&node, 6, 0, 2, &["drop"]).await,
                    Ok(Applied { .. })
                ));
                assert_eq!(
                    apply(&node, 7, 0, 1, &["lost"]).await,
                    Err(RetriesExhausted)
                );
                assert!(matches!(
                    apply(&node, 7, 1, 1, &[]).await,
                    Ok(AlreadyApplied { .. })
                ));
                assert_eq!(apply(&node, 8, 0, 1, &[]).await, Ok(Rejected(Overflow)));
            }
            Ok(())
        });
    }
    sim.run().unwrap();

    let history = [winner as u64, 1 - winner as u64, 4, 5, 6, 7];
    let end = node.record.lock().unwrap();
    assert_eq!(end.applied_ops, history);
    assert_eq!(end.version, history.len() as u64);
    assert_eq!(
        i128::from(end.balance),
        i128::from(INITIAL)
            + history
                .iter()
                .map(|id| signed(node.ops[*id as usize]))
                .sum::<i128>()
    );

    let events = node.trace.lock().unwrap();
    let mut witness: [&[&str]; 9] = [
        &[],
        &[],
        &["read", "reject"],
        &["read", "reject"],
        &["read", "lost", "read", "already"],
        &[
            "read", "late", "read", "lost", "conflict", "read", "already",
        ],
        // The drop witness requires a server drop and a client timeout for the same slot.
        &["read", "drop", "read", "commit"],
        &["read", "lost", "read", "already"],
        &["read", "reject"],
    ];
    witness[winner] = &["read", "commit"];
    witness[1 - winner] = &["read", "conflict", "read", "commit"];
    for (id, expected) in witness.into_iter().enumerate() {
        let actual: Vec<_> = events
            .iter()
            .filter(|e| e.slot / SLOTS == id)
            .map(|e| e.tag)
            .collect();
        assert_eq!(actual, expected, "missing witness for op {id}: {events:?}");
    }

    drop(events);
    drop(end);
    trace(&node)
}

fn trace(node: &Node) -> String {
    let end = node.record.lock().unwrap();
    let events = node.trace.lock().unwrap();
    let mut trace = format!("init {INITIAL}");
    for op in node.ops {
        write!(trace, " {}", signed(op)).unwrap();
    }
    trace.push('\n');
    for e in events.iter() {
        writeln!(trace, "{} {} {}", e.tag, e.slot, e.fields).unwrap();
    }
    writeln!(trace, "end {}", snapshot(&end)).unwrap();
    trace
}

fn monitor(binary: &Path, trace: &str) -> Output {
    let mut child = Command::new(binary)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("start ledger-monitor");
    child
        .stdin
        .take()
        .unwrap()
        .write_all(trace.as_bytes())
        .unwrap();
    child.wait_with_output().unwrap()
}

fn monitor_binary() -> &'static Path {
    static BINARY: OnceLock<PathBuf> = OnceLock::new();
    BINARY.get_or_init(|| {
        if let Some(binary) = std::env::var_os("LEDGER_MONITOR_BIN") {
            return PathBuf::from(binary)
                .canonicalize()
                .expect("LEDGER_MONITOR_BIN must point to a ledger-monitor executable");
        }
        let veil = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../verification/veil");
        let build = Command::new("lake")
            .args(["build", "ledger-monitor"])
            .current_dir(&veil)
            .output()
            .expect("run Lake (see VERIFICATION.md for the required tools)");
        assert!(
            build.status.success(),
            "lake build failed:\n{}\n{}",
            String::from_utf8_lossy(&build.stdout),
            String::from_utf8_lossy(&build.stderr)
        );
        veil.join(".lake/build/bin/ledger-monitor")
    })
}

fn assert_legal(trace: &str) {
    let output = monitor(monitor_binary(), trace);
    assert!(
        output.status.success() && output.stdout == b"LEGAL\n",
        "{}\n{trace}",
        String::from_utf8_lossy(&output.stderr)
    );
}

#[test]
fn seeded_tcp_traces_pass_veil_monitor() {
    for seed in 0..SEEDS {
        let _seed = Seed(seed);
        let trace = run(seed);
        if seed == 0 {
            assert_eq!(run(seed), trace, "same seed did not reproduce the trace");
        }
        assert_legal(&trace);
    }

    let start = "init 12 3 3 0 0 0 0 0 0 0\nread 0 0 12 0\ncommit 0 0 15 1 0\n";
    for (tail, reason) in [
        (
            "read 3 1 15 1 0\ncommit 3 1 18 0 0 1\nend 18 0 0 1\n",
            "record mismatch",
        ),
        (
            "read 1 0 15 1 0\ncommit 1 1 18 2 0 0\nend 18 2 0 0\n",
            "disabled action",
        ),
    ] {
        let output = monitor(monitor_binary(), &format!("{start}{tail}"));
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert_eq!(output.status.code(), Some(1), "{stderr}");
        assert!(
            stderr.starts_with("REJECTED: ") && stderr.contains(reason),
            "{stderr}"
        );
    }
}
