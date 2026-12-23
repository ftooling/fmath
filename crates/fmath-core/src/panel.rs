// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

//! Shared declarative panel wire contract (v2, schema_version 1).
//!
//! Every builder emits exactly the fields required by the host validator. No
//! arbitrary HTML or JavaScript is ever produced, and every payload is bounded
//! to 256 KiB.

use std::fmt;
use std::str::FromStr;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::doctor::DoctorReport;
use crate::error::FmathError;
use crate::ledger::{Claim, Ledger, ProofAttempt};

/// Schema version for all panel payloads.
pub const PANEL_SCHEMA_VERSION: u32 = 1;
/// Hard maximum serialized payload size (shared with fcode).
pub const MAX_PANEL_JSON_BYTES: usize = 256 * 1024;
const MAX_ROWS: usize = 500;
const MAX_LINES: usize = 500;
const CELL_LIMIT: usize = 512;
const LINE_LIMIT: usize = 512;

/// Declared panel kinds.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PanelKind {
    /// Badge plus status counters.
    StatusLedger,
    /// Key-value diagnostics.
    KeyValue,
    /// Tabular claims or goals.
    Table,
    /// Recent proof-attempt log lines.
    LogStream,
    /// Action buttons.
    ActionBar,
}

impl PanelKind {
    /// Wire kind name.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::StatusLedger => "status_ledger",
            Self::KeyValue => "key_value",
            Self::Table => "table",
            Self::LogStream => "log_stream",
            Self::ActionBar => "action_bar",
        }
    }
}

impl FromStr for PanelKind {
    type Err = FmathError;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        match value.trim() {
            "status_ledger" => Ok(Self::StatusLedger),
            "key_value" => Ok(Self::KeyValue),
            "table" => Ok(Self::Table),
            "log_stream" => Ok(Self::LogStream),
            "action_bar" => Ok(Self::ActionBar),
            other => Err(FmathError::Validation(format!(
                "unknown panel kind `{other}`"
            ))),
        }
    }
}

impl fmt::Display for PanelKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Table view selector for the shared `table` kind.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TableView {
    /// Claim ledger.
    Ledger,
    /// Claims that carry a recorded goal state.
    Goals,
}

impl FromStr for TableView {
    type Err = FmathError;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        match value.trim() {
            "ledger" => Ok(Self::Ledger),
            "goals" => Ok(Self::Goals),
            other => Err(FmathError::Validation(format!(
                "unknown table view `{other}`"
            ))),
        }
    }
}

/// Badge on a `status_ledger` payload.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StatusBadge {
    /// Badge label.
    pub label: String,
    /// One of `neutral`, `accent`, `ok`, `warn`, `danger`.
    pub tone: String,
}

/// Item row on a `status_ledger` payload.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StatusLedgerItem {
    /// Item label.
    pub label: String,
    /// Item value.
    pub value: String,
    /// One of `neutral`, `accent`, `ok`, `warn`, `danger`.
    pub tone: String,
}

/// Strict `status_ledger` payload.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StatusLedgerPanel {
    /// Always 1.
    pub schema_version: u32,
    /// Always `status_ledger`.
    pub kind: String,
    /// Topbar badge.
    pub badge: StatusBadge,
    /// Status items.
    pub items: Vec<StatusLedgerItem>,
}

/// Entry on a `key_value` payload.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct KeyValueEntry {
    /// Entry key.
    pub key: String,
    /// Entry value.
    pub value: String,
}

/// Strict `key_value` payload.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct KeyValuePanel {
    /// Always 1.
    pub schema_version: u32,
    /// Always `key_value`.
    pub kind: String,
    /// Entries.
    pub entries: Vec<KeyValueEntry>,
}

/// Strict `table` payload.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TablePanel {
    /// Always 1.
    pub schema_version: u32,
    /// Always `table`.
    pub kind: String,
    /// Column headers.
    pub columns: Vec<String>,
    /// Row cells; each row has `columns.len()` cells.
    pub rows: Vec<Vec<String>>,
    /// Text shown when `rows` is empty.
    pub empty_text: String,
}

/// One line on a `log_stream` payload.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LogLine {
    /// Timestamp string.
    pub ts: String,
    /// One of `info`, `warn`, `error`.
    pub level: String,
    /// Line text.
    pub text: String,
}

/// Strict `log_stream` payload.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LogStreamPanel {
    /// Always 1.
    pub schema_version: u32,
    /// Always `log_stream`.
    pub kind: String,
    /// Log lines.
    pub lines: Vec<LogLine>,
}

