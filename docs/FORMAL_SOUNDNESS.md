# Formal soundness and threat model

This document describes what each `fmath` verdict actually means, what can go
wrong, and which invariants are enforced mechanically.

## Verdict taxonomy

| Verdict | Evidence | What it proves |
|---|---|---|
| `equivalent` via `rational_function_normalization` | `lhs.num * rhs.den - rhs.num * lhs.den == 0` in exact polynomial arithmetic | Identity of rational functions on the common domain where denominators are non-zero |
| `not_equivalent` via normalization | Non-zero cross-multiplied polynomial | The rational functions differ; a sampled counterexample is included when found |
| `refuted` via sampling | One rational assignment with both sides defined and different numeric values beyond tolerance | The universal identity is false; this is conclusive even though sampling is incomplete |
| `unknown` via sampling | All samples agreed, no symbolic proof | Nothing universal; treat as `checked_numeric` at best |
| `smt_unsat` | Single clean Z3 `unsat` on the stored SMT-LIB2 script | The asserted constraints are inconsistent; it proves the intended goal only if the script faithfully asserts the negated goal |
| `qed_formal` | Lean exit 0, no errors, no `sorry`/`admit`, named declaration, complete `#print axioms` audit, approved axioms only | The Lean kernel checked the named declaration under the reported axioms |
| `refuted` in the ledger | Non-null counterexample attached | The claim is false under that assignment; statement fidelity is still the caller's responsibility |

## Lean gate

The Lean backend fails closed on any of these conditions:

- missing Lean/Lake executable or non-zero spawn result;
- wall-clock timeout (process killed) or truncated output;
- compiler error diagnostics or non-zero exit;
- `sorry` or `admit` tokens outside comments and string literals;
- warning containing `declaration uses 'sorry'`;
- no named `theorem` or `lemma` declarations (anonymous `example`-only files are
  rejected from QED);
- missing `#print axioms name` output for any named declaration;
- `sorryAx`, `admit`, or any axiom outside the approved whitelist;
- compile-time code execution constructs such as `#eval`, `run_cmd`, `run_elab`,
  `macro`, `syntax`, `elab`, `unsafe`, `implemented_by`, `extern`, `initialize`
  and `add_decl` (rejected with a validation error before Lean is spawned);
- `native_decide` trust axioms such as `Lean.ofReduceBool` and
  `Lean.trustCompiler` when not explicitly approved (they are not in the default
  whitelist).

Default approved axioms are `propext`, `Classical.choice`, and `Quot.sound`.
MCP tool calls cannot widen this whitelist. Extra trusted axioms require an
operator decision outside the model tool surface: the MCP server reads
`FMATH_LEAN_APPROVED_AXIOMS` from its startup environment, and the local CLI
offers `--approve-axiom` for the same operator action. `sorryAx` and `admit`
are filtered out of the approved set even if requested.
The source scanner strips line comments (`--`), nested block comments
(`/- ... -/`) and double-quoted strings before searching for identifiers, so a
theorem named `no_sorry` is not falsely rejected while a comment cannot hide a
real `sorry` tactic from Lean itself.

Limits: source 512 KiB, timeout clamped to 100..=300,000 ms, stdout/stderr 1 MiB
each, at most 64 named declarations and 64 AST/expression depth bounds. The check
is a compile of an isolated temporary `.lean` file with `#print axioms` appended.
It does not import the file into a pre-existing project module namespace and it
does not run `lean4checker`; it relies on Lean's own kernel. A statement can still
be the wrong formalization of the intended theorem. Statement fidelity remains a
human and reviewer responsibility.

## Z3 gate

- The script is written to a temporary `.smt2` file and passed without a shell.
- `-T:<seconds>` and `-memory:<MB>` are passed to Z3, and the parent process also
  kills the child at the exact millisecond timeout and caps output at 1 MiB per
  stream.
- `sat`, `unsat` and `unknown` are parsed from top-level S-expressions.
- The script must parse as top-level S-expressions and contain at least one
  top-level `(check-sat)`. The number of parsed status atoms must equal the
  number of `check-sat` commands, which blocks `(echo "unsat")` spoofing.
- Scripts may not set `:timeout`, `:memory_max_size` or
  `:memory_high_watermark`; those options are owned by `fmath`.
