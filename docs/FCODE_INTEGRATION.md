# fcode integration

`fmath` ships a v2 vertical pack at `plugin/fcode-plugin.toml` plus a stdio MCP
server. The pack was validated against the shared `fcode` v1.0.6 manifest
contract documented in [VERTICAL_PACK_V2.md](VERTICAL_PACK_V2.md), and panel
payloads follow [PANEL_JSON_CONTRACT.md](PANEL_JSON_CONTRACT.md):

- top-level `name`, `version`, `description`, `capabilities`, `provide`;
- `[vertical]` with `id`, `display_name`, `playful_name`, `tagline`,
  `accent_hex`, `accent_ink_dark`, `accent_ink_light`, `default_mode`,
  `system_prompt_file`;
- `[[modes]]` with `id`, `slash_command` (must include a leading `/`), `label`,
  `description`, `permission_profile`, `system_prompt_append`, `default_tools`,
  `required_capabilities`;
- `[[commands]]` with `name`, `description`, bare `executable`, `args`;
- `[[mcp_bridges]]` with `name`, bare `command`, `args`;
- `[[ui_panels]]` with `id`, `title`, `slot`, `kind`, `source_command` or
  `source_mcp_tool`, `refresh_on`, optional `actions`.

Capabilities declared by the pack: `commands.register`, `process`, `ui.panels`,
`vertical.mode`, `mcp.bridge`.

## Brand

Proof Cobalt values declared in `[vertical]`:

| Token | Value |
|---|---|
| `accent_hex` | `#3B82F6` |
| `accent_ink_dark` | `#6BA3FF` |
| `accent_ink_light` | `#1D5FD0` |

Vertical id is `fmath`; display name is `fMath`; default mode is `math`.

## Modes

| Mode | Slash command | Profile | Purpose |
|---|---|---|---|
| `math` | `/math` | `ask` | Modeling, exact evaluation, symbolic equivalence, counterexamples, bounds, algorithm invariants |
| `prove` | `/prove` | `ask` | Lean 4 / Z3 formal loop, goal iteration, zero-sorry QED gate |

Both modes list their expected `fcode` and MCP hints in `default_tools`. The
MCP tools are namespaced by `fcode` as `mcp__fmath__<tool>` because the bridge is
named `fmath`.

## UI panels

| Panel id | Slot | Kind | Source | Refresh |
|---|---|---|---|---|
| `proof_status_badge` | `topbar_badge` | `status_ledger` | command `math-panel-status` | `turn_end` |
| `proof_goals` | `inspector` | `table` | command `math-panel-goals` | `turn_end` |
| `claim_ledger` | `workbench_tab` | `table` | command `math-panel-ledger` | `turn_end` |
| `qed_actions` | `inspector` | `action_bar` | inline panel actions | `manual` |

`fcode` executes a panel `source_command` with the command's declared arguments
and validates the returned JSON against the shared `schema_version: 1` contract.
The source commands run `fmath panel ...`, which prints a single JSON object with
no diagnostics on stdout:

- `math-panel-status` runs `fmath panel status_ledger`.
- `math-panel-goals` runs `fmath panel table --view goals`.
- `math-panel-ledger` runs `fmath panel table --view ledger`.

The `action_bar` panel declares actions directly so `fcode` can render them
without executing a command:

- `verify` activates the `/prove` mode, which runs the Lean 4 / Z3 formal loop.
  In `fcode` Desktop an action whose command matches a mode slash command
  activates that mode; the TUI renders the action label for reference.
- `math-mode` activates `/math` mode.
- `export-qed` runs `math-export --format markdown` (`fmath ledger export ...`),
  which works without extra required arguments.
- `doctor` runs `math-doctor` (`fmath doctor --json`).

`math-verify` and `math-verify-smt` remain available as slash commands that
accept a file argument (for example `fmath verify-lean --json proof.lean`); the
action bar does not guess a filename and uses `/prove` instead so its buttons
never fail with a missing-argument error.

Every panel payload is bounded to 256 KiB and contains exactly the fields of its
kind. The table panels trim the oldest rows when the serialized payload would
cross the cap.

## Commands