/// One action on an `action_bar` payload.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PanelAction {
    /// Stable action id.
    pub id: String,
    /// Button label.
    pub label: String,
    /// Plugin command name.
    pub command: String,
    /// Verbatim command arguments.
    pub args: Vec<String>,
}

/// Strict `action_bar` payload.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ActionBarPanel {
    /// Always 1.
    pub schema_version: u32,
    /// Always `action_bar`.
    pub kind: String,
    /// Actions.
    pub actions: Vec<PanelAction>,
}

fn truncate_chars(text: &str, max: usize) -> String {
    let cleaned = text.replace(['\n', '\r'], " ");
    if cleaned.chars().count() <= max {
        cleaned
    } else {
        let mut out: String = cleaned.chars().take(max.saturating_sub(3)).collect();
        out.push_str("...");
        out
    }
}

fn tone_for_count(count: u64, positive_tone: &str) -> String {
    if count > 0 {
        positive_tone.to_string()
    } else {
        "neutral".to_string()
    }
}

fn bounded_value(value: &Value) -> Result<Value, FmathError> {
    let bytes = serde_json::to_vec(value)?.len();
    if bytes > MAX_PANEL_JSON_BYTES {
        return Err(FmathError::LimitExceeded(format!(
            "panel payload is {bytes} bytes, above the {MAX_PANEL_JSON_BYTES} byte limit"
        )));
    }
    Ok(value.clone())
}

/// Build the `status_ledger` panel used by the Proof Status Badge.
///
/// # Errors
///
/// Returns ledger or serialization errors.
pub fn build_status_ledger(ledger: &Ledger, doctor: &DoctorReport) -> Result<Value, FmathError> {
    let summary = ledger.summary()?;
    let (badge_label, badge_tone) = if summary.total_claims == 0 {
        ("NO CLAIMS", "neutral")
    } else if summary.qed_formal == summary.total_claims {
        ("ALL CLAIMS QED", "ok")
    } else if summary.qed_formal > 0 {
        ("FORMAL QED PRESENT", "ok")
    } else if summary.smt_unsat > 0 {
        ("SMT PROVEN", "accent")
    } else if summary.refuted > 0 && summary.unverified == 0 {
        ("REFUTED", "danger")
    } else if summary.unverified > 0 {
        ("NEEDS VERIFICATION", "warn")
    } else {
        ("CHECKED NUMERIC", "accent")
    };
    let lean_available = doctor.backends.lean.available;
    let z3_available = doctor.backends.z3.available;
    let sympy_available = doctor.backends.sympy.available;
    let panel = StatusLedgerPanel {
        schema_version: PANEL_SCHEMA_VERSION,
        kind: "status_ledger".to_string(),
        badge: StatusBadge {
            label: badge_label.to_string(),
            tone: badge_tone.to_string(),
        },
        items: vec![
            StatusLedgerItem {
                label: "Claims".to_string(),
                value: summary.total_claims.to_string(),
                tone: "accent".to_string(),
            },
            StatusLedgerItem {
                label: "QED formal".to_string(),
                value: summary.qed_formal.to_string(),
                tone: tone_for_count(summary.qed_formal, "ok"),
            },
            StatusLedgerItem {
                label: "SMT unsat".to_string(),
                value: summary.smt_unsat.to_string(),
                tone: tone_for_count(summary.smt_unsat, "accent"),
            },
            StatusLedgerItem {
                label: "Checked numeric".to_string(),
                value: summary.checked_numeric.to_string(),
                tone: tone_for_count(summary.checked_numeric, "neutral"),
            },
            StatusLedgerItem {
                label: "Refuted".to_string(),
                value: summary.refuted.to_string(),
                tone: tone_for_count(summary.refuted, "danger"),
            },
            StatusLedgerItem {
                label: "Unverified".to_string(),
                value: summary.unverified.to_string(),
                tone: tone_for_count(summary.unverified, "warn"),
            },
            StatusLedgerItem {
                label: "Lean backend".to_string(),
                value: if lean_available {
                    "available"
                } else {
                    "unavailable"
                }
                .to_string(),
                tone: if lean_available { "ok" } else { "warn" }.to_string(),
            },
            StatusLedgerItem {
                label: "Z3 backend".to_string(),
                value: if z3_available {
                    "available"
                } else {
                    "unavailable"
                }
                .to_string(),
                tone: if z3_available { "ok" } else { "warn" }.to_string(),
            },
            StatusLedgerItem {
                label: "SymPy adapter".to_string(),
                value: if sympy_available {
                    "available"
                } else {
                    "unavailable"
                }
                .to_string(),
                tone: if sympy_available { "ok" } else { "neutral" }.to_string(),
            },
            StatusLedgerItem {
                label: "Proof attempts".to_string(),
                value: summary.total_attempts.to_string(),
                tone: "neutral".to_string(),
            },
        ],
    };
    bounded_value(&serde_json::to_value(panel)?)
}

