# Contributing

Thanks for improving `fmath`.

The shared way of working (issues, `/assign` and `/unassign`, pull requests,
review and merge) is defined once in the organization
[CONTRIBUTING.md](https://github.com/ftooling/.github/blob/main/CONTRIBUTING.md).
This file holds only the technical rules for `fmath`.

## Development checks

```bash
just check      # fmt, clippy, tests and repository hygiene
just workflows  # actionlint + zizmor
just deny       # cargo deny check
just schema-lock
```

All Cargo commands respect `CARGO_BUILD_JOBS=2` in the justfile to keep parallel
memory pressure low. You can override it in the environment. `just ci` runs the
full local gate set in one pass.

Before cutting a release, verify the checked-in MCP schema lock without modifying
it:

```bash
cargo run -q -p fmath-mcp --example schema-lock | diff -u crates/fmath-mcp/schema-lock.json -
```

## Rules

- Edition 2024 and `unsafe_code = "forbid"` in every crate.
- Do not add `chrono`; time handling uses `jiff`. `cargo deny check` enforces the
  ban.
- Keep exact computation, numerical evidence and formal proof statuses strictly
  separate. Sampling, numeric spot checks and SymPy simplification never become
  `qed_formal` or `smt_unsat`.
- Do not weaken the Lean 4 QED gate. `sorry`, `admit`, missing declarations,
  missing axiom reports, unapproved axioms and compile-time execution constructs
  must stay rejected. Security-relevant changes need a negative test proving the
  fail-closed path.
- Keep the Z3 runner shell-free with timeout, memory and output bounds, and keep
  the `check-sat` status count check and option override rejection intact.
- Keep the SymPy bridge AST-only. Never pass input to `sympify`, `eval` or
  `exec`.
- Every MCP tool schema change regenerates `crates/fmath-mcp/schema-lock.json`
  with `just schema-lock`; review and commit the schema diff together with the
  code change.
- Keep MCP paths confined to the workspace root and exports relative with no
  parent traversal or symlink escape.
- Keep panel payloads on the shared `schema_version: 1` contract, bounded to
  256 KiB.
- No shell construction in CLI, MCP or plugin processes. Argument vectors only.
- No em-dash characters (U+2014) in source, docs, comments or commits.
- Add tests for every behavior change. New proof, ledger or boundary behavior
  needs positive and negative coverage.
- Tests use synthetic fixtures.

## License

By contributing you agree that your contributions are licensed under
AGPL-3.0-or-later.
