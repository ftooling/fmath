// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

//! Locked MCP tool catalog and handlers for `fmath-mcp`.

use std::collections::BTreeMap;
use std::path::{Component, Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard};

use fmath_core::{
    ClaimStatus, DoctorReport, EquivalenceOptions, FmathError, LeanBackend, LeanCheckOptions,
    Ledger, MAX_PANEL_JSON_BYTES, NewClaim, PanelKind, ReportFormat, SmtCheckOptions, TableView,
    UpdateClaim, Z3Backend, build_panel, check_equivalence, evaluate_exact, validate_panel_value,
};
use schemars::JsonSchema;
use serde::Deserialize;
use serde::de::DeserializeOwned;
use serde_json::{Map, Value, json};

use crate::registry::schema_of;

const MAX_EXPORT_BYTES: usize = 4 * 1024 * 1024;

/// Tool names locked in `schema-lock.json`.
pub const MATH_DOCTOR: &str = "math_doctor";
/// Exact rational evaluation.
pub const EVAL_EXACT: &str = "eval_exact";
/// Symbolic/numeric equivalence check.
pub const CHECK_EQUIVALENCE: &str = "check_equivalence";
/// Fail-closed Lean proof check.
pub const LEAN_CHECK_PROOF: &str = "lean_check_proof";
/// Lean goal-state inspection.
pub const LEAN_INSPECT_GOALS: &str = "lean_inspect_goals";
/// Z3 SMT-LIB2 check.
pub const SMT_CHECK: &str = "smt_check";
/// Add a ledger claim.
pub const LEDGER_ADD_CLAIM: &str = "ledger_add_claim";
/// Update a ledger claim.
pub const LEDGER_UPDATE_CLAIM: &str = "ledger_update_claim";
/// Ledger summary.
pub const LEDGER_SUMMARY: &str = "ledger_summary";
/// Export a proof report.
pub const EXPORT_PROOF_REPORT: &str = "export_proof_report";
/// Strict declarative panel payload.
pub const PANEL_SNAPSHOT: &str = "panel_snapshot";

/// Shared context for every tool call.
#[derive(Clone)]
pub struct ToolContext {
    /// Canonical workspace root.
    pub root: PathBuf,
    /// Resolved ledger database path (or `:memory:`).
    pub ledger_path: PathBuf,
    /// SQLite ledger behind a mutex.
    pub ledger: Arc<Mutex<Ledger>>,
    /// Lean backend for this workspace.
    pub lean: LeanBackend,
    /// Z3 backend from environment/PATH.
    pub z3: Z3Backend,
    /// Extra Lean axioms approved by the server operator at startup through
    /// `FMATH_LEAN_APPROVED_AXIOMS`. Tool arguments can never widen this list.
    pub lean_approved_axioms: Vec<String>,
}

fn server_approved_axioms() -> Vec<String> {
    std::env::var("FMATH_LEAN_APPROVED_AXIOMS")
        .ok()
        .map(|raw| {
            raw.split([',', ' ', '\t', '\n', '\r'])
                .map(str::trim)
                .filter(|item| !item.is_empty())
                .map(ToString::to_string)
                .collect()
        })
        .unwrap_or_default()
}

impl std::fmt::Debug for ToolContext {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ToolContext")
            .field("root", &self.root)
            .field("ledger_path", &self.ledger_path)
            .finish_non_exhaustive()
    }
}

impl ToolContext {
    /// Build a context rooted at `root`, opening or creating the ledger.
    ///
    /// # Errors
    ///
    /// Returns I/O, validation or ledger errors when the workspace or ledger
    /// cannot be opened.
    pub fn new(root: impl AsRef<Path>, ledger_path: impl AsRef<Path>) -> Result<Self, FmathError> {
        let root = std::fs::canonicalize(root.as_ref()).map_err(|error| {
            FmathError::Io(format!(
                "cannot canonicalize workspace root {}: {error}",
                root.as_ref().display()
            ))
        })?;
        if !root.is_dir() {
            return Err(FmathError::Validation(format!(
                "workspace root is not a directory: {}",
                root.display()
            )));
        }
        let raw_ledger = ledger_path.as_ref();
        let ledger_path = if raw_ledger == Path::new(":memory:") || raw_ledger.is_absolute() {
            raw_ledger.to_path_buf()
        } else {
            root.join(raw_ledger)
        };
        let ledger = Ledger::open(&ledger_path)?;
        let lean = LeanBackend::for_workspace(&root);
        let z3 = Z3Backend::from_env();
        Ok(Self {
            root,
            ledger_path,
            ledger: Arc::new(Mutex::new(ledger)),
            lean,
            z3,
            lean_approved_axioms: server_approved_axioms(),
        })
    }

