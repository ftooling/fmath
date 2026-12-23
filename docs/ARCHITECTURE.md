# Architecture

```text
crates/
  fmath-core/
    bigint.rs        arbitrary-precision signed integers (base 10^9 limbs)
    rational.rs      normalized exact rationals, floor/ceil, powers
    expr.rs          AST, recursive-descent parser, exact and f64 evaluators
    poly.rs          sparse multivariate polynomials, rational functions
    equiv.rs         equivalence checker, deterministic counterexample search
    interval.rs      exact rational interval arithmetic and bounds proofs
    matrix.rs        exact determinant, multiply, trace, transpose, identity
    stats.rs         exact mean, median, variance, bounds check
    run.rs           shell-free bounded subprocess runner
    sexpr.rs         SMT-LIB2 S-expression parser/renderer
    lean.rs          Lean 4 / Lake fail-closed backend
    smt.rs           Z3 SMT-LIB2 backend and model extraction
    sympy_adapter.rs optional AST-to-SymPy read-only bridge
    ledger.rs        SQLite claims, attempts, status invariants, reports
    doctor.rs        honest availability diagnostics
    panel.rs         shared panel JSON contract and bounded builders
  fmath-mcp/
    registry.rs      canonical SHA-256 schema lock
    tools.rs         11 locked tools and handlers
    lib.rs           rmcp ServerHandler and stdio transport
    main.rs          fmath-mcp binary
    schema-lock.json checked-in tool schema hashes
  fmath-cli/
    main.rs          fmath binary
plugin/
  fcode-plugin.toml  v2 vertical pack (Proof Cobalt, modes, panels, commands, MCP bridge)
  prompts/vertical.md
docs/
examples/
scripts/
  check-repo-hygiene.sh  repository hygiene gate
  check-hygiene.sh       backwards-compatible delegate
.github/workflows/
  ci.yml      rust, supply-chain and workflows jobs
  release.yml v* tag binary and plugin bundle release
```

## Data flow

1. A caller (CLI, MCP client, or fcode mode) records a claim in the ledger.
2. Native exact checks (`eval_exact`, `check_equivalence`, `bounds`, `stats`,
   `matrix`) return deterministic results and counterexamples.
3. For formal proof, `lean_check_proof` or `smt_check` runs the external backend
   on an isolated temporary file under strict limits.
4. When a `claim_id` is supplied, the backend result is stored as a proof attempt
   with an input SHA-256 and a transcript SHA-256. QED promotion uses the stored
   attempt id, never a caller-supplied boolean.
5. Panels and exports read the ledger and emit strict, bounded JSON or reports.

## Native exact engine

`BigInt` uses little-endian base `10^9` limbs with sign-magnitude arithmetic and
binary-search long division. `Rational` normalizes sign and GCD on every
operation and never uses floating point. The expression parser is a small
recursive-descent grammar over rational literals, variables, `+ - * / ^`, unary
sign and whitelisted functions. Exact evaluation supports rational arithmetic,
`abs`, `floor`, `ceil`, `min` and `max`; transcendental functions are numeric
only.

Equivalence checking first converts both sides to rational functions with
sparse multivariate polynomials and cross-multiplies. When both sides are in the
rational-function fragment, the result is exact. Otherwise the checker runs a
deterministic rational grid (or fixed-seed LCG for four or more variables) and
returns the first counterexample, or `unknown` if all samples agree. SymPy is
consulted only when requested, and only through the safe AST bridge.

Interval arithmetic propagates exact rational enclosures for arithmetic,
non-negative integer powers, `abs`, `floor`, `ceil`, `min` and `max`. A bounds
check is `proven` only when the enclosure is inside the requested bounds. If
not, deterministic samples inside the box can refute it; otherwise the result is
`unknown`.

## Error surface

Every failure maps to a typed `FmathError` with a stable `code_for` string used
by MCP structured errors (`backend_unavailable`, `ledger_invariant`,
`division_by_zero`, `limit_exceeded`, and so on). Missing optional backends are
never represented as generic parse failures.

## Resource limits

| Surface | Limit |
|---|---|
| Expression text | 64 KiB |
| Expression AST | 4096 nodes, depth 256 |
| Numeric/symbolic power | 64 (symbolic) or 100000 (rational exact eval, max 100000 result digits) |
| Polynomial terms | 50,000 per polynomial |
| Expression nesting | 256 operators or parentheses (pre-scan before recursion) |
| Matrices | 64x64 |
| Lean source | 512 KiB, at most 64 auditable declarations |
| Lean timeout | 100..=300000 ms, default 30000 ms |
| Lean construct policy | compile-time execution constructs rejected before spawn |
| Z3 script | 512 KiB, timeout 100..=120000 ms, memory 16..=16384 MB |
| Output capture per stream | 1 MiB |
| Claim metadata updates | method 256 B, goal_state 64 KiB, counterexample JSON 64 KiB, transcript JSON 512 KiB, proof 512 KiB |
| Panel payload | 256 KiB |
| MCP report export | 4 MiB |
