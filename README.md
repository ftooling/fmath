# fmath

Proof-carrying exact math and formal verification vertical for
[`fcode`](https://github.com/ftooling/fcode). The vertical is built around one
rule: **exact computation, numerical evidence and formal proof are different
statuses and are never conflated**.

`fmath` is a native Rust workspace with three crates:

- `fmath-core`: offline exact arithmetic, symbolic normalization, deterministic
  counterexample search, interval bounds, matrix and statistics helpers, Lean 4
  and Z3 adapters, the optional safe SymPy bridge, and the SQLite proof ledger.
- `fmath-mcp`: stdio MCP server with 11 schema-locked tools and strict
  declarative `fcode` panel payloads.
- `fmath-cli`: the `fmath` command-line interface (`doctor`, `eval`,
  `verify-lean`, `verify-smt`, `ledger`, `matrix`, `stats`, `bounds`, `panel`,
  `mcp serve`).

## Why this exists

The earlier Python `fmath` repository was an Erdos problem research workspace.
It had useful provenance and independent-review discipline, but it required
Python, Poetry, an LLM CLI, provider credentials and an external Lean project
even to evaluate an expression, and it had no machine-enforced QED gate. This
repository keeps the skepticism and adds a real engine:

| Capability | Works without external tools |
|---|---|
| Arbitrary-precision exact integers, rationals and expressions | yes |
| Rational-function equivalence proofs (`(x+1)^2 == x^2+2x+1`) | yes |
| Deterministic counterexample search | yes |
| Exact matrix determinant/trace/multiply and statistics | yes |
| Rigorous rational interval bounds | yes |
| SQLite proof/claim ledger with status invariants | yes |
| Lean 4 fail-closed QED gate | optional, honest detection |
| Z3 SMT-LIB2 checks with timeout, memory cap and model extraction | optional, honest detection |
| SymPy symbolic simplification | optional, AST bridge only |

## Quick start

```bash
cargo build --release
./target/release/fmath doctor --json
./target/release/fmath eval "(x + 1/6) / 2" --var x=1/3 --json
./target/release/fmath check-equiv "(x + 1)^2" "x^2 + 2*x + 1" --json
./target/release/fmath stats 1,2,3,4 --json
./target/release/fmath bounds "x^2 + 1" --domain x=1..2 --lower 2 --upper 5 --json
```

`eval` returns exact rationals in lowest terms (`1/4`, not `0.25`).
`check-equiv` proves rational-function identities by cross-multiplication and
returns deterministic counterexamples when the identity is false. Functions
such as `sin` and `sqrt` are sampled and stay `unknown` unless the optional
SymPy adapter is available and requested. Sampling never becomes a proof.

## Verification statuses

The ledger stores claims with one of five statuses:

| Status | Meaning |
|---|---|
| `unverified` | Recorded, no check attached |
| `checked_numeric` | Exact native evaluation or deterministic sampling only |
| `smt_unsat` | A stored Z3 attempt with a clean single `unsat` decision |
| `qed_formal` | A stored Lean 4 attempt that passed the fail-closed gate |
| `refuted` | A concrete counterexample is attached |

`ledger update` and `ledger_update_claim` refuse to set `qed_formal` without a
stored Lean attempt that passed the gate, refuse `smt_unsat` without a stored
Z3 `unsat` attempt, and refuse `refuted` without a non-null counterexample.

## Lean 4 fail-closed gate

`fmath verify-lean` and the `lean_check_proof` MCP tool accept a source string or
a workspace-contained file. They use `lean` directly, or `lake env lean` when a
Lake project is configured. `fmath` writes an isolated temporary `.lean` file,
enforces a timeout and output cap, and appends `#print axioms name` for every
named `theorem` or `lemma`.

A result is `qed_formal` only when all of the following hold:

1. the compiler exits successfully with no error diagnostics,
2. the source contains no `sorry` or `admit` identifier outside comments/strings,
3. at least one named `theorem` or `lemma` is present (anonymous `example`-only
   files fail closed),
4. every named declaration has a `#print axioms` report,
5. every reported axiom is in the approved whitelist (default: `propext`,
   `Classical.choice`, `Quot.sound`), and
6. neither `sorryAx`, `admit` nor any unapproved axiom appears anywhere.

`native_decide` trust axioms (`Lean.ofReduceBool`, `Lean.trustCompiler`) and
custom axioms are rejected by default. MCP tool arguments can never widen the
whitelist: only the server operator can set extra trusted axioms at startup with
`FMATH_LEAN_APPROVED_AXIOMS` (comma or whitespace separated). The local CLI
`--approve-axiom MyAxiom` flag is the equivalent operator action for local
verification. `sorryAx` and `admit` can never be approved.

Compile-time code execution constructs (`#eval`, `#exit`, `#run`, `run_cmd`,
`run_elab`, `run_meta`, `run_tac`, `unsafe`, `implemented_by`, `extern`,
`initialize`, `builtin_initialize`, `macro`, `macro_rules`, `syntax`, `elab`,
`elab_rules`, `declare_syntax_cat`, `add_decl`) are rejected before Lean is
spawned. Ordinary `set_option`, imports and proof tactics remain allowed.
Child processes run without a shell and with a scrubbed Unix environment.

Environment overrides for direct CLI / MCP runs: `FMATH_LEAN_BIN`,
`FMATH_LAKE_BIN`, `FMATH_LEAN_PROJECT`, and `FMATH_LEAN_APPROVED_AXIOMS` for
trusted operator axiom extensions. Inside fcode v1.0.6 the daemon passes only
`PATH` and `HOME` to plugin processes, so put backend wrappers on `PATH` there;
see [docs/FCODE_INTEGRATION.md](docs/FCODE_INTEGRATION.md).

## Z3 / SMT-LIB2

`fmath verify-smt` and `smt_check` accept a script string or a workspace-contained
file and run:

```text
z3 -smt2 -T:<seconds> -memory:<MB> <temp-file>
```

The runner also kills the process at the exact millisecond timeout and caps
stdout/stderr. Scripts that override `:timeout`, `:memory_max_size` or
`:memory_high_watermark` are rejected. The script must parse as top-level
S-expressions, contain at least one `(check-sat)`, and produce a number of
status atoms equal to the number of `check-sat` commands, which rejects
`(echo "unsat")` spoofing. `sat`, `unsat` and `unknown` are parsed in order.
When a script
ends in one `(check-sat)` and has no `(get-model)`, a second bounded run appends
`(get-model)` and extracts `define-fun` bindings/functions into a structured
model. Only one clean `unsat` counts as QED. A `sat` model is a counterexample or
witness, not a proof of the theorem. Override the binary with `FMATH_Z3_BIN` for
direct CLI/MCP runs; inside fcode v1.0.6 see the environment caveat in
[docs/FCODE_INTEGRATION.md](docs/FCODE_INTEGRATION.md).

To prove a goal, assert its negation and expect `unsat`. To find a
counterexample, assert the candidate conditions and inspect a `sat` model.

## Optional SymPy adapter

SymPy is never required. When `python3` with SymPy is installed, `fmath
check-equiv --use-sympy` (or `check_equivalence` with `use_sympy: true`) sends a
whitelisted JSON AST built by the Rust parser to a fixed Python script run with
`python3 -I -B -c` and a timeout. The script constructs `Integer`, `Rational`,
`Symbol`, arithmetic and whitelisted functions directly. It never calls
`sympify`, `eval` or `exec` on input. A SymPy simplification to zero is reported
as `equivalent` with a SymPy method label; a non-zero simplification stays
`unknown` because incomplete CAS simplification is not a refutation. Override
Python with `FMATH_PYTHON_BIN` for direct CLI/MCP runs; inside fcode v1.0.6 see
the environment caveat in [docs/FCODE_INTEGRATION.md](docs/FCODE_INTEGRATION.md).

## MCP server

`fmath mcp serve` and the `fmath-mcp` binary serve newline-delimited JSON-RPC over
stdio using `rmcp`. The 11 locked tools are:

`math_doctor`, `eval_exact`, `check_equivalence`, `lean_check_proof`,
`lean_inspect_goals`, `smt_check`, `ledger_add_claim`, `ledger_update_claim`,
`ledger_summary`, `export_proof_report`, `panel_snapshot`.

Every tool schema is hashed with SHA-256 over canonical JSON and checked against
`crates/fmath-mcp/schema-lock.json` at server startup. Additions or schema
changes fail validation until the lock is intentionally regenerated:

```bash
cargo run -p fmath-mcp --example schema-lock > crates/fmath-mcp/schema-lock.json
```

MCP file paths are canonicalized and must stay inside the workspace root. Export
output paths must be relative with no parent traversal or symlink escape. Inline
inputs and outputs are bounded.

`panel_snapshot` emits exactly one of the five shared panel schemas
(`status_ledger`, `key_value`, `table`, `log_stream`, `action_bar`) with
`schema_version: 1` and is rejected above 256 KiB.

## fcode vertical pack

`plugin/fcode-plugin.toml` implements the fcode v2 vertical manifest:

- Proof Cobalt brand: `accent_hex = "#3B82F6"`, `accent_ink_dark = "#6BA3FF"`,
  `accent_ink_light = "#1D5FD0"`.
- Modes `/math` and `/prove` with explicit verification discipline prompts.
- UI panels: Proof Status Badge (`topbar_badge`, `status_ledger`), Active Proof
  Goals (`inspector`, `table`), Claim Ledger (`workbench_tab`, `table`), and
  Verify / Export QED actions (`action_bar`).
- Commands backed by the `fmath` binary and an `fmath-mcp` stdio bridge.

See [docs/VERTICAL_PACK_V2.md](docs/VERTICAL_PACK_V2.md),
[docs/PANEL_JSON_CONTRACT.md](docs/PANEL_JSON_CONTRACT.md),
[docs/FCODE_INTEGRATION.md](docs/FCODE_INTEGRATION.md) and
[plugin/README.md](plugin/README.md) for the manifest contract, panel wire
contract, and install and load steps.

## Releases

Tagged releases (`v*`, starting with `v0.1.0`) are built by
`.github/workflows/release.yml` and published on
[GitHub Releases](https://github.com/ftooling/fmath/releases):

- `fmath`: Linux x64 standalone CLI binary.
- `fmath-mcp`: Linux x64 standalone stdio MCP server binary.
- `fmath-plugin`: gzip-compressed tar archive of `plugin/` with a top-level
  `fmath/` directory, ready to extract under `~/.config/fcode/plugins/`.
- `SHA256SUMS.txt`: SHA-256 checksums for the three assets.

```bash
sha256sum -c SHA256SUMS.txt
```

## CLI reference

```text
fmath doctor [--json]
fmath eval <expr> [--var NAME=VALUE]... [--json]
fmath check-equiv <lhs> <rhs> [--use-sympy] [--json]
fmath verify-lean <file> [--timeout-ms N] [--claim-id ID] [--approve-axiom NAME]... [--json]
fmath inspect-goals <file> [--timeout-ms N] [--json]
fmath verify-smt <file> [--timeout-ms N] [--memory-mb N] [--claim-id ID] [--json]
fmath ledger add <statement> [--title T] [--assumption A]... [--json]
fmath ledger list [--json]
fmath ledger summary [--json]
fmath ledger update <id> <status> [--method M] [--proof P] [--counterexample JSON] [--goal-state S] [--attempt-id ID] [--json]
fmath ledger export [--format json|jsonl|markdown] [--output FILE]
fmath matrix det|mul|trace <json> [--json]
fmath stats <v1,v2,...> [--lower B] [--upper B] [--json]
fmath bounds <expr> [--domain VAR=LO..HI]... [--lower B] [--upper B] [--json]
fmath panel <status_ledger|key_value|table|log_stream|action_bar> [--view ledger|goals] [--claim-id ID]
fmath mcp serve
```

Global options `--root <PATH>` and `--ledger <PATH>` select the workspace and
ledger database. The default ledger is `<root>/.fmath/ledger.sqlite`.

## Testing

```bash
CARGO_BUILD_JOBS=2 cargo fmt --all -- --check
CARGO_BUILD_JOBS=2 cargo clippy --workspace --all-targets -- -D warnings
CARGO_BUILD_JOBS=2 cargo test --workspace
CARGO_BUILD_JOBS=2 cargo run -q -p fmath-mcp --example schema-lock | diff -u crates/fmath-mcp/schema-lock.json -
CARGO_BUILD_JOBS=2 cargo deny check
zizmor .github/workflows
actionlint .github/workflows/*.yml
bash scripts/check-repo-hygiene.sh
```

The same gates are available through `just check`, `just deny`,
`just workflows` and `just ci`. `scripts/check-hygiene.sh` remains as a
backwards-compatible delegate to `scripts/check-repo-hygiene.sh`.

Tests include exact arithmetic, polynomial equivalence, counterexample discovery,
interval bounds, matrix/statistics, ledger invariants and persistence, Lean
`sorryAx`/unapproved-axiom/example-only rejection, Lean goal parsing, Z3 model
extraction, SymPy AST bridge safety, schema-lock tampering, a real stdio
JSON-RPC MCP end-to-end test, CLI end-to-end tests, and deterministic mock
runner tests for Lean and Z3. On this build host Lean, Z3 and SymPy are not
installed; `fmath doctor` reports that honestly.

## Contributing, security and license

See [CONTRIBUTING.md](CONTRIBUTING.md), [SECURITY.md](SECURITY.md) and
[CHANGELOG.md](CHANGELOG.md) for contribution rules, the threat model and
release notes.

AGPL-3.0-or-later. Copyright (C) 2026 Furkan Köykıran. No AI or bot commit
trailers. Source and comments are English-only. Em-dashes are rejected by the
hygiene check. `chrono` is banned in `deny.toml`; timestamps use `jiff`.