    /// Lock the ledger, recovering from a poisoned mutex.
    pub fn ledger(&self) -> MutexGuard<'_, Ledger> {
        self.ledger
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// Fresh honest doctor report.
    #[must_use]
    pub fn doctor_report(&self) -> DoctorReport {
        DoctorReport::detect(&self.root, &self.ledger_path)
    }

    /// Resolve an input file path and enforce workspace confinement.
    ///
    /// # Errors
    ///
    /// Returns validation or I/O errors when the path is empty, missing,
    /// non-regular or escapes the workspace after canonicalization.
    pub fn resolve_input_path(&self, raw: &str) -> Result<PathBuf, FmathError> {
        if raw.trim().is_empty() || raw.contains('\0') {
            return Err(FmathError::Validation(
                "path must be a non-empty path without NUL bytes".to_string(),
            ));
        }
        let candidate = if Path::new(raw).is_absolute() {
            PathBuf::from(raw)
        } else {
            self.root.join(raw)
        };
        let canonical = std::fs::canonicalize(&candidate)
            .map_err(|error| FmathError::Io(format!("cannot resolve {raw}: {error}")))?;
        if !canonical.starts_with(&self.root) {
            return Err(FmathError::Validation(format!(
                "path `{raw}` escapes the workspace root"
            )));
        }
        if !canonical.is_file() {
            return Err(FmathError::Validation(format!(
                "path `{raw}` is not a regular file"
            )));
        }
        Ok(canonical)
    }

    /// Resolve a relative output path safely inside the workspace.
    ///
    /// # Errors
    ///
    /// Rejects absolute paths, parent traversal, symlink escapes and paths whose
    /// existing ancestor leaves the workspace.
    pub fn resolve_output_path(&self, raw: &str) -> Result<PathBuf, FmathError> {
        if raw.trim().is_empty() || raw.contains('\0') {
            return Err(FmathError::Validation(
                "output_path must be a non-empty relative path".to_string(),
            ));
        }
        let path = Path::new(raw);
        if path.is_absolute() {
            return Err(FmathError::Validation(
                "output_path must be relative to the workspace".to_string(),
            ));
        }
        let mut components = 0usize;
        for component in path.components() {
            match component {
                Component::Normal(part) if !part.to_string_lossy().is_empty() => {
                    components += 1;
                }
                _ => {
                    return Err(FmathError::Validation(
                        "output_path must not contain `..`, `.` or path prefixes".to_string(),
                    ));
                }
            }
        }
        if components == 0 {
            return Err(FmathError::Validation(
                "output_path must name a file".to_string(),
            ));
        }
        let candidate = self.root.join(path);
        if let Ok(metadata) = std::fs::symlink_metadata(&candidate)
            && metadata.file_type().is_symlink()
        {
            return Err(FmathError::Validation(
                "output_path must not be a symlink".to_string(),
            ));
        }
        let mut ancestor = candidate.as_path();
        while !ancestor.exists() {
            ancestor = ancestor
                .parent()
                .ok_or_else(|| FmathError::Validation("invalid output_path".to_string()))?;
        }
        let canonical_ancestor = std::fs::canonicalize(ancestor)
            .map_err(|error| FmathError::Io(format!("cannot resolve output_path: {error}")))?;
        if !canonical_ancestor.starts_with(&self.root) {
            return Err(FmathError::Validation(
                "output_path escapes the workspace root".to_string(),
            ));
        }
        if candidate.exists() {
            let canonical = std::fs::canonicalize(&candidate)
                .map_err(|error| FmathError::Io(format!("cannot resolve output_path: {error}")))?;
            if !canonical.starts_with(&self.root) || !canonical.is_file() {
                return Err(FmathError::Validation(
                    "output_path must be a file inside the workspace".to_string(),
                ));
            }
        }
        Ok(candidate)
    }
}

fn parse<T: DeserializeOwned>(tool: &str, arguments: Value) -> Result<T, FmathError> {
    let arguments = match arguments {
        Value::Null => Value::Object(Map::new()),
        other => other,
    };
    serde_json::from_value(arguments)
        .map_err(|error| FmathError::Validation(format!("invalid arguments for `{tool}`: {error}")))
}

