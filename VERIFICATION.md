# Verification tracker

This table records evidence, not plans. A blank mark (`—`) means no evidence yet. When a check passes, record the named theorem or test and its exact bounds or limits, not just the tool name.

The `Assumptions` column maps each row to the assumptions in [SPEC.md](SPEC.md): `A1`–`A3` and store semantics `S1`–`S2`.

| Requirement | Assumptions | Unit/Prop Tests | Veil BFS | cvc5 Invariant | Aeneas/Lean | Turmoil DST + Monitor | Shuttle | Status |
| --- | --- | --- | --- | --- | --- | --- | --- | --- |
| P1 | A1, S1, S2 | `reject_overdraft`, `reject_balance_and_version_overflow`, `returns_rejected_without_writing` (one client, one attempt), `prop_plan_preserves_invariants` (256 cases), `prop_random_sequence_matches_reference` (256 sequences of up to 64 calls) | `noWrap` ([BFS instance](#veil-evidence)) | `noWrap` ([Lean proof](#veil-evidence)) | — | — | — | Model-checked and proved (abstract model) |
| P2 | A1, S1, S2 | `deposit_and_withdraw_happy_path`, `prop_plan_preserves_invariants` (256 cases), `prop_random_sequence_matches_reference` (256 sequences of up to 64 calls), `retries_after_cas_conflict_and_succeeds` (one client, two attempts, one scripted competing write) | `oneVersionPerCommit` ([BFS instance](#veil-evidence)) | `oneVersionPerCommit`, `readNotAhead` ([Lean proof](#veil-evidence)) | — | — | — | Model-checked and proved (abstract model) |
| P3 | A1, A3, S1, S2 | `deduplicate_existing_op_id`, `prop_random_sequence_matches_reference` (256 sequences of up to 64 calls), `deduplicates_after_timeout_with_committed_write` and `returns_retries_exhausted_and_recovers_on_same_op_id` (single-client scripts, two attempts per call at most) | `exactBalance`, assertions in `recordCommit` and `alreadyApplied` ([BFS instance](#veil-evidence)) | `exactBalance`, `currentSnapshot`, `appliedStaysVisible`, and `doesNotThrow` for both commit actions and `alreadyApplied` ([Lean proof](#veil-evidence)) | — | — | — | Model-checked and proved (abstract model) |
| P4 | A1, A2, A3, S1, S2 | `reject_zero_amount`, `config_rejects_zero_retries`, `retries_after_cas_conflict_and_succeeds`, `deduplicates_after_timeout_with_committed_write`, `retries_after_timeout_before_commit_and_succeeds`, `returns_retries_exhausted_and_recovers_on_same_op_id` (single-client fault scripts, two attempts per call at most) | — | — | — | — | — | Tested |
| P5 | A1, A3, S1, S2 | — | — | — | — | — | — | Not covered |
| Core no-panic | [Vector capacity and allocation](#core-evidence) | Five planner examples named above, `prop_plan_preserves_invariants` (256 cases with up to 16 stored IDs), `prop_random_sequence_matches_reference` (256 sequences of up to 64 calls across eight IDs) | — | — | `Ledger.Core.plan_spec` ([Lean proof](#core-evidence)) | — | — | Proved for the extracted planner |
| Core refines Veil | [Current snapshot and planner bounds](#core-evidence) | — | — | — | `Ledger.Core.plan_refines` ([Lean proof](#core-evidence)) | — | — | Proved for one planner call |
| Multi-threaded client safety | A1, A3, S1, S2 | — | — | — | — | — | — | Not covered |
| Async cancellation safety ([P5](SPEC.md)) | A1, A3, S1, S2 | — | — | — | — | — | — | Not covered |
| Non-vacuity / Witness rules | A1, A2, A3, S1, S2 | — | — | Six satisfiable traces and the rejected `versionNeverIncreases` claim ([trace bounds](#veil-evidence)) | — | — | — | Verified (Veil) |
| Mutation testing | A1, A2, A3, S1, S2 | — | — | — | — | — | — | Not covered |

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

## What is not covered?

- The refinement covers the pure planner, not Rust's asynchronous client or the store. It does not prove that the Rust client implements Veil's retry, timeout, or compare-and-set behavior.
- Veil omits retry budgets, read timeouts (which have no store effect), and cancellation. It does not prove eventual completion (P4) or cancellation safety (P5).
- The planner proof does not model allocator failures, vector capacity in bytes, or resource exhaustion. Veil does not distinguish the Rust rejection reasons.
- The Rust fault scripts run one client at a time. They do not test concurrent schedules or late commits. Turmoil, the outcome monitor, Shuttle, and mutation testing remain open.

## Trusted Computing Base (TCB)

The TCB is what we rely on for the results to mean what we claim. As we add tools, we will record their versions and what each result assumes.

- Step 2 tests rely on the Rust compiler, the test runner, proptest's input generation, and the test assertions. Client tests also rely on Tokio and the scripted store.
- Veil uses Lean `v4.36.0` and Veil commit `d618dab314bf67d96f78e1ef226e9b2eb45f9080`. The BFS result relies on Veil's executable model, state fingerprints, and Lean's interpreter. The symbolic traces rely on Veil's encoding and cvc5 `1.3.2` for satisfiability.
- For induction, `veil.smt.trust` is `false`. Lean reconstructs the cvc5 proofs and checks them in its kernel. Veil also proves that actions preserve fields they do not change. The 56 generated theorems depend only on Lean's standard `propext`, `Classical.choice`, and `Quot.sound`. The result still depends on the model expressing the intended store and client rules.
- The core proofs rely on the accuracy of Charon's Rust extraction, Aeneas's Lean translation, and Aeneas's Rust standard library models. The pins are Charon `bea3fcc27f625ee05ffe2a1acd1d761e8d2f32b9` with Rust `nightly-2026-11-25`, and Aeneas `e70d34ee2348bcac07f69e6ae5b0c874781d2965` with Lean `v4.36.0`.
- Later client checks will rely on the Turmoil simulator, the monitor, and the Shuttle schedule runner.
- All results depend on the scope of the check. The store rules in the specification are assumptions until there is evidence that a store meets them.
