# Verification tracker

This table records evidence, not plans. A blank mark (`—`) means no evidence yet. When a check passes, record the named theorem or test and its exact bounds or limits, not just the tool name.

The `Assumptions` column maps each row to the assumptions in [SPEC.md](SPEC.md): `A1`–`A3` and store semantics `S1`–`S2`.

| Requirement | Assumptions | Unit/Prop Tests | Veil BFS | cvc5 Invariant | Aeneas/Lean | Turmoil DST + Monitor | Shuttle | Status |
| --- | --- | --- | --- | --- | --- | --- | --- | --- |
| P1 | A1, S1, S2 | `reject_overdraft`, `reject_balance_and_version_overflow`, `returns_rejected_without_writing` (one client, one attempt), `prop_plan_preserves_invariants` (256 cases), `prop_random_sequence_matches_reference` (256 sequences of up to 64 calls) | — | — | — | — | — | Tested |
| P2 | A1, S1, S2 | `deposit_and_withdraw_happy_path`, `prop_plan_preserves_invariants` (256 cases), `prop_random_sequence_matches_reference` (256 sequences of up to 64 calls), `retries_after_cas_conflict_and_succeeds` (one client, two attempts, one scripted competing write) | — | — | — | — | — | Tested |
| P3 | A1, A3, S1, S2 | `deduplicate_existing_op_id`, `prop_random_sequence_matches_reference` (256 sequences of up to 64 calls), `deduplicates_after_timeout_with_committed_write` and `returns_retries_exhausted_and_recovers_on_same_op_id` (single-client scripts, two attempts per call at most) | — | — | — | — | — | Tested |
| P4 | A1, A2, A3, S1, S2 | `reject_zero_amount`, `config_rejects_zero_retries`, `retries_after_cas_conflict_and_succeeds`, `deduplicates_after_timeout_with_committed_write`, `retries_after_timeout_before_commit_and_succeeds`, `returns_retries_exhausted_and_recovers_on_same_op_id` (single-client fault scripts, two attempts per call at most) | — | — | — | — | — | Tested |
| P5 | A1, A3, S1, S2 | — | — | — | — | — | — | Not covered |
| Core no-panic | — | Five planner examples named above, `prop_plan_preserves_invariants` (256 cases with up to 16 stored IDs), `prop_random_sequence_matches_reference` (256 sequences of up to 64 calls across eight IDs) | — | — | — | — | — | Tested |
| Core refines Veil | — | — | — | — | — | — | — | Not covered |
| Multi-threaded client safety | A1, A3, S1, S2 | — | — | — | — | — | — | Not covered |
| Async cancellation safety ([P5](SPEC.md)) | A1, A3, S1, S2 | — | — | — | — | — | — | Not covered |
| Non-vacuity / Witness rules | A1, A2, A3, S1, S2 | — | — | — | — | — | — | Not covered |
| Mutation testing | A1, A2, A3, S1, S2 | — | — | — | — | — | — | Not covered |

## What is not covered?

- Step 2 tests cover examples and generated inputs, not all records. They do not prove that the core cannot panic or test allocation failures.
- The client fault scripts run one client at a time. They do not cover concurrent schedules, late commits after a timeout, cancellation (P5), or general liveness.
- [ ] Step 3: Explore small Veil model states. Show traces that reach commits, rejections, conflicts, and retries after a lost reply.
- [ ] Step 4: Use cvc5 to show that the initial model satisfies its safety rules and each step preserves them. This alone does not prove P4.
- [ ] Step 5: Use Aeneas and Lean to show that the Rust planner cannot panic and follows the Veil model.
- [ ] Step 6: Use Turmoil to simulate conflicts and lost replies. Use a monitor to check observed outcomes and test P4 when the store recovers.
- [ ] Step 7: Use Shuttle to test thread order and cancellation. Break rules on purpose and confirm that the checks catch the faults.

## Trusted Computing Base (TCB)

The TCB is what we rely on for the results to mean what we claim. As we add tools, we will record their versions and what each result assumes.

- Step 2 tests rely on the Rust compiler, the test runner, proptest's input generation, and the test assertions. Client tests also rely on Tokio and the scripted store.
- Model checks will rely on the Veil model, the state explorer, and the cvc5 solver and its input.
- Proofs will rely on Aeneas translating Rust correctly, the Lean proof checker, and the definitions and assumptions the proof uses.
- Later client checks will rely on the Turmoil simulator, the monitor, and the Shuttle schedule runner.
- All results depend on the scope of the check. The store rules in the specification are assumptions until there is evidence that a store meets them.