fn to_value<T: serde::Serialize>(tool: &str, value: T) -> Result<Value, FmathError> {
    serde_json::to_value(value)
        .map_err(|error| FmathError::Serialization(format!("`{tool}` result failed: {error}")))
}

fn resolve_source(
    context: &ToolContext,
    source: Option<String>,
    path: Option<String>,
    max_bytes: usize,
) -> Result<String, FmathError> {
    match (source, path) {
        (Some(source), None) => {
            if source.len() > max_bytes {
                return Err(FmathError::LimitExceeded(format!(
                    "inline source exceeds {max_bytes} bytes"
                )));
            }
            if source.trim().is_empty() {
                return Err(FmathError::Validation(
                    "inline source must not be empty".to_string(),
                ));
            }
            Ok(source)
        }
        (None, Some(path)) => {
            let resolved = context.resolve_input_path(&path)?;
            fmath_core::run::read_text_bounded(&resolved, max_bytes)
        }
        _ => Err(FmathError::Validation(
            "provide exactly one of `source` or `path`".to_string(),
        )),
    }
}

#[derive(Debug, Deserialize, JsonSchema)]
/// Arguments for `math_doctor`.
pub struct MathDoctorInput {}

#[derive(Debug, Deserialize, JsonSchema)]
/// Arguments for `eval_exact`.
pub struct EvalExactInput {
    /// Expression using numbers, variables, `+ - * / ^`, parentheses and
    /// functions `abs`, `floor`, `ceil`, `min`, `max`.
    pub expression: String,
    /// Variable bindings as exact rational strings (`"1/3"`, `"-2.5"`).
    #[serde(default)]
    pub variables: BTreeMap<String, String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
/// Arguments for `check_equivalence`.
pub struct CheckEquivalenceInput {
    /// Left-hand expression.
    pub lhs: String,
    /// Right-hand expression.
    pub rhs: String,
    /// Opt in to the optional read-only SymPy adapter when available.
    #[serde(default)]
    pub use_sympy: bool,
}

#[derive(Debug, Deserialize, JsonSchema)]
/// Arguments for `lean_check_proof`.
pub struct LeanCheckProofInput {
    /// Inline Lean 4 source. Mutually exclusive with `path`.
    #[serde(default)]
    pub source: Option<String>,
    /// Workspace-relative or workspace-contained Lean file path. Mutually
    /// exclusive with `source`.
    #[serde(default)]
    pub path: Option<String>,
    /// Claim id to attach a recorded proof attempt to. A verified proof
    /// promotes the claim to `qed_formal`.
    #[serde(default)]
    pub claim_id: Option<i64>,
    /// Timeout in milliseconds (100..=300000, default 30000).
    #[serde(default)]
    pub timeout_ms: Option<u64>,
}

#[derive(Debug, Deserialize, JsonSchema)]
/// Arguments for `lean_inspect_goals`.
pub struct LeanInspectGoalsInput {
    /// Inline Lean source. Mutually exclusive with `path`.
    #[serde(default)]
    pub source: Option<String>,
    /// Workspace-contained Lean file path. Mutually exclusive with `source`.
    #[serde(default)]
    pub path: Option<String>,
    /// Timeout in milliseconds (100..=300000, default 30000).
    #[serde(default)]
    pub timeout_ms: Option<u64>,
}

#[derive(Debug, Deserialize, JsonSchema)]
/// Arguments for `smt_check`.
pub struct SmtCheckInput {
    /// Inline SMT-LIB2 script. Mutually exclusive with `path`.
    #[serde(default)]
    pub script: Option<String>,
    /// Workspace-contained `.smt2` file path. Mutually exclusive with `script`.
    #[serde(default)]
    pub path: Option<String>,
    /// Timeout in milliseconds (100..=120000, default 10000).
    #[serde(default)]
    pub timeout_ms: Option<u64>,
    /// Z3 memory limit in megabytes (16..=16384, default 512).
    #[serde(default)]
    pub memory_mb: Option<u64>,
    /// Claim id to record the attempt against. A clean `unsat` promotes an
    /// unverified/non-formal claim to `smt_unsat`.
    #[serde(default)]
    pub claim_id: Option<i64>,
}

#[derive(Debug, Deserialize, JsonSchema)]
/// Arguments for `ledger_add_claim`.
pub struct LedgerAddClaimInput {
    /// Optional short title.
    #[serde(default)]
    pub title: Option<String>,
    /// Exact statement or claim.
    pub statement: String,
    /// Explicit assumptions.
    #[serde(default)]
    pub assumptions: Vec<String>,
}

#[derive(Debug, Deserialize, JsonSchema)]
/// Arguments for `ledger_update_claim`.
pub struct LedgerUpdateClaimInput {
    /// Claim id.
    pub id: i64,
    /// New status: `unverified`, `checked_numeric`, `smt_unsat`, `qed_formal`
    /// or `refuted`.
    #[serde(default)]
    pub status: Option<String>,
    /// Method/backend label.
    #[serde(default)]
    pub method: Option<String>,
    /// Proof source or SMT script.
    #[serde(default)]
    pub proof: Option<String>,
    /// Counterexample JSON; required for `refuted`.
    #[serde(default)]
    pub counterexample: Option<Value>,
    /// Recorded goal state text.
    #[serde(default)]
    pub goal_state: Option<String>,
    /// Transcript JSON.
    #[serde(default)]
    pub transcript: Option<Value>,
    /// Verified proof attempt id. Required to promote to `qed_formal` or
    /// `smt_unsat`.
    #[serde(default)]
    pub attempt_id: Option<i64>,
}

#[derive(Debug, Deserialize, JsonSchema)]
/// Arguments for `ledger_summary`.
pub struct LedgerSummaryInput {}

#[derive(Debug, Deserialize, JsonSchema)]
/// Arguments for `export_proof_report`.
pub struct ExportProofReportInput {
    /// `json`, `jsonl` or `markdown` (default `json`).
    #[serde(default = "default_report_format")]
    pub format: String,
    /// Optional relative output path within the workspace. When omitted, the
    /// report content is returned inline.
    #[serde(default)]
    pub output_path: Option<String>,
}

fn default_report_format() -> String {
    "json".to_string()
}

#[derive(Debug, Deserialize, JsonSchema)]
/// Arguments for `panel_snapshot`.
pub struct PanelSnapshotInput {
    /// Panel kind: `status_ledger`, `key_value`, `table`, `log_stream` or
    /// `action_bar`.
    pub panel: String,
    /// Optional table view: `ledger` (default) or `goals`.
    #[serde(default)]
    pub view: Option<String>,
    /// Optional claim id filter for table views.
    #[serde(default)]
    pub claim_id: Option<i64>,
}

/// Everything the MCP server needs for one tool.
#[derive(Clone)]
pub struct ToolSpec {
    /// Stable MCP tool name.
    pub name: &'static str,
    /// One-line description for `tools/list`.
    pub description: &'static str,
    /// JSON Schema object for arguments.
    pub schema: Arc<Map<String, Value>>,
    /// Read-only annotation.
    pub read_only: bool,
    /// Handler invoked after argument decoding.
    pub handler: fn(&ToolContext, Value) -> Result<Value, FmathError>,
}

impl std::fmt::Debug for ToolSpec {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ToolSpec")
            .field("name", &self.name)
            .field("read_only", &self.read_only)
            .finish_non_exhaustive()
    }
}