/// Build the `key_value` diagnostics panel.
///
/// # Errors
///
/// Returns ledger or serialization errors.
pub fn build_key_value(ledger: &Ledger, doctor: &DoctorReport) -> Result<Value, FmathError> {
    let summary = ledger.summary()?;
    let describe = |available: bool, version: &Option<String>, reason: &Option<String>| {
        if available {
            format!(
                "available{}",
                version
                    .as_ref()
                    .map(|value| format!(" ({})", truncate_chars(value, 120)))
                    .unwrap_or_default()
            )
        } else {
            format!(
                "unavailable: {}",
                truncate_chars(reason.as_deref().unwrap_or("not detected"), 180)
            )
        }
    };
    let entries = vec![
        KeyValueEntry {
            key: "fmath version".to_string(),
            value: doctor.fmath_version.clone(),
        },
        KeyValueEntry {
            key: "native exact engine".to_string(),
            value: "available".to_string(),
        },
        KeyValueEntry {
            key: "Lean 4 backend".to_string(),
            value: describe(
                doctor.backends.lean.available,
                &doctor.backends.lean.version,
                &doctor.backends.lean.reason,
            ),
        },
        KeyValueEntry {
            key: "Z3 SMT backend".to_string(),
            value: describe(
                doctor.backends.z3.available,
                &doctor.backends.z3.version,
                &doctor.backends.z3.reason,
            ),
        },
        KeyValueEntry {
            key: "SymPy adapter".to_string(),
            value: describe(
                doctor.backends.sympy.available,
                &doctor.backends.sympy.version,
                &doctor.backends.sympy.reason,
            ),
        },
        KeyValueEntry {
            key: "claims".to_string(),
            value: format!(
                "{} total / {} formal QED / {} SMT unsat / {} unverified",
                summary.total_claims, summary.qed_formal, summary.smt_unsat, summary.unverified
            ),
        },
        KeyValueEntry {
            key: "proof attempts".to_string(),
            value: summary.total_attempts.to_string(),
        },
        KeyValueEntry {
            key: "ledger".to_string(),
            value: format!(
                "{} ({})",
                truncate_chars(&doctor.ledger.path, 200),
                if doctor.ledger.available {
                    "ready"
                } else {
                    "unavailable"
                }
            ),
        },
    ];
    bounded_value(&serde_json::to_value(KeyValuePanel {
        schema_version: PANEL_SCHEMA_VERSION,
        kind: "key_value".to_string(),
        entries,
    })?)
}

fn claim_row(claim: &Claim, view: TableView) -> Vec<String> {
    let title = truncate_chars(claim.title.as_deref().unwrap_or("-"), CELL_LIMIT);
    let statement = truncate_chars(&claim.statement, CELL_LIMIT);
    let method = truncate_chars(claim.method.as_deref().unwrap_or("-"), CELL_LIMIT);
    let updated = truncate_chars(&claim.updated_at, CELL_LIMIT);
    match view {
        TableView::Ledger => vec![
            claim.id.to_string(),
            claim.status.to_string(),
            method,
            title,
            statement,
            updated,
        ],
        TableView::Goals => vec![
            claim.id.to_string(),
            claim.status.to_string(),
            title,
            truncate_chars(claim.goal_state.as_deref().unwrap_or("-"), CELL_LIMIT),
            statement,
            updated,
        ],
    }
}