| Command | Executable and declared args | Purpose |
|---|---|---|
| `math-panel-status` | `fmath panel status_ledger` | Status badge JSON |
| `math-panel-goals` | `fmath panel table --view goals` | Active goals table JSON |
| `math-panel-ledger` | `fmath panel table --view ledger` | Claim ledger table JSON |
| `math-doctor` | `fmath doctor --json` | Backend diagnostics JSON |
| `math-verify` | `fmath verify-lean --json` | Add a Lean file argument to verify |
| `math-verify-smt` | `fmath verify-smt --json` | Add an SMT-LIB2 file argument |
| `math-export` | `fmath ledger export` | Add `--format` / `--output` args |
| `math-summary` | `fmath ledger summary --json` | Ledger counts |

The `math-verify` / `math-verify-smt` commands need an extra file argument; run
them through `/commands/run` with `args: ["proof.lean"]` or from a shell. The
action bar uses `/prove` instead.

`fcode` runs plugin commands with a bare executable name, a 30 second timeout
and a process group kill. Install `fmath` on `PATH` (for example
`~/.local/bin/fmath`) and `fmath-mcp` on `PATH` before enabling the pack.

## MCP bridge

```toml
[[mcp_bridges]]
name = "fmath"
command = "fmath-mcp"
args = ["--ledger", ".fmath/ledger.sqlite"]
```

`fmath-mcp` exposes 11 tools with SHA-256-locked schemas; the `panel_snapshot`
tool returns the same panel payloads as the CLI panel commands and can be used
as a `source_mcp_tool` instead of a command when a session is available.

### Bridge working directory

`fcode` v1.0.6 and newer forward the canonical session workspace `cwd` to
vertical MCP bridges. Both panel source commands and the `fmath-mcp` stdio
bridge therefore run with the session workspace as their current directory and
open `<workspace>/.fmath/ledger.sqlite`, so panel payloads and MCP tools share
the same ledger even when one daemon serves sessions in several workspaces.

Older `fcode` builds do not pass a working directory to bridge children;
`fmath-mcp` then inherits the daemon process working directory while panel
source commands still use the session workspace. On those builds, start the
daemon from the workspace root when it serves a single workspace, or expect the
MCP bridge ledger to differ from the panel ledger across multiple workspaces.

### Environment caveat in fcode v1.0.6

The fcode plugin command runner clears the environment and restores only `PATH`
and `HOME`; the bridge config also forwards no extra environment. Therefore
`FMATH_LEAN_BIN`, `FMATH_LAKE_BIN`, `FMATH_LEAN_PROJECT`, `FMATH_Z3_BIN`,
`FMATH_PYTHON_BIN` and `FMATH_LEAN_APPROVED_AXIOMS` affect direct CLI and stdio
MCP runs from your shell, but they do not reach processes launched by the fcode
daemon. Inside fcode, put the backend binaries (or small wrapper scripts with
those names) on `PATH`; only Lean's standard axioms are available to the MCP
bridge under the default fcode launch. `fmath doctor` still reports honestly
what the process can see.

By default the MCP server approves only Lean's standard axioms (`propext`,
`Classical.choice`, `Quot.sound`). Tool arguments cannot widen that list; a
server operator who needs additional trusted axioms must launch the bridge
directly (or configure a future fcode bridge env passthrough) with
`FMATH_LEAN_APPROVED_AXIOMS` set in its environment. `sorryAx` and `admit` are
never approved.

## Loading the pack in fcode v1.0.6

1. Build and install the binaries onto `PATH`:

   ```bash
   cargo build --release
   install -Dm755 target/release/fmath ~/.local/bin/fmath
   install -Dm755 target/release/fmath-mcp ~/.local/bin/fmath-mcp
   ```

2. Validate and install the plugin directory. Use the fcode plugin store command
   for your installed fcode version; the manifest is at `plugin/fcode-plugin.toml`
   with its prompt file at `plugin/prompts/vertical.md`.

3. Confirm the pack is visible:

   ```bash
   fcode plugins list
   fcode plugins inspect fmath
   ```

4. Start a session and activate a mode:

   ```text
   /math
   /prove
   ```

5. Query the panel endpoints (daemon routes added by the vertical pack work):

   ```text
   GET /api/v1/verticals
   GET /api/v1/verticals/fmath/panels/proof_status_badge?cwd=/path/to/workspace
   GET /api/v1/verticals/fmath/panels/proof_goals?cwd=/path/to/workspace
   GET /api/v1/verticals/fmath/panels/claim_ledger?cwd=/path/to/workspace
   GET /api/v1/verticals/fmath/panels/qed_actions?cwd=/path/to/workspace
   ```

If `fcode` is not installed, the pack can still be inspected with the test
`cargo test -p fmath-mcp --test plugin_contract` and the CLI panel commands can
be run directly.
