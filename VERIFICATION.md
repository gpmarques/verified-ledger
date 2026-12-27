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
| Core no-panic | — | Five planner examples named above, `prop_plan_preserves_invariants` (256 cases with up to 16 stored IDs), `prop_random_sequence_matches_reference` (256 sequences of up to 64 calls across eight IDs) | — | — | — | — | — | Tested |
| Core refines Veil | — | — | — | — | — | — | — | Not covered |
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
export PATH="$HOME/.elan/bin:$HOME/.cargo/bin:$PATH"
cd verification/veil
lake build
```

## What is not covered?

- The model checks an abstraction, not the Rust code. An attempt slot holds a snapshot and can outlive a reply timeout. A retry can use another slot. The model omits retry budgets, read timeouts (no store effect), and cancellation. It does not prove eventual completion (P4) or cancellation safety (P5).
- The Rust tests cover examples and generated inputs. They do not prove that the core cannot panic, and they do not test allocation failures. No Aeneas/Lean proof links the Rust planner to the Veil model.
- The Rust fault scripts run one client at a time. They do not test concurrent schedules or late commits. Turmoil, the outcome monitor, Shuttle, and mutation testing remain open.

## Trusted Computing Base (TCB)

The TCB is what we rely on for the results to mean what we claim. As we add tools, we will record their versions and what each result assumes.

- Step 2 tests rely on the Rust compiler, the test runner, proptest's input generation, and the test assertions. Client tests also rely on Tokio and the scripted store.
- Veil uses Lean `v4.36.0` and Veil commit `d618dab314bf67d96f78e1ef226e9b2eb45f9080`. The BFS result relies on Veil's executable model, state fingerprints, and Lean's interpreter. The symbolic traces rely on Veil's encoding and cvc5 `1.3.2` for satisfiability.
- For induction, `veil.smt.trust` is `false`. Lean reconstructs the cvc5 proofs and checks them in its kernel. Veil also proves that actions preserve fields they do not change. The 56 generated theorems depend only on Lean's standard `propext`, `Classical.choice`, and `Quot.sound`. The result still depends on the model expressing the intended store and client rules.
- Future proofs about Rust will also rely on Aeneas translating Rust correctly.
- Later client checks will rely on the Turmoil simulator, the monitor, and the Shuttle schedule runner.
- All results depend on the scope of the check. The store rules in the specification are assumptions until there is evidence that a store meets them.
