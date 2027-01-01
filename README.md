# Ledger

Ledger is a minimal toy systems project for practicing layered verification end to end. One account lives in a shared store. Clients deposit or withdraw funds, and retrying with the same operation ID must not apply an operation twice.

The process follows Marc Brooker's post ["Building Correct Systems Software"](https://brooker.co.za/blog/2026/11/30/correctness.html).

Read the [specification](SPEC.md) for the rules. See the [verification tracker](VERIFICATION.md) for evidence and open checks.

```mermaid
flowchart LR
    Client -->|plans| Core
    Client -->|reads| Store
    Client -->|writes| Store
```

## Correctness Process

Each layer answers a question the previous layer cannot. The layers build on one another:

1. **Spec.** Write the safety and liveness rules, assumptions, and component boundaries first. This gives every later check a fixed target. The rules are in [SPEC.md](SPEC.md); evidence is tracked in [VERIFICATION.md](VERIFICATION.md).
2. **Pure core / I/O client split.** Keep decision logic in a small, safe, deterministic core with no I/O. Keep retries, timeouts, and store calls in a thin client. This makes the core easy to test, model, and prove, and isolates concurrency in one place.
3. **Veil BFS + cvc5 inductive invariants.** Explore small sets of model states to find concrete counterexamples and reachable cases. Then prove the invariant holds initially and is preserved by every step with cvc5. Exploration finds unexpected states; the inductive proof covers unbounded ones.
4. **Aeneas/Lean direct and refinement proofs.** Prove with Aeneas and Lean that the Rust core cannot panic and that it follows the Veil model's transitions. This connects the executable code to the model.
5. **Turmoil DST + Lean runtime monitoring + Shuttle.** Run the async client under simulated conflicts and lost replies, with a monitor checking runtime observations. Then use Shuttle to test thread interleavings and cancellation. These layers cover retries, failures, and concurrency that the core proof cannot see.
6. **Non-vacuity / witness rules / mutation testing.** Show that properties allow real behavior and are not vacuously true. Break rules on purpose and confirm the checks fail. This guards against checks that pass for the wrong reason.
7. **Ephyra property-based testing (complete).** Generate planner traces, store faults, cancellations, and overlapping client calls. Compare each result with an independent ledger model. Use coverage to find paths the generators miss. See the [run commands and results](VERIFICATION.md#ephyra-evidence).

## Build and Verify

1. Write the specification and start the verification tracker.
2. Build the Rust planner. Test examples and generated cases.
3. Write the Veil model. Explore small sets of states and show that key cases occur.
4. Use cvc5 to prove safety rules for the model.
5. Use Aeneas and Lean to prove that the Rust planner follows the model and does not panic.
6. Build the async client. Use Turmoil and a monitor to test retries and failures.
7. Use Shuttle to test thread order. Break rules on purpose to find gaps in the checks.
8. Run [Ephyra](VERIFICATION.md#ephyra-evidence) to test generated operations, retries, and cancellation.