fn math_doctor_handler(context: &ToolContext, arguments: Value) -> Result<Value, FmathError> {
    let _: MathDoctorInput = parse(MATH_DOCTOR, arguments)?;
    context.doctor_report().to_json()
}

fn eval_exact_handler(context: &ToolContext, arguments: Value) -> Result<Value, FmathError> {
    let _ = context;
    let input: EvalExactInput = parse(EVAL_EXACT, arguments)?;
    if input.expression.len() > 64 * 1024 {
        return Err(FmathError::LimitExceeded(
            "expression exceeds 64 KiB".to_string(),
        ));
    }
    let result = evaluate_exact(&input.expression, &input.variables)?;
    to_value(EVAL_EXACT, result)
}

fn check_equivalence_handler(context: &ToolContext, arguments: Value) -> Result<Value, FmathError> {
    let _ = context;
    let input: CheckEquivalenceInput = parse(CHECK_EQUIVALENCE, arguments)?;
    if input.lhs.len() > 64 * 1024 || input.rhs.len() > 64 * 1024 {
        return Err(FmathError::LimitExceeded(
            "each expression side is limited to 64 KiB".to_string(),
        ));
    }
    let result = check_equivalence(
        &input.lhs,
        &input.rhs,
        EquivalenceOptions {
            use_sympy: input.use_sympy,
        },
    )?;
    to_value(CHECK_EQUIVALENCE, result)
}

