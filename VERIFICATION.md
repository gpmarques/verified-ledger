# Verification tracker

This table records evidence, not plans. A blank mark (`—`) means no evidence yet. When a check passes, record the named theorem or test and its exact bounds or limits, not just the tool name.

The `Assumptions` column maps each row to the assumptions in [SPEC.md](SPEC.md): `A1`–`A3` and store semantics `S1`–`S2`.

| Requirement | Assumptions | Unit/Prop Tests | Veil BFS | cvc5 Invariant | Aeneas/Lean | Turmoil DST + Monitor | Shuttle | Status |
| --- | --- | --- | --- | --- | --- | --- | --- | --- |
| P1 | A1, S1, S2 | — | — | — | — | — | — | Not covered |
| P2 | A1, S1, S2 | — | — | — | — | — | — | Not covered |
| P3 | A1, A3, S1, S2 | — | — | — | — | — | — | Not covered |
| P4 | A1, A2, A3, S1, S2 | — | — | — | — | — | — | Not covered |
| P5 | A1, A3, S1, S2 | — | — | — | — | — | — | Not covered |
| Core no-panic | — | — | — | — | — | — | — | Not covered |
| Core refines Veil | — | — | — | — | — | — | — | Not covered |
| Multi-threaded client safety | A1, A3, S1, S2 | — | — | — | — | — | — | Not covered |
| Async cancellation safety ([P5](SPEC.md)) | A1, A3, S1, S2 | — | — | — | — | — | — | Not covered |
| Non-vacuity / Witness rules | A1, A2, A3, S1, S2 | — | — | — | — | — | — | Not covered |
| Mutation testing | A1, A2, A3, S1, S2 | — | — | — | — | — | — | Not covered |

## What is not covered?

- [ ] Step 2: Test balance and version limits, zero amounts, and repeat IDs in the core.
- [ ] Step 3: Explore small Veil model states. Show traces that reach commits, rejections, conflicts, and retries after a lost reply.
- [ ] Step 4: Use cvc5 to show that the initial model satisfies its safety rules and each step preserves them. This alone does not prove P4.
- [ ] Step 5: Use Aeneas and Lean to show that the Rust planner cannot panic and follows the Veil model.
- [ ] Step 6: Use Turmoil to simulate conflicts and lost replies. Use a monitor to check observed outcomes and test P4 when the store recovers.
- [ ] Step 7: Use Shuttle to test thread order and cancellation. Break rules on purpose and confirm that the checks catch the faults.

## Trusted Computing Base (TCB)

The TCB is what we rely on for the results to mean what we claim. As we add tools, we will record their versions and what each result assumes.

- Core tests rely on the Rust compiler, the test runner, and the rules the tests check.
- Model checks rely on the Veil model, the state explorer, and the cvc5 solver and its input.
- Proofs rely on Aeneas translating Rust correctly, the Lean proof checker, and the definitions and assumptions the proof uses.
- Client tests rely on the Turmoil simulator, the monitor, and the Shuttle schedule runner. They cover the failures and schedules that they exercise.
- All results depend on the scope of the check. The store rules in the specification are assumptions until there is evidence that a store meets them.