- Only a single clean `unsat` with exit 0, no parse errors and no truncation
  counts as QED. Multiple `check-sat` decisions never count as QED.
- On `sat`, a second run appends `(get-model)` when the original script had a
  single trailing `(check-sat)` and no `(get-model)`. `define-fun` definitions
  are extracted into structured bindings and functions.
- Timeouts return `status: "timeout"`; solver errors return `status: "error"`.
- The proof obligation must be encoded as the negation of the goal. `fmath` does
  not silently rewrite or reinterpret SMT scripts.

## SymPy bridge

- Expressions are parsed by the Rust parser, not by Python.
- The JSON AST contains only `num`, `var`, `neg`, `add`, `mul`, `div`, `pow` and
  whitelisted `func` nodes.
- The fixed Python script constructs SymPy objects recursively and never calls
  `sympify`, `eval` or `exec` on input. It runs with `python3 -I -B -c`, bounded
  numeric digits and a 10 second timeout.
- SymPy is optional. Absence is reported by `math_doctor` and never blocks the
  native engine. SymPy `simplify(lhs - rhs) == 0` is reported with its own
  method label, not as a kernel proof. A non-zero simplified result is reported
  as `unknown`, not `not_equivalent`, because incomplete CAS simplification is
  not a refutation; a deterministic counterexample is still checked first.

## Ledger invariants

SQLite tables `claims` and `proof_attempts` record the statement, assumptions,
status, method, proof/script, counterexample, goal state, transcript, input hash,
duration and timestamps.

- `qed_formal` requires `attempt_id` pointing at an attempt for the same claim
  with `backend == "lean"`, `qed == true`, `status == "qed"` and a transcript that
  passes `transcript_is_lean_qed` (no sorries, no unapproved axioms, no errors,
  non-empty declarations with `axioms_reported` and `axioms_ok` true, and no
  forbidden axiom names in any declaration).
- `smt_unsat` requires an attempt for the same claim with a `z3` backend, clean
  single `unsat`, no errors and no timeout.
- `refuted` requires a non-null counterexample.
- `checked_numeric` requires a non-empty method label.
- `update_claim` bounds caller-supplied `method` (256 B), `goal_state` (64 KiB),
  counterexample JSON (64 KiB), `transcript` JSON (512 KiB) and `proof` (512 KiB),
  and rejects nonexistent or cross-claim `attempt_id` references for every
  status transition.
- The client cannot promote a claim to `qed_formal` or `smt_unsat` by editing a
  transcript through `ledger_update_claim`: verified statuses replace the claim
  transcript with the stored attempt transcript taken from the backend result.
- A backend result claiming QED whose transcript fails the gate is rejected as a
  ledger invariant error and never stored as `qed == true`.

## Process and path safety

- No external tool is invoked through a shell; arguments are passed as vectors.
- Child processes on Unix start from a scrubbed environment containing only
  loader, home, temp, locale and Lean/Lake toolchain variables plus explicit
  per-call additions. Ambient API keys and unrelated secrets are not inherited.
- MCP input paths are canonicalized and must remain under the workspace root;
  symlinks that escape are rejected by canonicalization.
- MCP export paths must be relative, contain no `..` or prefixes, must not be
  symlinks, and their nearest existing ancestor must canonicalize inside the
  workspace.
- MCP inline inputs are bounded; expression ASTs, matrix/integer sizes, source
  sizes, output sizes and panel payloads have explicit caps.
- `panel_snapshot` validates exact top-level keys, tones, log levels, table
  shapes and the 256 KiB limit.

## Known limitations and roadmap

- No Rust-to-Lean extraction (Aeneas, Hax, Verus or Kani) yet.
- No long-lived LSP or Pantograph interactive goal loop yet; goal inspection uses
  Lean's diagnostic/`trace_state` output.
- `Lean.ofReduceBool` and `Lean.trustCompiler` require explicit approval today;
  a future policy layer can require a separate operator profile for them.
- Optional external `lean4checker` re-validation and `lake build --wfail` can be
  added without changing the status contract.
- Counterexample sampling is deterministic and intentionally incomplete. A
  `unknown` result from sampling must never be reported as a proof.