fn lean_check_proof_handler(context: &ToolContext, arguments: Value) -> Result<Value, FmathError> {
    let input: LeanCheckProofInput = parse(LEAN_CHECK_PROOF, arguments)?;
    let source = resolve_source(
        context,
        input.source,
        input.path,
        fmath_core::lean::MAX_LEAN_SOURCE_BYTES,
    )?;
    let options = LeanCheckOptions {
        timeout_ms: input.timeout_ms,
        approved_axioms: if context.lean_approved_axioms.is_empty() {
            None
        } else {
            Some(context.lean_approved_axioms.clone())
        },
    };
    let result = context.lean.check_proof(&source, &options)?;
    let mut value = to_value(LEAN_CHECK_PROOF, &result)?;
    if let Some(claim_id) = input.claim_id {
        let mut ledger = context.ledger();
        let attempt = ledger.record_lean_attempt(claim_id, &result, &source)?;
        let claim = if result.qed {
            ledger.update_claim(
                claim_id,
                UpdateClaim {
                    status: Some(ClaimStatus::QedFormal),
                    method: Some("lean".to_string()),
                    proof: Some(source),
                    attempt_id: Some(attempt.id),
                    ..UpdateClaim::default()
                },
            )?
        } else {
            ledger
                .get_claim(claim_id)?
                .ok_or_else(|| FmathError::Ledger(format!("unknown claim {claim_id}")))?
        };
        if let Some(object) = value.as_object_mut() {
            object.insert("attempt_id".to_string(), json!(attempt.id));
            object.insert("claim_status".to_string(), json!(claim.status.as_str()));
        }
    }
    Ok(value)
}

fn lean_inspect_goals_handler(
    context: &ToolContext,
    arguments: Value,
) -> Result<Value, FmathError> {
    let input: LeanInspectGoalsInput = parse(LEAN_INSPECT_GOALS, arguments)?;
    let source = resolve_source(
        context,
        input.source,
        input.path,
        fmath_core::lean::MAX_LEAN_SOURCE_BYTES,
    )?;
    let result = context.lean.inspect_goals(&source, input.timeout_ms)?;
    to_value(LEAN_INSPECT_GOALS, result)
}

fn smt_check_handler(context: &ToolContext, arguments: Value) -> Result<Value, FmathError> {
    let input: SmtCheckInput = parse(SMT_CHECK, arguments)?;
    let script = resolve_source(
        context,
        input.script,
        input.path,
        fmath_core::smt::MAX_SMT_SCRIPT_BYTES,
    )?;
    let options = SmtCheckOptions {
        timeout_ms: input.timeout_ms,
        memory_mb: input.memory_mb,
    };
    let result = context.z3.check_script(&script, &options)?;
    let mut value = to_value(SMT_CHECK, &result)?;
    if let Some(claim_id) = input.claim_id {
        let mut ledger = context.ledger();
        let attempt = ledger.record_smt_attempt(claim_id, &result, &script)?;
        let current = ledger
            .get_claim(claim_id)?
            .ok_or_else(|| FmathError::Ledger(format!("unknown claim {claim_id}")))?;
        let claim = if result.qed && current.status != ClaimStatus::QedFormal {
            ledger.update_claim(
                claim_id,
                UpdateClaim {
                    status: Some(ClaimStatus::SmtUnsat),
                    method: Some("z3".to_string()),
                    proof: Some(script),
                    attempt_id: Some(attempt.id),
                    ..UpdateClaim::default()
                },
            )?
        } else {
            current
        };
        if let Some(object) = value.as_object_mut() {
            object.insert("attempt_id".to_string(), json!(attempt.id));
            object.insert("claim_status".to_string(), json!(claim.status.as_str()));
        }
    }
    Ok(value)
}

fn ledger_add_claim_handler(context: &ToolContext, arguments: Value) -> Result<Value, FmathError> {
    let input: LedgerAddClaimInput = parse(LEDGER_ADD_CLAIM, arguments)?;
    let mut ledger = context.ledger();
    let claim = ledger.add_claim(NewClaim {
        title: input.title,
        statement: input.statement,
        assumptions: input.assumptions,
    })?;
    to_value(LEDGER_ADD_CLAIM, claim)
}

fn ledger_update_claim_handler(
    context: &ToolContext,
    arguments: Value,
) -> Result<Value, FmathError> {
    let input: LedgerUpdateClaimInput = parse(LEDGER_UPDATE_CLAIM, arguments)?;
    let status = match input.status.as_deref() {
        Some(status) => Some(ClaimStatus::parse(status)?),
        None => None,
    };
    let mut ledger = context.ledger();
    let claim = ledger.update_claim(
        input.id,
        UpdateClaim {
            status,
            method: input.method,
            proof: input.proof,
            counterexample: input.counterexample,
            goal_state: input.goal_state,
            transcript: input.transcript,
            attempt_id: input.attempt_id,
        },
    )?;
    to_value(LEDGER_UPDATE_CLAIM, claim)
}