/// Build the shared `table` panel for the claim ledger or recorded goals.
///
/// # Errors
///
/// Returns ledger, validation or serialization errors.
pub fn build_table(
    ledger: &Ledger,
    view: TableView,
    claim_id: Option<i64>,
) -> Result<Value, FmathError> {
    let mut claims = match claim_id {
        Some(id) => ledger.get_claim(id)?.into_iter().collect::<Vec<_>>(),
        None => ledger.list_claims()?,
    };
    claims.sort_by(|left, right| {
        right
            .updated_at
            .cmp(&left.updated_at)
            .then_with(|| right.id.cmp(&left.id))
    });
    if view == TableView::Goals {
        claims.retain(|claim| {
            claim
                .goal_state
                .as_deref()
                .is_some_and(|goal| !goal.trim().is_empty())
        });
    }
    let columns: Vec<String> = match view {
        TableView::Ledger => ["ID", "Status", "Method", "Title", "Statement", "Updated"],
        TableView::Goals => [
            "ID",
            "Status",
            "Title",
            "Goal state",
            "Statement",
            "Updated",
        ],
    }
    .into_iter()
    .map(ToString::to_string)
    .collect();
    let mut rows: Vec<Vec<String>> = claims
        .iter()
        .take(MAX_ROWS)
        .map(|claim| claim_row(claim, view))
        .collect();
    let empty_text = match (view, claim_id.is_some()) {
        (TableView::Goals, true) => "This claim has no recorded goal state.".to_string(),
        (TableView::Goals, false) => "No proof goals recorded yet.".to_string(),
        (TableView::Ledger, true) => "No matching claim.".to_string(),
        (TableView::Ledger, false) => "No claims recorded yet.".to_string(),
    };
    loop {
        let panel = TablePanel {
            schema_version: PANEL_SCHEMA_VERSION,
            kind: "table".to_string(),
            columns: columns.clone(),
            rows: rows.clone(),
            empty_text: empty_text.clone(),
        };
        let value = serde_json::to_value(&panel)?;
        let bytes = serde_json::to_vec(&value)?.len();
        if bytes <= MAX_PANEL_JSON_BYTES {
            return Ok(value);
        }
        if rows.is_empty() {
            return Err(FmathError::LimitExceeded(format!(
                "table panel cannot fit in {MAX_PANEL_JSON_BYTES} bytes"
            )));
        }
        // Drop the oldest rows (rows are sorted newest first) until it fits.
        let remove = (rows.len() / 4).max(1);
        let keep = rows.len().saturating_sub(remove);
        rows.truncate(keep);
    }
}

fn attempt_level(attempt: &ProofAttempt) -> &'static str {
    if attempt.qed {
        "info"
    } else if matches!(attempt.status.as_str(), "failed" | "error" | "timeout") {
        "error"
    } else {
        "warn"
    }
}

/// Build the recent proof-attempt `log_stream` panel.
///
/// # Errors
///
/// Returns ledger or serialization errors.
pub fn build_log_stream(ledger: &Ledger) -> Result<Value, FmathError> {
    let attempts = ledger.list_attempts(None, Some(MAX_LINES))?;
    let mut lines: Vec<LogLine> = attempts
        .iter()
        .map(|attempt| LogLine {
            ts: attempt.created_at.clone(),
            level: attempt_level(attempt).to_string(),
            text: truncate_chars(
                &format!(
                    "Claim #{}: {} {} (attempt #{}, {} ms)",
                    attempt.claim_id,
                    attempt.backend,
                    attempt.status,
                    attempt.id,
                    attempt.duration_ms
                ),
                LINE_LIMIT,
            ),
        })
        .collect();
    loop {
        let panel = LogStreamPanel {
            schema_version: PANEL_SCHEMA_VERSION,
            kind: "log_stream".to_string(),
            lines: lines.clone(),
        };
        let value = serde_json::to_value(&panel)?;
        let bytes = serde_json::to_vec(&value)?.len();
        if bytes <= MAX_PANEL_JSON_BYTES {
            return Ok(value);
        }
        if lines.is_empty() {
            return Err(FmathError::LimitExceeded(format!(
                "log stream panel cannot fit in {MAX_PANEL_JSON_BYTES} bytes"
            )));
        }
        let remove = (lines.len() / 4).max(1);
        let keep = lines.len().saturating_sub(remove);
        lines.truncate(keep);
    }
}

/// Build the static Verify / Export QED `action_bar` panel.
///
/// # Errors
///
/// Returns serialization errors (unreachable for static content).
pub fn build_action_bar() -> Result<Value, FmathError> {
    let panel = ActionBarPanel {
        schema_version: PANEL_SCHEMA_VERSION,
        kind: "action_bar".to_string(),
        actions: vec![
            PanelAction {
                id: "verify".to_string(),
                label: "Verify with Lean or Z3 (/prove)".to_string(),
                command: "/prove".to_string(),
                args: Vec::new(),
            },
            PanelAction {
                id: "math-mode".to_string(),
                label: "Open /math mode".to_string(),
                command: "/math".to_string(),
                args: Vec::new(),
            },
            PanelAction {
                id: "export-qed".to_string(),
                label: "Export QED report".to_string(),
                command: "math-export".to_string(),
                args: vec!["--format".to_string(), "markdown".to_string()],
            },
            PanelAction {
                id: "doctor".to_string(),
                label: "Check backends".to_string(),
                command: "math-doctor".to_string(),
                args: Vec::new(),
            },
        ],
    };
    bounded_value(&serde_json::to_value(panel)?)
}

