# Changelog

## v0.1.0 - 2026-12-23

- Initial native Rust vertical pack `fmath` for `fcode`.
- `fmath-core`:
  - arbitrary-precision signed integers and normalized exact rationals with no
    floating-point arithmetic in exact paths;
  - expression parser with bounded AST depth and node counts, sparse
    multivariate polynomials and rational-function normalization;
  - symbolic equivalence checking, deterministic counterexample search and
    rational interval bounds proofs;
  - exact matrix determinant, multiply and trace, plus exact statistics helpers;
  - Lean 4 / Lake fail-closed QED gate: no `sorry` or `admit`, named
    declaration required, complete `#print axioms` audit, approved axioms only,
    and compile-time execution constructs rejected before Lean is spawned;
  - Z3 SMT-LIB2 backend with timeout and memory caps, status spoofing checks,
    single-clean-`unsat` QED rule and structured `sat` model extraction;
  - optional SymPy adapter through a whitelisted JSON AST bridge with no
    `sympify`, `eval` or `exec` on input;
  - SQLite proof ledger with status invariants, stored proof attempts,
    SHA-256 input and transcript hashes, bounded metadata and JSON/JSONL/Markdown
    report exports;
  - honest `doctor` diagnostics and strict declarative panel payload builders.
- `fmath-mcp`: 11 typed stdio MCP tools with SHA-256 locked schemas, workspace
  path confinement, bounded export paths and inputs, and strict 256 KiB panel
  snapshots.
- `fmath` CLI: `doctor`, `eval`, `check-equiv`, `verify-lean`, `inspect-goals`,
  `verify-smt`, `ledger`, `matrix`, `stats`, `bounds`, `panel` and
  `mcp serve`.
- `plugin/fcode-plugin.toml` v2 Vertical Pack with Proof Cobalt brand tokens,
  `/math` and `/prove` modes, eight plugin commands, four declarative UI panels
  and an `fmath-mcp` stdio bridge.
- Governance and contract docs: `CONTRIBUTING.md`, `SECURITY.md`,
  `docs/VERTICAL_PACK_V2.md`, `docs/PANEL_JSON_CONTRACT.md`,
  `docs/FORMAL_SOUNDNESS.md`, `docs/FCODE_INTEGRATION.md` and
  `docs/ARCHITECTURE.md`.
- Hygiene parity: `scripts/check-repo-hygiene.sh` with a backwards-compatible
  `scripts/check-hygiene.sh` delegate.
- Three-job SHA-pinned CI (`rust`, `supply-chain`, `workflows`) with schema-lock
  verification and `cargo-deny`, plus a pinned `v*` tag release workflow that
  publishes `fmath`, `fmath-mcp`, `fmath-plugin` and `SHA256SUMS.txt`.
