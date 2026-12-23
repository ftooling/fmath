# Security Policy

## Supported versions

Security fixes land on the `main` branch. Published `v0.1.x` tags receive fixes
through `main` and a follow-up release tag.

## Reporting a vulnerability

Do not open a public issue for a suspected vulnerability in `fmath`. Use the
repository's private GitHub security advisory form and include:

- affected component (`fmath-core`, `fmath-mcp`, `fmath` CLI, or
  `plugin/fcode-plugin.toml`) and version or commit,
- reproduction steps or a proof of concept,
- impact assessment and any known preconditions,
- whether you need coordinated disclosure timing.

Never include real credentials, private ledger databases or third-party data in a
report. Use synthetic values.

## Threat model

`fmath` is an offline-first exact math and formal verification workbench for
`fcode`. The assets it protects are the operator's workstation, the workspace
files, the proof ledger and the integrity of formal verdicts.

### Trust boundaries

| Component | Trust | Controls |
| :--- | :--- | :--- |
| Lean 4 / Lake backend | Local external executable | Typed argv without a shell, scrubbed Unix environment, timeout and output caps, isolated temporary file, compile-time execution constructs rejected before spawn, fail-closed QED gate with `#print axioms` audit and approved axiom whitelist |
| Z3 SMT-LIB2 backend | Local external executable | Typed argv without a shell, timeout and memory caps enforced by argv and parent kill, output caps, S-expression parse with `check-sat` status count validation, solver option overrides rejected, single clean `unsat` required for QED |
| SymPy adapter | Optional local interpreter | Rust AST whitelist, fixed Python script with `python3 -I -B -c`, no `sympify`/`eval`/`exec` on input, digit and timeout bounds, `unknown` on incomplete simplification |
| MCP tool arguments | Untrusted model input | Locked JSON schemas with `additionalProperties: false`, argument validation, workspace path confinement, bounded inline inputs and exports, no tool-side widening of approved Lean axioms, strict 256 KiB panel payload validation |
| Workspace files and ledger | Untrusted input, operator-owned state | Bounded file reads, canonicalized workspace containment, symlink escape rejection, SQLite status invariants requiring stored verified attempts for QED promotion, bounded metadata and transcripts, append-only reports |
| Plugin manifest and panel payloads | Operator pack plus command output | `fcode-plugin.toml` v2 allowlists, bare executable names, verbatim argument vectors, panel JSON schema validation with 256 KiB cap |

### Design commitments

- **Fail closed.** Missing or malformed proof evidence, schema drift, invalid
  manifests, unsafe executables, path escapes and oversized payloads are rejected
  at the boundary instead of being downgraded or ignored.
- **No shell construction.** External tools, plugin commands, MCP bridges and
  panel actions are executable names plus argument vectors.
- **Honest verdicts.** `unverified`, `checked_numeric`, `smt_unsat`,
  `qed_formal` and `refuted` keep their distinct meanings. A missing backend is
  reported as unavailable, never fabricated.
- **Untrusted input stays data.** Expressions, SMT scripts, Lean sources and MCP
  arguments are parsed and bounded before use.
- **No secrets in logs or ledgers.** Avoid storing credentials in claims,
  transcripts or exported reports.

### Non-goals and known limitations

- `fmath` verifies the formal encoding it is given, not the fidelity between
  that encoding and the intended mathematical statement. Statement fidelity
  remains a human reviewer responsibility.
- The Lean gate relies on Lean's own kernel. It does not run `lean4checker` or
  import proofs into a pre-existing project module namespace.
- SymPy is best-effort simplification, not a kernel proof.
- The SQLite ledger is not encrypted at rest. Store it with appropriate
  filesystem permissions.
- `fmath` ships no network probes and no offensive tooling. It runs local
  backend binaries only.

## Scope

Reports about vulnerabilities in `fmath` itself are welcome under this policy.
Reports about third-party systems or backends are out of scope unless the issue
is in how `fmath` invokes or constrains them.
