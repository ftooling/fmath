# Examples

## Lean 4

```bash
fmath verify-lean examples/lean/add_zero.lean --json
```

`add_zero.lean` is a small named theorem using Lean's standard library. It only
returns `qed: true` when a local Lean 4 installation is available and passes the
axiom gate. Without Lean installed, `fmath` returns `backend_unavailable`.

## SMT-LIB2

```bash
fmath verify-smt examples/smt/unsat_contradiction.smt2 --json
fmath verify-smt examples/smt/sat_counterexample.smt2 --json
```

- `unsat_contradiction.smt2` asserts `x > 0` and `x < 0`, so a clean `unsat`
  discharges that assertion set.
- `sat_counterexample.smt2` asks for an integer strictly between 3 and 5, so a
  `sat` result comes back with a structured model binding for `x`.

Both require a local `z3` binary; otherwise `fmath` returns
`backend_unavailable` instead of pretending to check.