fn ledger_summary_handler(context: &ToolContext, arguments: Value) -> Result<Value, FmathError> {
    let _: LedgerSummaryInput = parse(LEDGER_SUMMARY, arguments)?;
    let ledger = context.ledger();
    to_value(LEDGER_SUMMARY, ledger.summary()?)
}

fn export_proof_report_handler(
    context: &ToolContext,
    arguments: Value,
) -> Result<Value, FmathError> {
    let input: ExportProofReportInput = parse(EXPORT_PROOF_REPORT, arguments)?;
    let format = ReportFormat::parse(&input.format)?;
    let report = {
        let ledger = context.ledger();
        ledger.export_report(format)?
    };
    if report.bytes > MAX_EXPORT_BYTES {
        return Err(FmathError::LimitExceeded(format!(
            "report is {} bytes, above the {MAX_EXPORT_BYTES} byte MCP limit",
            report.bytes
        )));
    }
    if let Some(raw_path) = input.output_path {
        let path = context.resolve_output_path(&raw_path)?;
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(|error| FmathError::Io(error.to_string()))?;
        }
        std::fs::write(&path, report.content.as_bytes())
            .map_err(|error| FmathError::Io(error.to_string()))?;
        return Ok(json!({
            "format": report.format,
            "generated_at": report.generated_at,
            "bytes": report.bytes,
            "sha256": report.sha256,
            "path": raw_path,
            "content": Value::Null,
        }));
    }
    Ok(json!({
        "format": report.format,
        "generated_at": report.generated_at,
        "bytes": report.bytes,
        "sha256": report.sha256,
        "path": Value::Null,
        "content": report.content,
    }))
}

fn panel_snapshot_handler(context: &ToolContext, arguments: Value) -> Result<Value, FmathError> {
    let input: PanelSnapshotInput = parse(PANEL_SNAPSHOT, arguments)?;
    let kind = input.panel.parse::<PanelKind>()?;
    let view = match input.view.as_deref() {
        Some(view) => view.parse::<TableView>()?,
        None => TableView::Ledger,
    };
    let doctor = context.doctor_report();
    let ledger = context.ledger();
    let value = build_panel(kind, view, input.claim_id, &ledger, &doctor)?;
    validate_panel_value(kind, &value)?;
    let bytes = serde_json::to_vec(&value)?.len();
    if bytes > MAX_PANEL_JSON_BYTES {
        return Err(FmathError::LimitExceeded(format!(
            "panel snapshot exceeds {MAX_PANEL_JSON_BYTES} bytes"
        )));
    }
    Ok(value)
}

