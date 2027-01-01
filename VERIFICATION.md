# Verification tracker

This table records evidence, not plans. A blank mark (`—`) means no evidence yet. When a check passes, record the named theorem or test and its exact bounds or limits, not just the tool name.

The `Assumptions` column maps each row to the assumptions in [SPEC.md](SPEC.md): `A1`–`A3` and store semantics `S1`–`S2`. The [Ephyra results](#ephyra-evidence) add generated test evidence for P1–P5 and planner no-panic.

| Requirement | Assumptions | Unit/Prop Tests | Veil BFS | cvc5 Invariant | Aeneas/Lean | Turmoil DST + Monitor | Shuttle | Status |
| --- | --- | --- | --- | --- | --- | --- | --- | --- |
| P1 | A1, S1, S2 | `reject_overdraft`, `reject_balance_and_version_overflow`, `returns_rejected_without_writing` (one client, one attempt), `prop_plan_preserves_invariants` (256 cases), `prop_random_sequence_matches_reference` (256 sequences of up to 64 calls) | `noWrap` ([BFS instance](#veil-evidence)) | `noWrap` ([Lean proof](#veil-evidence)) | — | [32 seeds](#turmoil-and-monitor-evidence): `noWrap`, zero amount, overdraft, and deposit overflow | [256 schedules](#shuttle-evidence): balance bounds and overdraft rejection | Proved in the model. Tested in Rust. |
| P2 | A1, S1, S2 | `deposit_and_withdraw_happy_path`, `prop_plan_preserves_invariants` (256 cases), `prop_random_sequence_matches_reference` (256 sequences of up to 64 calls), `retries_after_cas_conflict_and_succeeds` (one client, two attempts, one scripted competing write) | `oneVersionPerCommit` ([BFS instance](#veil-evidence)) | `oneVersionPerCommit`, `readNotAhead` ([Lean proof](#veil-evidence)) | — | [32 seeds](#turmoil-and-monitor-evidence): `oneVersionPerCommit` and exact versions | [256 schedules](#shuttle-evidence): consecutive commit versions and nondecreasing versions within each thread | Proved in the model. Tested in Rust. |
| P3 | A1, A3, S1, S2 | `deduplicate_existing_op_id`, `prop_random_sequence_matches_reference` (256 sequences of up to 64 calls), `deduplicates_after_timeout_with_committed_write` and `returns_retries_exhausted_and_recovers_on_same_op_id` (single-client scripts, two attempts per call at most) | `exactBalance`, assertions in `recordCommit` and `alreadyApplied` ([BFS instance](#veil-evidence)) | `exactBalance`, `currentSnapshot`, `appliedStaysVisible`, and `doesNotThrow` for both commit actions and `alreadyApplied` ([Lean proof](#veil-evidence)) | — | [32 seeds](#turmoil-and-monitor-evidence): `exactBalance`, no double commit, and same-ID retries | [256 schedules](#shuttle-evidence): one commit per ID and final same-ID reads | Proved in the model. Tested in Rust. |
| P4 | A1, A2, A3, S1, S2 | `retries_after_cas_conflict_and_succeeds`, `deduplicates_after_timeout_with_committed_write`, `retries_after_timeout_before_commit_and_succeeds`, `returns_retries_exhausted_and_recovers_on_same_op_id` (at most two attempts per call) | — | — | — | `seeded_tcp_recovery_after_exhaustion_and_cancel_passes_monitor` ([32 seeds and bounds](#recovery-and-cancellation-evidence)) | — | Tested under bounded recovery. No end-to-end liveness proof. |
| P5 | A1, A3, S1, S2 | `drop_apply_at_each_await_and_recover` (seven cases, at most two attempts per call) | — | — | — | [Six TCP cancellation cases and a separate recovery scenario](#recovery-and-cancellation-evidence), 32 seeds each | — | Tested before the first poll, before CAS send, and at both driver await points, including retries. No end-to-end cancellation proof. |
| Core no-panic | [Vector capacity and allocation](#core-evidence) | Five planner examples named above, `prop_plan_preserves_invariants` (256 cases with up to 16 stored IDs), `prop_random_sequence_matches_reference` (256 sequences of up to 64 calls across eight IDs) | — | — | `Ledger.Core.plan_spec` ([Lean proof](#core-evidence)) | — | — | Proved for the extracted planner |
| Core refines Veil | [Current snapshot and planner bounds](#core-evidence) | — | — | — | `Ledger.Core.plan_refines` ([Lean proof](#core-evidence)) | — | — | Proved for one planner call |
| Multi-threaded client safety | A1, A3, S1, S2 | — | — | — | — | Four simulated client nodes, not OS threads | [`shared_client_preserves_ledger_under_shuttle`](#shuttle-evidence), 256 schedules | Tested with the instrumented in-memory store |
| Non-vacuity / Witness rules | A1, A2, A3, S1, S2 | — | — | Six satisfiable traces and the rejected `versionNeverIncreases` claim ([trace bounds](#veil-evidence)) | — | [`seeded_tcp_traces_pass_veil_monitor`](#turmoil-and-monitor-evidence): all forced paths on all 32 seeds, one exact replay, two traces rejected | — | Tested in the model and monitor |
| Mutation testing | A1, A2, A3, S1, S2 | Invert duplicate check. Report version as balance. | — | Remove version bound. Disable `casCommit` and lose the `depositCommits` witness. | Extraction detects inverted duplicate check. | Wrong balance fails Turmoil. Monitor rejects an altered commit balance. | — | [`scripts/check-mutations.sh`](#mutation-evidence) kills all five targeted mutants. |

## Veil evidence

The model and all checks are in [`verification/veil/Ledger/Protocol.lean`](verification/veil/Ledger/Protocol.lean).

- `#model_check interpreted` uses breadth-first search (BFS). It explores all 3,126 reachable states of one instance, with no depth limit. The instance has two client attempt slots and four IDs with signed amounts `+1`, `-1`, `0`, and `+1`. Its initial balance is `1`. Its balance and version range is `0..2`.
- `#check_invariants` discharges all 56 checks: six state rules and one assertion check for the initializer and each of seven actions. `#gen_theorems` saves their proofs. The proofs cover any run length, any number of slots and IDs, and any valid `limit`, including `u64::MAX`. Only successful CAS actions advance the commit count. The balance equals the initial balance plus a running sum of committed amounts. The commit assertion proves that each ID enters this sum at most once. The model keeps applied IDs and makes no store writes on conflicts or deduplication.
- cvc5 finds `depositCommits`, `withdrawCommits`, and `rejectsWithoutWriting` in 2 actions each. `staleCASConflicts` and `lostReplyDeduplicates` each take 4 actions. `lateCASCommits` takes 7 actions. In `staleCASConflicts`, the two slots use distinct IDs. In `lostReplyDeduplicates`, the retry uses the same ID. In `lateCASCommits`, a second slot reads the same ID before the late commit lands, then its CAS conflicts and it rereads and hits `AlreadyApplied` deduplication.
- The 2-action `unsat trace [versionNeverIncreases]` deliberately claims that no commit can raise the version. Lean's `#guard_msgs` requires `Counterexample found`. With the guard removed, the witness check exits `1`.

Run from the repository root:

```sh
export PATH="$HOME/.elan/bin:$HOME/.cargo/bin:$PWD/.tools/bin:$PATH"
cd verification/veil
lake build
```

## Core evidence

Charon extracts `ledger_core::plan` and its dependencies. Aeneas generates [`verification/veil/Ledger/LedgerCore.lean`](verification/veil/Ledger/LedgerCore.lean) from that output. Do not edit this file by hand.

- [`Ledger.Core.plan_spec`](verification/veil/Ledger/CoreProofs.lean) proves that the extracted planner returns `ok decision` for every record, ID, and operation under the bound below. It covers duplicate priority, rejection, and the exact write. A write adds the signed operation amount, increments the version by one, and appends the ID once.
- [`Ledger.Core.plan_refines`](verification/veil/Ledger/Refinement.lean) matches the three planner outcomes in both directions with Veil's generated `alreadyApplied`, `reject`, and `casCommit` enabled predicates. It uses `limit = u64::MAX` (`18446744073709551615`). The slot is busy, attached, and holds the current record and operation. For a write, the theorem proves that Veil's generated `casCommit` transition, which calls `recordCommit`, produces the same balance, version, and set of applied IDs. For every ID `x`, the new set contains `x` exactly when the old set contains `x` or `x` is the new ID.
- Both proofs assume `record.applied_ops.val.length < Usize.max` in Aeneas. On Apple Silicon, this is `applied_ops.len() < usize::MAX = 18446744073709551615`. The model does not include allocation failures. For Rust, assume that the vector clone and growth can allocate the required memory and that growth fits Rust's `isize::MAX` byte limit. The element count bound alone does not guarantee this.
- Lean's `#print axioms` reports only `propext`, `Classical.choice`, and `Quot.sound` for both theorems. Neither theorem uses `sorryAx` or custom axioms.

On Apple Silicon, install the pinned tools from the repository root. The Aeneas release archive includes the exact Charon build and its driver. Charon's standalone nightly tags do not point to that commit.

```sh
export PATH="$HOME/.elan/bin:$HOME/.cargo/bin:$PWD/.tools/bin:$PATH"
mkdir -p .tools/bin
curl -fL https://github.com/AeneasVerif/aeneas/releases/download/nightly-2026.12.24-e70d34e/aeneas-macos-aarch64.tar.gz \
  -o .tools/aeneas-macos-aarch64.tar.gz
tar -xzf .tools/aeneas-macos-aarch64.tar.gz -C .tools/bin aeneas charon charon-driver libs rust-toolchain
rustup toolchain install nightly-2026-11-25 --profile minimal --component rustc-dev,llvm-tools,rust-src,miri
scripts/extract-lean.sh --check
```

If you change the Rust planner, run `scripts/extract-lean.sh` to regenerate the Lean file. Then run `scripts/extract-lean.sh --check` and the Lake build above.

## Turmoil and monitor evidence

[`dst::seeded_tcp_traces_pass_veil_monitor`](crates/ledger-sim/src/dst.rs) runs 32 seeds (`0..32`) and replays seed `0` to compare the trace byte for byte. Each run uses four client nodes and one store node. Each run has nine operation IDs and at most three attempts per call. Simulated TCP uses seeded message delays from 1 to 4 ms and seeded node order. The RPC deadline is 50 ms. The simulation limit is two seconds of simulated time per run.

The test requires these paths on every seed:

- Deposit and withdrawal commits.
- Rejection of a zero amount, an overdraft, and a deposit that exceeds `u64::MAX`.
- A CAS conflict between different IDs, then a new read and a commit.
- A commit with a lost reply, then a same-ID retry that returns `AlreadyApplied`.
- A timed-out CAS that reaches the atomic write after a same-ID retry reads. The late write commits. The retry conflicts, reads again, and returns `AlreadyApplied`.
- A dropped CAS request before the atomic write, then a retry that commits.
- A commit with a lost reply that uses the full attempt budget. The call returns `RetriesExhausted`. The caller retries with the same ID and gets `AlreadyApplied`.

The TCP store injects the forced drops and stalls at the RPC boundary. A drop counts only if the server drops that attempt and the client times out. The two race gates fix the order of the competing CAS operations. The seed varies the winner of the distinct-ID race, message timing, and some amounts.

Rust checks each committed record and the final ordered ID list. It checks the balance and version that `Applied` returns against the commit snapshot. It checks the values that `AlreadyApplied` returns against the read snapshot.

If `LEDGER_MONITOR_BIN` points to a prebuilt monitor, the test uses it without running Lake. Otherwise, the test runs `lake build ledger-monitor` in `verification/veil` and uses `.lake/build/bin/ledger-monitor`. The test sends each trace to the monitor and requires `LEGAL` and exit `0`. [`Ledger.Monitor`](verification/veil/Ledger/Monitor.lean) runs the executable initializer and actions that `Ledger.Protocol` generates. It uses the original guards and assertions, including `¬ applied id` on a commit. It evaluates all six `Ledger.Invariants` after each step and compares the observed balance, version, and ID set on reads, CAS results, and the final record. The model uses `u64::MAX` as its limit and supports 27 attempt slots and nine IDs in this executable. Two deliberately illegal traces regress the version or try to commit the same ID twice. Both must print `REJECTED` and exit `1`.

`cargo test --workspace --locked` runs this test. If you do not supply a prebuilt monitor, put `lake` and the Lean toolchain pinned in [`lean-toolchain`](verification/veil/lean-toolchain) on `PATH`. Lake manages cvc5 as a native dependency. You do not need a standalone `cvc5` binary on `PATH`. The test fails if it cannot build or run the monitor.

## Recovery and cancellation evidence

`tests::drop_apply_at_each_await_and_recover` covers seven cases. It drops `apply` without polling it in the first case and polls it by hand in the other six. It tests the first `get`, the point before the first CAS is sent, and both sides of the first CAS commit. It also tests the second `get` after a timeout and the second CAS after a conflict. Each case checks the full record and counts reads and sent CAS requests separately. A drop before polling issues no requests. A drop after the read but before the CAS send issues one read and no CAS requests. The same client completes an unrelated operation and then retries the original ID without a second commit.

[`dst::recovery::seeded_tcp_drop_apply_at_each_await_passes_monitor`](crates/ledger-sim/src/dst/recovery.rs) runs five cuts on each of 32 seeds (`0..32`). It covers the first `get`, a discarded CAS, a committed CAS with no reply, a retained CAS, and the second `get` after a CAS timeout. A server signal marks each cut before the test drops `apply`. The retained CAS reaches the atomic write after the same-ID retry reads, so the retry conflicts and then returns `AlreadyApplied`. Each cut checks the full record and makes sure that the request counter stays fixed for two RPC deadlines after the drop. The same client retries the cancelled ID and completes an unrelated write.

[`dst::recovery::seeded_tcp_drop_after_read_before_cas_send_passes_monitor`](crates/ledger-sim/src/dst/recovery.rs) adds a sixth TCP cut on the same 32 seeds. The test drops `apply` after the read reply and before the CAS send. The server sees one read and no CAS frames, and the record does not change. The same client commits an unrelated operation first, then commits the original ID once.

[`dst::recovery::seeded_tcp_recovery_after_exhaustion_and_cancel_passes_monitor`](crates/ledger-sim/src/dst/recovery.rs) runs the same 32 seeds. The store discards both CAS requests in the first call, which uses its full two-attempt budget. A competing writer forces a conflict in the next call. The store stalls that call's second CAS, and the test drops `apply`. Once the faults end, the same ID returns `Applied` in one attempt, with balance `18`, version `2`, and IDs `[1, 0]`. The same client can then commit an unrelated operation.

All three TCP tests use seeded TCP delays of 1–4 ms, a 50 ms RPC deadline, and a two-second simulation limit per run. Each `apply` gets at most two attempts. The Veil monitor must return `LEGAL` for every trace. The model uses a timeout transition for a discarded or detached CAS. The test also uses that transition to close the model slot after a read with no CAS send. The Rust tests, not the monitor, check cancellation, retry budgets, and the absence of new frames for 100 ms after a drop.

## Mutation evidence

From the repository root, build the monitor first:

```sh
(cd verification/veil && lake build ledger-monitor)
```

Run [`scripts/check-mutations.sh`](scripts/check-mutations.sh) from the repository root with Python 3 and the pinned Rust and Lean tools above. The script copies the prebuilt monitor into a temporary directory and runs it from there. Lean reads the prebuilt dependencies from the checkout without running Lake. The script runs the reference checks first, changes one input at a time, and removes the temporary directory on exit. It does not write to the checkout. Each check needs the expected failure message and exit status. A build or tool error does not count as a kill.

| Mutant | Check that rejects it |
| --- | --- |
| Invert `contains_op_id`'s equality check | `cargo test --locked -p ledger-core` exits `101`. `scripts/extract-lean.sh --check` exits `1` with a generated Lean diff. |
| Return the version as the balance in `AlreadyApplied` | `cargo test --locked -p ledger-client` and `dst::seeded_tcp_traces_pass_veil_monitor` both exit `101`. The TCP test reports `AlreadyApplied must return the read snapshot`. |
| Remove the version limit from Veil's `validWrite` | `lean --setup` exits `1` with a `noWrap` invariant failure. |
| Disable Veil's `casCommit` with `require False` | `lean --setup` exits `1` because the `depositCommits` witness is unsatisfiable. |
| Change a trace's commit balance from `15` to `16` | `ledger-monitor` exits `1` with `REJECTED: line 3: record mismatch`. |

## Shuttle evidence

[`shuttle_test::shared_client_preserves_ledger_under_shuttle`](crates/ledger-client/src/shuttle_test.rs) runs 256 random schedules using default seed `0` (overridable via `SHUTTLE_RANDOM_SEED`), with an eight-attempt cap per call, and makes sure that all 256 complete. Three threads share one `Arc<LedgerClient<InMemoryStore>>`. Each thread makes three calls. Together they issue deposits, withdrawals, an overdraft, and overlapping repeats of two IDs. The test checks the balance after each reported commit, the version sequence, and that each of the four valid IDs commits once. After the threads finish, the test retries all four IDs. Each retry must return `AlreadyApplied` with the same final balance and version.

The `shuttle` feature swaps the store's lock for `shuttle::sync::Mutex` only in `ledger-client` unit tests. The public library always uses `std::sync::Mutex` and depends only on `ledger-core`. Run these commands from the repository root with the same `PATH` as above:

```sh
cargo test -p ledger-client --features shuttle --locked --lib shuttle_test::shared_client_preserves_ledger_under_shuttle -- --exact --nocapture
cargo clippy --workspace --all-targets --locked --all-features -- -D warnings
```

## Ephyra evidence

[Datadog Ephyra](https://github.com/datadog-labs/ephyra) 0.0.2 checks three properties in [`ledger-ephyra`](crates/ledger-ephyra/tests/properties). An oracle is a separate model that predicts the expected result. These tests use a ledger oracle with wider integers to detect overflow. Ephyra checks each generator's support predicate, which defines valid inputs. It also checks the shrinkers that remove events from a failing trace and the mutations that change nearby inputs.

| Property | Scope per generated case |
| --- | --- |
| `planner_matches_reference` (P1–P3, no panic) | Up to 32 deposits, withdrawals, and retries over eight IDs. The generator samples zero amounts and full-width values, including `u64::MAX - 1` and `u64::MAX` for balance and version. The test compares each decision and record. |
| `faults_and_cancellation_match_reference` (P1–P5) | Up to 32 scheduled calls over eight IDs. Each call has one to five attempts plus fault-free follow-up calls on the same client. |
| `overlapping_clients_match_reference` (P1–P3) | Up to 32 waves of three clients on one `InMemoryStore`. Each client has one to three attempts per call. Reads overlap before any client sends its CAS. The test checks each conflict against the store version just before that CAS. The oracle checks outcomes against read snapshots and replays the ordered commits. |

Each fault schedule draws a clean reply, conflict, read timeout, CAS timeout before or after commit, or late CAS. The test drops futures before polling, during `get`, before the CAS send, and before or after commit. A cut applies only if the call reaches it. The test compares the exact record and request counts before and after the drop. The schedule chooses whether to retry the same ID or run an unrelated write first. A retained CAS can commit later or lose to a newer version.

Run from the repository root. If the CLI is not installed, run `cargo install ephyra-cli --version 0.0.2 --locked`. Use `cargo install --list` to confirm the version.

```sh
export PATH="$HOME/.elan/bin:$HOME/.cargo/bin:$PWD/.tools/bin:$PATH"
ephyra check
```

All three generators passed with 100,000 inputs each and zero discards.

Use the pinned Rust nightly to measure branch coverage. The commands create fresh profiles, so you do not need artifacts from earlier runs. The client unit tests cover the zero-attempt configuration that the generated schedules do not use.

```sh
rustup component add --toolchain nightly-2026-11-25 llvm-tools
run=$(mktemp -d)
export CARGO_TARGET_DIR="$run/target"
export RUSTUP_TOOLCHAIN=nightly-2026-11-25
export RUSTFLAGS='-C instrument-coverage -Z coverage-options=branch'
export LLVM_PROFILE_FILE="$run/%m_%p.profraw"
EPHYRA_SEED=701 EPHYRA_COVERAGE_FILTER=ledger_client \
  ephyra test --dir "$run/ephyra" -p ledger-ephyra --locked --features coverage
LLVM_PROFILE_FILE="$run/client.profraw" cargo test -p ledger-client --locked --lib

llvm="$(rustc --print target-libdir)/../bin"
properties=$(find "$CARGO_TARGET_DIR" -type f -perm -100 -name 'properties-*')
client=$(find "$CARGO_TARGET_DIR" -type f -perm -100 -name 'ledger_client-*')
"$llvm/llvm-profdata" merge -sparse "$run/ephyra/profraw/"*.profraw "$run/client.profraw" \
  -o "$run/combined.profdata"
"$llvm/llvm-cov" report "$properties" -object "$client" -instr-profile "$run/combined.profdata" \
  crates/ledger-core/src/lib.rs crates/ledger-client/src/lib.rs
```

All three properties passed 256 cases each with zero discards. All seven client unit tests passed. Together these runs covered 100% of the measured lines, functions, and branch outcomes:

| Production file | Lines | Functions | Branch outcomes |
| --- | --- | --- | --- |
| `ledger-core/src/lib.rs` | 38/38 | 3/3 | 8/8 |
| `ledger-client/src/lib.rs` | 57/57 | 9/9 | 4/4 |

## What is not covered?

- The refinement covers the pure planner. It does not prove that the Rust driver implements Veil's retry, timeout, or compare-and-set behavior. P4 and P5 have test evidence, not end-to-end proofs.
- Ephyra samples bounded traces. Its shared-store scheduler polls one wave at a time. Its fault fixture tests specific cut points and late-write release points, not every timing or store implementation. Full coverage of measured lines and branch outcomes does not prove that all combinations work.
- Turmoil uses fixed network layouts and scripted RPC faults. It does not cover arbitrary packet loss, crashes, external stores, or all schedules.
- Veil omits retry budgets, read timeouts, and cancellation. The monitor checks recorded model actions, not every TCP event or later client activity.
- Shuttle samples schedules of an in-memory store. It does not test sockets. Only the planner tests seed versions near overflow.
- The mutation script checks five specific changes. It does not measure how many other faults the tests can catch.
- The planner proof does not model allocation failures, vector capacity in bytes, or resource exhaustion. Veil does not distinguish the Rust rejection reasons.

## Trusted Computing Base (TCB)

The TCB is what we rely on for the results to mean what we claim. As we add tools, we will record their versions and what each result assumes.

- Step 2 tests rely on the Rust compiler, the test runner, proptest's input generation, and the test assertions. Client tests also rely on Tokio and the scripted store.
- Veil uses Lean `v4.36.0` and Veil commit `d618dab314bf67d96f78e1ef226e9b2eb45f9080`. The BFS result relies on Veil's executable model, state fingerprints, and Lean's interpreter. The symbolic traces rely on Veil's encoding and cvc5 `1.3.2` for satisfiability.
- For induction, `veil.smt.trust` is `false`. Lean reconstructs the cvc5 proofs and checks them in its kernel. Veil also proves that actions preserve fields they do not change. The 56 generated theorems depend only on Lean's standard `propext`, `Classical.choice`, and `Quot.sound`. The result still depends on the model expressing the intended store and client rules.
- The core proofs rely on the accuracy of Charon's Rust extraction, Aeneas's Lean translation, and Aeneas's Rust standard library models. The pins are Charon `bea3fcc27f625ee05ffe2a1acd1d761e8d2f32b9` with Rust `nightly-2026-11-25`, and Aeneas `e70d34ee2348bcac07f69e6ae5b0c874781d2965` with Lean `v4.36.0`.
- The simulation relies on Turmoil `0.6.6`, the test TCP store, and the trace recorder. The monitor relies on Veil's executable definitions, Lean's compiler, and the parser that maps trace lines to action labels. Shuttle `0.9.12` explores schedules through the instrumented lock and thread operations.
- Ephyra 0.0.2 relies on the Rust and LLVM coverage maps, the generators, the ledger oracle, and the poll scheduler. The fault fixture models the store rules. It does not test an external store.
- All results depend on the scope of the check. The store rules in the specification are assumptions until there is evidence that a store meets them.
