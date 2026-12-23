# Shared Panel JSON Wire Contract (v1, `fcode` / `fmath` / vertical packs)

`panel_snapshot` and the `fmath panel` subcommand emit exactly one of five JSON
objects. Every object carries `schema_version: 1` and a `kind` discriminator.
The encoded object must never exceed 262,144 bytes (256 KiB).

## `status_ledger`

```json
{
  "schema_version": 1,
  "kind": "status_ledger",
  "badge": { "label": "NEEDS VERIFICATION", "tone": "warn" },
  "items": [
    { "label": "Claims", "value": "2", "tone": "accent" },
    { "label": "QED formal", "value": "1", "tone": "ok" },
    { "label": "Lean backend", "value": "unavailable", "tone": "warn" }
  ]
}
```

- `badge.label` is non-empty.
- `tone` is one of `neutral`, `accent`, `ok`, `warn`, `danger`.
- `items[].label` and `items[].value` are non-empty strings.
- Built by `build_status_ledger` from the ledger summary and honest backend
  availability.

## `key_value`

```json
{
  "schema_version": 1,
  "kind": "key_value",
  "entries": [
    { "key": "fmath version", "value": "0.1.0" },
    { "key": "native exact engine", "value": "available" },
    { "key": "Z3 SMT backend", "value": "unavailable: z3 not found" }
  ]
}
```

- `entries[].key` is non-empty.
- Built by `build_key_value` for `fmath doctor` details and ledger state.

## `table`

```json
{
  "schema_version": 1,
  "kind": "table",
  "columns": ["ID", "Status", "Method", "Title", "Statement", "Updated"],
  "rows": [
    [
      "1",
      "qed_formal",
      "lean_qed",
      "add_zero",
      "n + 0 = n",
      "2026-12-23T01:05:00Z"
    ]
  ],
  "empty_text": "No claims recorded yet."
}
```

- `columns` is non-empty and at most 16 columns.
- Every row has exactly `columns.len()` cells.
- `empty_text` is shown when `rows` is empty.
- Two views exist: `ledger` (all claims) and `goals` (claims with a recorded
  goal state). Columns are `ID, Status, Method, Title, Statement, Updated` for
  `ledger` and `ID, Status, Title, Goal state, Statement, Updated` for `goals`.

## `log_stream`

```json
{
  "schema_version": 1,
  "kind": "log_stream",
  "lines": [
    {
      "ts": "2026-12-23T01:05:00Z",
      "level": "info",
      "text": "Claim #1: lean qed (attempt #1, 420 ms)"
    }
  ]
}
```

- `ts` is an RFC 3339 timestamp.
- `level` is one of `info`, `warn`, `error`.
- `lines[].text` is non-empty.
- Built by `build_log_stream` from recent proof attempts, newest first.

## `action_bar`

```json
{
  "schema_version": 1,
  "kind": "action_bar",
  "actions": [
    {
      "id": "verify",
      "label": "Verify with Lean or Z3 (/prove)",
      "command": "/prove",
      "args": []
    },
    {
      "id": "math-mode",
      "label": "Open /math mode",
      "command": "/math",
      "args": []
    },
    {
      "id": "export-qed",
      "label": "Export QED report",
      "command": "math-export",
      "args": ["--format", "markdown"]
    },
    {
      "id": "doctor",
      "label": "Check backends",
      "command": "math-doctor",
      "args": []
    }
  ]
}
```

- `actions[].id` and `actions[].label` are non-empty.
- `command` is a declared plugin command name, a mode slash command such as
  `/prove`, or a bare executable name. After an optional leading `/` it contains
  only `[A-Za-z0-9_.-]`, with no path separators or `..`.
- `args` are passed verbatim without shell interpretation and are at most 32
  entries.
- Built by `build_action_bar` for the `qed_actions` panel.

## Enforcement

The Rust types in `crates/fmath-core/src/panel.rs` implement these rules.
`build_panel` builds a payload and `validate_panel_value` checks the strict
top-level keys, `schema_version == 1`, matching `kind`, tones, log levels,
table shape and the 256 KiB cap. The CLI `fmath panel` command and the MCP
`panel_snapshot` handler both run validation before returning a payload. Table
and log-stream builders trim the oldest entries when a serialized payload would
exceed the cap, and individual cells are truncated to 512 characters.

Payloads are also compatible with fcode's `validate_panel_payload`: at most
262,144 bytes, at most 500 entries per list, at most 16 table columns, each
string cell at most 8192 characters, and at most 32 action arguments.

Panel commands exposed by the plugin pack:

| Panel id | Command | `fmath` invocation |
| :--- | :--- | :--- |
| `proof_status_badge` | `math-panel-status` | `fmath panel status_ledger` |
| `proof_goals` | `math-panel-goals` | `fmath panel table --view goals` |
| `claim_ledger` | `math-panel-ledger` | `fmath panel table --view ledger` |
| `qed_actions` | inline actions | built by the host from declared actions |

Direct MCP clients can request the same payloads through `panel_snapshot` with
`{"panel": "<status_ledger|key_value|table|log_stream|action_bar>"}` plus the
optional `view` and `claim_id` arguments for table views.