/// Build the complete locked tool catalog.
///
/// # Errors
///
/// Returns an error if a JSON Schema cannot be generated.
pub fn tool_specs() -> Result<Vec<ToolSpec>, String> {
    Ok(vec![
        ToolSpec {
            name: MATH_DOCTOR,
            description: "Honest availability and version report for native exact engine, Lean 4, Z3, SymPy and the verification ledger.",
            schema: schema_of::<MathDoctorInput>()?,
            read_only: true,
            handler: math_doctor_handler,
        },
        ToolSpec {
            name: EVAL_EXACT,
            description: "Evaluate an expression over exact arbitrary-precision rationals with optional variable bindings.",
            schema: schema_of::<EvalExactInput>()?,
            read_only: true,
            handler: eval_exact_handler,
        },
        ToolSpec {
            name: CHECK_EQUIVALENCE,
            description: "Check whether two expressions are equivalent. Uses exact rational-function normalization, then deterministic spot checks and optional read-only SymPy.",
            schema: schema_of::<CheckEquivalenceInput>()?,
            read_only: true,
            handler: check_equivalence_handler,
        },
        ToolSpec {
            name: LEAN_CHECK_PROOF,
            description: "Run Lean 4 on an isolated file with a fail-closed gate: no sorry/admit, no compile-time code execution constructs, #print axioms audit, standard axioms only unless the server operator configured FMATH_LEAN_APPROVED_AXIOMS, named theorem required. Optionally records a ledger attempt and promotes to qed_formal.",
            schema: schema_of::<LeanCheckProofInput>()?,
            read_only: false,
            handler: lean_check_proof_handler,
        },
        ToolSpec {
            name: LEAN_INSPECT_GOALS,
            description: "Run Lean 4 on a snippet and parse goal states from unsolved-goal or trace_state diagnostics.",
            schema: schema_of::<LeanInspectGoalsInput>()?,
            read_only: true,
            handler: lean_inspect_goals_handler,
        },
        ToolSpec {
            name: SMT_CHECK,
            description: "Run an SMT-LIB2 script under Z3 with timeout and memory caps; return sat/unsat/unknown and a structured counterexample model on sat.",
            schema: schema_of::<SmtCheckInput>()?,
            read_only: false,
            handler: smt_check_handler,
        },
        ToolSpec {
            name: LEDGER_ADD_CLAIM,
            description: "Add an unverified claim to the SQLite proof ledger.",
            schema: schema_of::<LedgerAddClaimInput>()?,
            read_only: false,
            handler: ledger_add_claim_handler,
        },
        ToolSpec {
            name: LEDGER_UPDATE_CLAIM,
            description: "Update a claim with fail-closed invariants: qed_formal and smt_unsat require stored verified attempts, refuted requires a counterexample.",
            schema: schema_of::<LedgerUpdateClaimInput>()?,
            read_only: false,
            handler: ledger_update_claim_handler,
        },
        ToolSpec {
            name: LEDGER_SUMMARY,
            description: "Summarize claim counts by verification status and total proof attempts.",
            schema: schema_of::<LedgerSummaryInput>()?,
            read_only: true,
            handler: ledger_summary_handler,
        },
        ToolSpec {
            name: EXPORT_PROOF_REPORT,
            description: "Export a reproducible JSON, JSONL or Markdown proof report with transcripts and SHA-256 integrity hash.",
            schema: schema_of::<ExportProofReportInput>()?,
            read_only: false,
            handler: export_proof_report_handler,
        },
        ToolSpec {
            name: PANEL_SNAPSHOT,
            description: "Return one strict declarative fcode panel payload (status_ledger, key_value, table, log_stream or action_bar), bounded to 256 KiB.",
            schema: schema_of::<PanelSnapshotInput>()?,
            read_only: true,
            handler: panel_snapshot_handler,
        },
    ])
}

#[cfg(test)]
mod tests {
    use super::*;

    fn context() -> (ToolContext, tempfile::TempDir) {
        let dir = tempfile::tempdir().expect("tempdir");
        let context = ToolContext::new(dir.path(), ":memory:").expect("context");
        (context, dir)
    }

    fn test_tool(name: &str) -> ToolSpec {
        tool_specs()
            .expect("specs")
            .into_iter()
            .find(|spec| spec.name == name)
            .expect("tool")
    }

    #[test]
    fn exact_tools_return_typed_results_and_errors() {
        let (context, _dir) = context();
        let eval = (test_tool(EVAL_EXACT).handler)(
            &context,
            json!({"expression": "(x + 1/6) / 2", "variables": {"x": "1/3"}}),
        )
        .expect("eval");
        assert_eq!(eval["canonical"], "1/4");

        let equivalence = (test_tool(CHECK_EQUIVALENCE).handler)(
            &context,
            json!({"lhs": "(x + 1)^2", "rhs": "x^2 + 2*x + 1"}),
        )
        .expect("equiv");
        assert_eq!(equivalence["status"], "equivalent");

        let error = (test_tool(EVAL_EXACT).handler)(
            &context,
            json!({"expression": "1/(x - x)", "variables": {"x": "1"}}),
        )
        .expect_err("division by zero");
        assert!(matches!(error, FmathError::DivisionByZero));
    }

    #[test]
    fn ledger_tools_enforce_attempt_gate() {
        let (context, _dir) = context();
        let claim = (test_tool(LEDGER_ADD_CLAIM).handler)(
            &context,
            json!({"title": "Toy", "statement": "1 + 1 = 2"}),
        )
        .expect("add");
        let id = claim["id"].as_i64().expect("id");
        let rejected = (test_tool(LEDGER_UPDATE_CLAIM).handler)(
            &context,
            json!({"id": id, "status": "qed_formal"}),
        )
        .expect_err("must reject unverified QED");
        assert!(matches!(rejected, FmathError::LedgerInvariant(_)));

        let refuted = (test_tool(LEDGER_UPDATE_CLAIM).handler)(
            &context,
            json!({"id": id, "status": "refuted", "counterexample": {"x": 1}}),
        )
        .expect("refute");
        assert_eq!(refuted["status"], "refuted");

        let summary = (test_tool(LEDGER_SUMMARY).handler)(&context, json!({})).expect("summary");
        assert_eq!(summary["total_claims"], 1);
        assert_eq!(summary["refuted"], 1);
    }

