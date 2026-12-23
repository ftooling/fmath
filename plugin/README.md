# fmath fcode plugin pack

This directory is a `fcode-plugin.toml` v2 vertical pack for `fcode` v1.0.6.

## Contents

- `fcode-plugin.toml`: vertical metadata, `/math` and `/prove` modes, UI panels,
  plugin commands and the `fmath-mcp` stdio bridge.
- `prompts/vertical.md`: vertical system prompt loaded by `fcode` through
  `[vertical].system_prompt_file`.

## Requirements

- `fmath` and `fmath-mcp` compiled release binaries on `PATH`.
- `fcode` v1.0.6 or newer with vertical pack support.
- Optional: `lean`/`lake`, `z3`, or `python3` with SymPy for the respective
  backends. The pack works without them and `math-doctor` reports what is
  missing. MCP tool calls use only Lean's standard axioms; extra trusted axioms
  require the operator to start the MCP server with `FMATH_LEAN_APPROVED_AXIOMS`.

## Install locally

```bash
cargo build --release
install -Dm755 target/release/fmath ~/.local/bin/fmath
install -Dm755 target/release/fmath-mcp ~/.local/bin/fmath-mcp
```

Copy or install this directory through `fcode`'s plugin store. Copying the
directory into `~/.config/fcode/plugins/fmath` is equivalent to what
`fcode plugins install` does for a user-scoped plugin. Do not symlink files that
the manifest references.

## Verify the manifest before enabling

```bash
cargo test -p fmath-mcp --test plugin_contract
```

`fcode plugins inspect fmath` should show:

- vertical id `fmath`, display name `fMath`, Proof Cobalt colors `#3B82F6`,
  `#6BA3FF`, `#1D5FD0`;
- modes `math` (`/math`) and `prove` (`/prove`);
- panels `proof_status_badge` (`topbar_badge`, `status_ledger`), `proof_goals`
  (`inspector`, `table`), `claim_ledger` (`workbench_tab`, `table`),
  `qed_actions` (`inspector`, `action_bar`);
- commands `math-panel-status`, `math-panel-goals`, `math-panel-ledger`,
  `math-doctor`, `math-verify`, `math-verify-smt`, `math-export`, `math-summary`;
- MCP bridge `fmath` -> `fmath-mcp --ledger .fmath/ledger.sqlite`.

## Panel data

`fcode` executes the panel `source_command` with its declared arguments. The
outputs are strict `schema_version: 1` payloads:

```bash
fmath panel status_ledger
fmath panel table --view goals
fmath panel table --view ledger
```

All three are bounded to 256 KiB. `panel_snapshot` on `fmath-mcp` exposes the
same data for MCP clients, including `key_value`, `log_stream` and `action_bar`.

## Notes

The plugin commands use `permission_profile = "ask"` for both modes. Plugin
command execution uses `fcode`'s 30 second timeout; panel data fetches use the
shorter 15 second panel timeout and the 256 KiB payload cap. Lean and Z3 calls
inside `fmath-mcp` have their own timeouts and use the workspace ledger at
`.fmath/ledger.sqlite`.

See `docs/FCODE_INTEGRATION.md` for fcode integration notes: `fcode` v1.0.6+
forwards the canonical session workspace `cwd` to vertical MCP bridges (older
builds inherit the daemon working directory), and the fcode daemon passes only
`PATH` and `HOME` to plugin processes, so `FMATH_*` backend overrides need
backend binaries on `PATH` (or a direct stdio launch) inside fcode.