/// Dispatch builder for `panel_snapshot`.
///
/// # Errors
///
/// Returns ledger, validation or serialization errors.
pub fn build_panel(
    kind: PanelKind,
    view: TableView,
    claim_id: Option<i64>,
    ledger: &Ledger,
    doctor: &DoctorReport,
) -> Result<Value, FmathError> {
    match kind {
        PanelKind::StatusLedger => build_status_ledger(ledger, doctor),
        PanelKind::KeyValue => build_key_value(ledger, doctor),
        PanelKind::Table => build_table(ledger, view, claim_id),
        PanelKind::LogStream => build_log_stream(ledger),
        PanelKind::ActionBar => build_action_bar(),
    }
}

/// Check that a panel value matches the shared schema for `kind`.
///
/// # Errors
///
/// Returns [`FmathError::Validation`] when a required field is missing, an
/// unknown tone/level appears, or an extra top-level field is present.
pub fn validate_panel_value(kind: PanelKind, value: &Value) -> Result<(), FmathError> {
    let bytes = serde_json::to_vec(value)?.len();
    if bytes > MAX_PANEL_JSON_BYTES {
        return Err(FmathError::LimitExceeded(format!(
            "panel payload exceeds {MAX_PANEL_JSON_BYTES} bytes"
        )));
    }
    let root = value
        .as_object()
        .ok_or_else(|| FmathError::Validation("panel payload must be an object".to_string()))?;
    if root.get("schema_version").and_then(Value::as_u64) != Some(u64::from(PANEL_SCHEMA_VERSION)) {
        return Err(FmathError::Validation(
            "panel schema_version must be 1".to_string(),
        ));
    }
    if root.get("kind").and_then(Value::as_str) != Some(kind.as_str()) {
        return Err(FmathError::Validation(
            "panel kind does not match the requested kind".to_string(),
        ));
    }
    let expected: &[&str] = match kind {
        PanelKind::StatusLedger => &["schema_version", "kind", "badge", "items"],
        PanelKind::KeyValue => &["schema_version", "kind", "entries"],
        PanelKind::Table => &["schema_version", "kind", "columns", "rows", "empty_text"],
        PanelKind::LogStream => &["schema_version", "kind", "lines"],
        PanelKind::ActionBar => &["schema_version", "kind", "actions"],
    };
    if root.len() != expected.len() || expected.iter().any(|key| !root.contains_key(*key)) {
        return Err(FmathError::Validation(format!(
            "panel payload keys do not match strict `{}` schema",
            kind.as_str()
        )));
    }
    let tones = ["neutral", "accent", "ok", "warn", "danger"];
    let levels = ["info", "warn", "error"];
    match kind {
        PanelKind::StatusLedger => {
            let panel: StatusLedgerPanel = serde_json::from_value(value.clone())?;
            if !tones.contains(&panel.badge.tone.as_str())
                || panel
                    .items
                    .iter()
                    .any(|item| !tones.contains(&item.tone.as_str()))
            {
                return Err(FmathError::Validation(
                    "invalid tone in status_ledger".to_string(),
                ));
            }
        }
        PanelKind::KeyValue => {
            let _: KeyValuePanel = serde_json::from_value(value.clone())?;
        }
        PanelKind::Table => {
            let panel: TablePanel = serde_json::from_value(value.clone())?;
            if panel.columns.is_empty()
                || panel.columns.len() > 16
                || panel
                    .rows
                    .iter()
                    .any(|row| row.len() != panel.columns.len())
            {
                return Err(FmathError::Validation("invalid table shape".to_string()));
            }
        }
        PanelKind::LogStream => {
            let panel: LogStreamPanel = serde_json::from_value(value.clone())?;
            if panel
                .lines
                .iter()
                .any(|line| !levels.contains(&line.level.as_str()))
            {
                return Err(FmathError::Validation("invalid log level".to_string()));
            }
        }
        PanelKind::ActionBar => {
            let _: ActionBarPanel = serde_json::from_value(value.clone())?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ledger::{ClaimStatus, NewClaim, UpdateClaim};

    fn fixture() -> (Ledger, DoctorReport, tempfile::TempDir) {
        let dir = tempfile::tempdir().expect("tempdir");
        let ledger = Ledger::open_in_memory().expect("ledger");
        let doctor =
            DoctorReport::detect(std::path::Path::new("."), std::path::Path::new(":memory:"));
        (ledger, doctor, dir)
    }

    #[test]
    fn every_panel_matches_strict_contract() {
        let (mut ledger, doctor, _dir) = fixture();
        let claim = ledger
            .add_claim(NewClaim {
                title: Some("Square non-negative".to_string()),
                statement: "x^2 >= 0".to_string(),
                assumptions: vec![],
            })
            .expect("claim");
        ledger
            .update_claim(
                claim.id,
                UpdateClaim {
                    goal_state: Some("x : Real\n⊢ x^2 >= 0".to_string()),
                    status: Some(ClaimStatus::CheckedNumeric),
                    method: Some("native".to_string()),
                    ..UpdateClaim::default()
                },
            )
            .expect("update");

        let status = build_panel(
            PanelKind::StatusLedger,
            TableView::Ledger,
            None,
            &ledger,
            &doctor,
        )
        .expect("status");
        validate_panel_value(PanelKind::StatusLedger, &status).expect("valid status");
        assert_eq!(status["badge"]["label"], "CHECKED NUMERIC");

        let key_value = build_panel(
            PanelKind::KeyValue,
            TableView::Ledger,
            None,
            &ledger,
            &doctor,
        )
        .expect("kv");
        validate_panel_value(PanelKind::KeyValue, &key_value).expect("valid kv");

        let ledger_table = build_panel(PanelKind::Table, TableView::Ledger, None, &ledger, &doctor)
            .expect("table");
        validate_panel_value(PanelKind::Table, &ledger_table).expect("valid table");
        assert_eq!(ledger_table["rows"].as_array().map(Vec::len), Some(1));
        assert_eq!(ledger_table["columns"][0], "ID");

        let goals_table =
            build_panel(PanelKind::Table, TableView::Goals, None, &ledger, &doctor).expect("goals");
        validate_panel_value(PanelKind::Table, &goals_table).expect("valid goals");
        assert_eq!(goals_table["columns"][3], "Goal state");
        assert!(
            goals_table["rows"][0][3]
                .as_str()
                .expect("goal")
                .contains("x^2 >= 0")
        );

        let logs = build_panel(
            PanelKind::LogStream,
            TableView::Ledger,
            None,
            &ledger,
            &doctor,
        )
        .expect("logs");
        validate_panel_value(PanelKind::LogStream, &logs).expect("valid logs");

        let actions = build_panel(
            PanelKind::ActionBar,
            TableView::Ledger,
            None,
            &ledger,
            &doctor,
        )
        .expect("actions");
        validate_panel_value(PanelKind::ActionBar, &actions).expect("valid actions");
        let commands: Vec<&str> = actions["actions"]
            .as_array()
            .expect("actions")
            .iter()
            .filter_map(|action| action["command"].as_str())
            .collect();
        for expected in ["/prove", "/math", "math-export", "math-doctor"] {
            assert!(commands.contains(&expected));
        }
    }

    #[test]
    fn empty_ledger_and_oversized_table_stay_bounded() {
        let (mut ledger, doctor, _dir) = fixture();
        let empty = build_panel(
            PanelKind::StatusLedger,
            TableView::Ledger,
            None,
            &ledger,
            &doctor,
        )
        .expect("status");
        assert_eq!(empty["badge"]["label"], "NO CLAIMS");
        let empty_table = build_panel(PanelKind::Table, TableView::Ledger, None, &ledger, &doctor)
            .expect("table");
        assert_eq!(empty_table["rows"].as_array().map(Vec::len), Some(0));
        assert_eq!(empty_table["empty_text"], "No claims recorded yet.");

        for index in 0..500 {
            ledger
                .add_claim(NewClaim {
                    statement: format!("claim {index} {}", "x".repeat(1500)),
                    ..NewClaim::default()
                })
                .expect("claim");
        }
        let table = build_panel(PanelKind::Table, TableView::Ledger, None, &ledger, &doctor)
            .expect("table");
        let bytes = serde_json::to_vec(&table).expect("json").len();
        assert!(bytes <= MAX_PANEL_JSON_BYTES);
        validate_panel_value(PanelKind::Table, &table).expect("valid");
        let rows = table["rows"].as_array().expect("rows").len();
        assert!(
            rows > 0 && rows < 500,
            "rows should be trimmed to fit, got {rows}"
        );
    }
}
