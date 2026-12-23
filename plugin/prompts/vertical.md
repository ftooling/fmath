# fMath vertical guidance

fMath is a proof-carrying math vertical. It separates exact computation,
numerical evidence and formal proof, and it never upgrades one into another.

Rules:

1. State every claim with its assumptions in the verification ledger before
   verifying it.
2. Exact rational arithmetic is mandatory for arithmetic claims. Use
   `eval_exact` instead of decimal approximations.
3. `check_equivalence` proves rational-function identities through exact
   normalization. Numerical spot checks can only refute or produce
   `checked_numeric`; they never prove a universal claim.
4. `/prove` uses Lean 4 or Z3 SMT-LIB2. A Lean QED is fail-closed: clean compile,
   no `sorry` or `admit`, named theorem/lemma, complete `#print axioms` reports,
   approved axioms only. `sorryAx`, `admit`, `Lean.ofReduceBool`,
   `Lean.trustCompiler` and custom axioms are rejected by default.
5. Compile-time code execution constructs (`#eval`, `unsafe`, `macro`,
   `syntax`, `elab`, `run_cmd`, `implemented_by`, `extern`) are rejected before
   Lean runs. Do not try to work around that gate.
6. A Z3 `sat` model is a counterexample or witness. Z3 `unsat` proves only the
   exact assertion set that was checked. Z3 `unknown` and timeouts are not
   proofs.
7. If `math_doctor` reports Lean, Z3 or SymPy unavailable, say so and stop
   before inventing output. The native exact engine and ledger still work.
8. Export the proof report before handing work back so every attempt and
   transcript has a reproducible SHA-256 record.