    #[test]
    fn panels_are_strict_and_bounded() {
        let (context, _dir) = context();
        let added =
            (test_tool(LEDGER_ADD_CLAIM).handler)(&context, json!({"statement": "2 + 2 = 4"}))
                .expect("claim");
        assert_eq!(added["status"], "unverified");
        for (panel, kind) in [
            ("status_ledger", PanelKind::StatusLedger),
            ("key_value", PanelKind::KeyValue),
            ("table", PanelKind::Table),
            ("log_stream", PanelKind::LogStream),
            ("action_bar", PanelKind::ActionBar),
        ] {
            let value = (test_tool(PANEL_SNAPSHOT).handler)(&context, json!({"panel": panel}))
                .expect("panel");
            validate_panel_value(kind, &value).expect("strict schema");
            assert!(serde_json::to_vec(&value).expect("json").len() <= MAX_PANEL_JSON_BYTES);
        }
        let error = (test_tool(PANEL_SNAPSHOT).handler)(&context, json!({"panel": "html"}))
            .expect_err("unknown panel");
        assert!(matches!(error, FmathError::Validation(_)));
    }

    #[test]
    fn source_path_and_output_path_confinement() {
        let (context, dir) = context();
        std::fs::write(
            dir.path().join("ok.lean"),
            "theorem demo : True := trivial\n",
        )
        .expect("write");
        let source =
            resolve_source(&context, None, Some("ok.lean".to_string()), 1024).expect("read");
        assert!(source.contains("theorem demo"));
        assert!(resolve_source(&context, None, Some("../outside".to_string()), 1024).is_err());
        assert!(
            resolve_source(
                &context,
                Some("a".to_string()),
                Some("ok.lean".to_string()),
                1024
            )
            .is_err()
        );

        let report = (test_tool(EXPORT_PROOF_REPORT).handler)(
            &context,
            json!({"format": "json", "output_path": "reports/proof.json"}),
        )
        .expect("export");
        assert_eq!(report["path"], "reports/proof.json");
        assert!(dir.path().join("reports/proof.json").is_file());
        assert!(context.resolve_output_path("../escape.json").is_err());
        assert!(context.resolve_output_path("/tmp/escape.json").is_err());

        let inline = (test_tool(EXPORT_PROOF_REPORT).handler)(&context, json!({"format": "jsonl"}))
            .expect("inline");
        assert!(
            inline["content"]
                .as_str()
                .expect("content")
                .contains("\"type\":\"meta\"")
        );
        assert_eq!(inline["path"], Value::Null);
    }

    #[test]
    fn lean_tool_schema_has_no_caller_axiom_whitelist() {
        let spec = test_tool(LEAN_CHECK_PROOF);
        let schema = serde_json::to_string(&spec.schema).expect("schema JSON");
        assert!(
            !schema.contains("approved_axioms"),
            "MCP callers must not be able to widen the Lean axiom whitelist"
        );
    }

    #[test]
    fn doctor_and_unavailable_backends_are_clean() {
        let (context, dir) = context();
        let doctor = (test_tool(MATH_DOCTOR).handler)(&context, json!({})).expect("doctor");
        assert_eq!(doctor["native"]["available"], true);
        assert_eq!(doctor["ledger"]["available"], true);

        // Missing explicit binaries must produce typed backend_unavailable errors.
        let mut offline = context.clone();
        offline.lean = LeanBackend::new(fmath_core::LeanConfig {
            lean_bin: Some(dir.path().join("missing-lean")),
            ..fmath_core::LeanConfig::default()
        });
        offline.z3 = Z3Backend::new(fmath_core::SmtConfig {
            z3_bin: Some(dir.path().join("missing-z3")),
        });
        let lean_error = (test_tool(LEAN_CHECK_PROOF).handler)(
            &offline,
            json!({"source": "theorem demo : True := trivial"}),
        )
        .expect_err("missing lean");
        assert_eq!(fmath_core::code_for(&lean_error), "backend_unavailable");
        let smt_error = (test_tool(SMT_CHECK).handler)(&offline, json!({"script": "(check-sat)"}))
            .expect_err("missing z3");
        assert_eq!(fmath_core::code_for(&smt_error), "backend_unavailable");
    }
}
