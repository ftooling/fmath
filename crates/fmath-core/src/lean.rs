// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

//! Lean 4 / Lake verification backend.
//!
//! Verification is deliberately fail-closed. A QED result requires:
//! - a clean compiler exit with no diagnostics errors,
//! - no `sorry` or `admit` tokens outside comments and strings,
//! - at least one named theorem or lemma (anonymous `example`-only files fail),
//! - a `#print axioms` report for every named declaration,
//! - every reported axiom inside the approved whitelist and never `sorryAx`.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::error::FmathError;
use crate::run::{RunSpec, find_in_path, run_bounded};

/// Backend identifier.
pub const LEAN_BACKEND: &str = "lean";
/// Default per-run timeout.
pub const DEFAULT_LEAN_TIMEOUT_MS: u64 = 30_000;
/// Maximum accepted timeout.
pub const MAX_LEAN_TIMEOUT_MS: u64 = 300_000;
/// Maximum source size.
pub const MAX_LEAN_SOURCE_BYTES: usize = 512 * 1024;
/// Maximum captured bytes per output stream.
pub const MAX_LEAN_OUTPUT_BYTES: usize = 1024 * 1024;
/// Standard Lean axioms accepted by default.
pub const DEFAULT_APPROVED_AXIOMS: &[&str] = &["propext", "Classical.choice", "Quot.sound"];
/// Axioms that can never be approved.
pub const FORBIDDEN_AXIOMS: &[&str] = &["sorryAx", "admit"];
/// Compile-time code execution constructs rejected before Lean is spawned.
///
/// Untrusted proof snippets must not run arbitrary compile-time code through
/// `#eval`, custom elaborators, macros or FFI attributes. Ordinary proof files
/// and `set_option` commands remain allowed.
pub const FORBIDDEN_LEAN_CONSTRUCTS: &[&str] = &[
    "#eval",
    "#exit",
    "#run",
    "run_cmd",
    "run_elab",
    "run_meta",
    "run_tac",
    "unsafe",
    "implemented_by",
    "extern",
    "initialize",
    "builtin_initialize",
    "macro",
    "macro_rules",
    "syntax",
    "elab",
    "elab_rules",
    "declare_syntax_cat",
    "add_decl",
];

fn sha256_hex(bytes: &[u8]) -> String {
    let digest = Sha256::digest(bytes);
    let mut output = String::with_capacity(64);
    for byte in digest {
        use std::fmt::Write as _;
        let _ = write!(output, "{byte:02x}");
    }
    output
}

/// Configuration for locating Lean 4.
#[derive(Debug, Clone, Default)]
pub struct LeanConfig {
    /// Explicit `lean` executable.
    pub lean_bin: Option<PathBuf>,
    /// Explicit `lake` executable.
    pub lake_bin: Option<PathBuf>,
    /// Project directory used with `lake env lean`.
    pub project_dir: Option<PathBuf>,
}

impl LeanConfig {
    /// Detect tools from environment overrides and `PATH`.
    #[must_use]
    pub fn from_env() -> Self {
        let env_path = |name: &str| {
            std::env::var_os(name)
                .filter(|value| !value.is_empty())
                .map(PathBuf::from)
        };
        let lean_bin = env_path("FMATH_LEAN_BIN").or_else(|| find_in_path("lean"));
        let lake_bin = env_path("FMATH_LAKE_BIN").or_else(|| find_in_path("lake"));
        let project_dir = env_path("FMATH_LEAN_PROJECT");
        Self {
            lean_bin,
            lake_bin,
            project_dir,
        }
    }

    /// Detect tools and use `lake env lean` when the workspace has a Lakefile.
    #[must_use]
    pub fn for_workspace(root: &Path) -> Self {
        let mut config = Self::from_env();
        if config.project_dir.is_none()
            && config.lake_bin.is_some()
            && (root.join("lakefile.lean").is_file() || root.join("lakefile.toml").is_file())
        {
            config.project_dir = Some(root.to_path_buf());
        }
        config
    }

    fn use_lake(&self) -> bool {
        self.lake_bin.is_some() && self.project_dir.is_some()
    }

    /// Execution mode label.
    #[must_use]
    pub fn mode(&self) -> &'static str {
        if self.use_lake() {
            "lake env lean"
        } else {
            "lean"
        }
    }
}

/// Availability report for Lean.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct LeanAvailability {
    /// Whether a usable Lean command was found.
    pub available: bool,
    /// Backend name.
    pub backend: String,
    /// Execution mode label.
    pub mode: String,
    /// Resolved `lean` path, when present.
    pub lean_bin: Option<String>,
    /// Resolved `lake` path, when present.
    pub lake_bin: Option<String>,
    /// Project directory for Lake mode.
    pub project_dir: Option<String>,
    /// Version line reported by the selected command.
    pub version: Option<String>,
    /// Human-readable reason when unavailable.
    pub reason: Option<String>,
}

/// Axiom audit result for one named declaration.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct LeanDeclarationResult {
    /// Declaration name.
    pub name: String,
    /// Axioms reported by `#print axioms`.
    pub axioms: Vec<String>,
    /// Whether a `#print axioms` report was found.
    pub axioms_reported: bool,
    /// Whether all reported axioms are approved and non-forbidden.
    pub axioms_ok: bool,
}

/// Result of checking one Lean source file.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct LeanCheckResult {
    /// Backend identifier (`lean`).
    pub backend: String,
    /// Mode (`lean` or `lake env lean`).
    pub mode: String,
    /// Exact argument vector used.
    pub command: Vec<String>,
    /// Process exit code when it exited normally.
    pub exit_code: Option<i32>,
    /// Whether the process timed out and was killed.
    pub timed_out: bool,
    /// True only when every fail-closed gate passed.
    pub qed: bool,
    /// `qed`, `failed` or `timeout`.
    pub status: String,
    /// Per-declaration axiom results.
    pub declarations: Vec<LeanDeclarationResult>,
    /// Effective approved axiom whitelist.
    pub approved_axioms: Vec<String>,
    /// Union of unapproved or forbidden axioms observed.
    pub unapproved_axioms: Vec<String>,
    /// Sorry/admit findings from source scan, warnings and axiom reports.
    pub sorries: Vec<String>,
    /// Compiler error diagnostics.
    pub errors: Vec<String>,
    /// Compiler warning diagnostics.
    pub warnings: Vec<String>,
    /// Bounded stdout.
    pub raw_stdout: String,
    /// Bounded stderr.
    pub raw_stderr: String,
    /// Why QED was rejected, if it was.
    pub reason: Option<String>,
    /// Wall-clock milliseconds.
    pub duration_ms: u64,
    /// Whether output capture was truncated.
    pub truncated: bool,
    /// SHA-256 of the original source.
    pub source_sha256: String,
    /// SHA-256 of command, source, stdout and stderr.
    pub transcript_sha256: String,
}

/// Options for a Lean check.
#[derive(Debug, Clone, Default)]
pub struct LeanCheckOptions {
    /// Timeout in milliseconds (clamped to documented bounds).
    pub timeout_ms: Option<u64>,
    /// Additional axioms to approve. `sorryAx` and `admit` are always rejected.
    pub approved_axioms: Option<Vec<String>>,
}

/// One Lean goal state.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct LeanGoal {
    /// Optional case label.
    pub case_name: Option<String>,
    /// Hypothesis lines.
    pub hypotheses: Vec<String>,
    /// Goal target text.
    pub target: String,
}

/// Result of inspecting goal states.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct GoalInspectionResult {
    /// Backend identifier.
    pub backend: String,
    /// Execution mode.
    pub mode: String,
    /// Exact command vector.
    pub command: Vec<String>,
    /// Exit code.
    pub exit_code: Option<i32>,
    /// Timeout flag.
    pub timed_out: bool,
    /// Parsed goal states.
    pub goals: Vec<LeanGoal>,
    /// Error diagnostics.
    pub errors: Vec<String>,
    /// Warning diagnostics.
    pub warnings: Vec<String>,
    /// Bounded stdout.
    pub raw_stdout: String,
    /// Bounded stderr.
    pub raw_stderr: String,
    /// Wall-clock milliseconds.
    pub duration_ms: u64,
    /// Whether output capture was truncated.
    pub truncated: bool,
    /// SHA-256 of source plus outputs.
    pub transcript_sha256: String,
    /// Additional context.
    pub note: Option<String>,
}

/// Lean 4 verification backend.
#[derive(Debug, Clone, Default)]
pub struct LeanBackend {
    config: LeanConfig,
}

impl LeanBackend {
    /// Build from an explicit config.
    #[must_use]
    pub fn new(config: LeanConfig) -> Self {
        Self { config }
    }

    /// Build from environment and `PATH`.
    #[must_use]
    pub fn from_env() -> Self {
        Self::new(LeanConfig::from_env())
    }

    /// Build for a workspace root, preferring Lake when a Lakefile exists.
    #[must_use]
    pub fn for_workspace(root: &Path) -> Self {
        Self::new(LeanConfig::for_workspace(root))
    }

    /// Borrow the configuration.
    #[must_use]
    pub fn config(&self) -> &LeanConfig {
        &self.config
    }

    fn version_command(&self) -> Option<(PathBuf, Vec<String>, Option<PathBuf>)> {
        if self.config.use_lake() {
            Some((
                self.config.lake_bin.clone()?,
                vec!["--version".to_string()],
                self.config.project_dir.clone(),
            ))
        } else {
            Some((
                self.config.lean_bin.clone()?,
                vec!["--version".to_string()],
                None,
            ))
        }
    }

    /// Probe availability and version. Never fabricates success.
    #[must_use]
    pub fn availability(&self) -> LeanAvailability {
        let mode = self.config.mode().to_string();
        let base = LeanAvailability {
            available: false,
            backend: LEAN_BACKEND.to_string(),
            mode,
            lean_bin: self
                .config
                .lean_bin
                .as_ref()
                .map(|path| path.to_string_lossy().into_owned()),
            lake_bin: self
                .config
                .lake_bin
                .as_ref()
                .map(|path| path.to_string_lossy().into_owned()),
            project_dir: self
                .config
                .project_dir
                .as_ref()
                .map(|path| path.to_string_lossy().into_owned()),
            version: None,
            reason: None,
        };
        if self.config.use_lake()
            && !self
                .config
                .project_dir
                .as_ref()
                .is_some_and(|dir| dir.is_dir())
        {
            return LeanAvailability {
                reason: Some("FMATH_LEAN_PROJECT is not a directory".to_string()),
                ..base
            };
        }
        let Some((program, args, cwd)) = self.version_command() else {
            return LeanAvailability {
                reason: Some("neither lean nor lake was found".to_string()),
                ..base
            };
        };
        let spec = RunSpec {
            program,
            args,
            cwd,
            env: vec![],
            stdin_data: None,
            timeout_ms: 5_000,
            max_output_bytes: 256 * 1024,
        };
        match run_bounded(&spec) {
            Ok(output) if output.exit_code == Some(0) && !output.timed_out => {
                let version = [output.stdout.trim(), output.stderr.trim()]
                    .into_iter()
                    .find(|text| !text.is_empty())
                    .map(|text| text.lines().next().unwrap_or(text).trim().to_string());
                LeanAvailability {
                    available: true,
                    version,
                    ..base
                }
            }
            Ok(output) if output.timed_out => LeanAvailability {
                reason: Some("version probe timed out".to_string()),
                ..base
            },
            Ok(output) => LeanAvailability {
                reason: Some(format!(
                    "version probe exited with {:?}: {}",
                    output.exit_code,
                    one_line(&output.stderr)
                )),
                ..base
            },
            Err(error) => LeanAvailability {
                reason: Some(error.to_string()),
                ..base
            },
        }
    }

    fn require_command(&self) -> Result<(PathBuf, Vec<String>, Option<PathBuf>), FmathError> {
        if self.config.use_lake() {
            let lake =
                self.config
                    .lake_bin
                    .clone()
                    .ok_or_else(|| FmathError::BackendUnavailable {
                        backend: LEAN_BACKEND.to_string(),
                        reason: "lake binary is not configured".to_string(),
                    })?;
            let project =
                self.config
                    .project_dir
                    .clone()
                    .ok_or_else(|| FmathError::BackendUnavailable {
                        backend: LEAN_BACKEND.to_string(),
                        reason: "Lean project directory is not configured".to_string(),
                    })?;
            if !project.is_dir() {
                return Err(FmathError::BackendUnavailable {
                    backend: LEAN_BACKEND.to_string(),
                    reason: format!(
                        "Lean project directory does not exist: {}",
                        project.display()
                    ),
                });
            }
            if !lake.is_file() {
                return Err(FmathError::BackendUnavailable {
                    backend: LEAN_BACKEND.to_string(),
                    reason: format!("lake binary does not exist: {}", lake.display()),
                });
            }
            return Ok((
                lake,
                vec!["env".to_string(), "lean".to_string()],
                Some(project),
            ));
        }
        let lean = self
            .config
            .lean_bin
            .clone()
            .ok_or_else(|| FmathError::BackendUnavailable {
                backend: LEAN_BACKEND.to_string(),
                reason: "lean binary was not found on PATH and FMATH_LEAN_BIN is unset".to_string(),
            })?;
        if !lean.is_file() {
            return Err(FmathError::BackendUnavailable {
                backend: LEAN_BACKEND.to_string(),
                reason: format!("lean binary does not exist: {}", lean.display()),
            });
        }
        Ok((lean, Vec::new(), None))
    }

    /// Check a Lean proof source under the fail-closed QED gate.
    ///
    /// # Errors
    ///
    /// Returns [`FmathError::BackendUnavailable`] when Lean/Lake is missing,
    /// [`FmathError::LimitExceeded`] for oversized input and
    /// [`FmathError::Validation`] for empty input.
    pub fn check_proof(
        &self,
        source: &str,
        options: &LeanCheckOptions,
    ) -> Result<LeanCheckResult, FmathError> {
        if source.trim().is_empty() {
            return Err(FmathError::Validation(
                "Lean proof source is empty".to_string(),
            ));
        }
        if source.len() > MAX_LEAN_SOURCE_BYTES {
            return Err(FmathError::LimitExceeded(format!(
                "Lean source exceeds {MAX_LEAN_SOURCE_BYTES} bytes"
            )));
        }
        let (program, mut args, cwd) = self.require_command()?;
        let timeout_ms = options
            .timeout_ms
            .unwrap_or(DEFAULT_LEAN_TIMEOUT_MS)
            .clamp(100, MAX_LEAN_TIMEOUT_MS);
        let stripped = strip_lean_comments_and_strings(source);
        let declarations = extract_declarations(&stripped)?;
        let mut sorries = Vec::new();
        if contains_identifier(&stripped, "sorry") {
            sorries.push("source contains `sorry`".to_string());
        }
        if contains_identifier(&stripped, "admit") {
            sorries.push("source contains `admit`".to_string());
        }
        let forbidden = find_forbidden_lean_constructs(&stripped);
        if !forbidden.is_empty() {
            return Err(FmathError::Validation(format!(
                "Lean source uses forbidden compile-time construct(s): {}; remove them before verification",
                forbidden.join(", ")
            )));
        }
        let approved_axioms = effective_approved_axioms(options.approved_axioms.as_deref());

        let mut audited_source = source.to_string();
        if !audited_source.ends_with('\n') {
            audited_source.push('\n');
        }
        if !declarations.is_empty() {
            audited_source.push_str("\n-- fmath axiom audit (generated)\n");
            for declaration in &declarations {
                audited_source.push_str("#print axioms ");
                audited_source.push_str(declaration);
                audited_source.push('\n');
            }
        }
        let mut temp = tempfile::Builder::new()
            .prefix("fmath-lean-")
            .suffix(".lean")
            .tempfile()
            .map_err(|error| FmathError::Io(error.to_string()))?;
        std::io::Write::write_all(&mut temp, audited_source.as_bytes())
            .map_err(|error| FmathError::Io(error.to_string()))?;
        let path = temp.path().to_path_buf();
        args.push(path.to_string_lossy().into_owned());
        let spec = RunSpec {
            program: program.clone(),
            args: args.clone(),
            cwd: cwd.clone(),
            env: vec![],
            stdin_data: None,
            timeout_ms,
            max_output_bytes: MAX_LEAN_OUTPUT_BYTES,
        };
        let output = match run_bounded(&spec) {
            Ok(output) => output,
            Err(FmathError::Spawn { message, .. }) => {
                return Err(FmathError::BackendUnavailable {
                    backend: LEAN_BACKEND.to_string(),
                    reason: format!("could not start {}: {message}", program.display()),
                });
            }
            Err(error) => return Err(error),
        };
        drop(temp);
        let combined = format!("{}\n{}", output.stdout, output.stderr);
        let mut errors = Vec::new();
        let mut warnings = Vec::new();
        for line in combined.lines() {
            let trimmed = line.trim();
            if trimmed.contains("error:") || trimmed.contains("error(") {
                push_unique(&mut errors, trimmed.to_string());
            }
            if trimmed.contains("warning:") {
                push_unique(&mut warnings, trimmed.to_string());
                if trimmed.contains("uses 'sorry'") || trimmed.contains("uses `sorry`") {
                    push_unique(&mut sorries, "declaration uses 'sorry'".to_string());
                }
            }
        }
        let mut command = vec![program.to_string_lossy().into_owned()];
        command.extend(args.iter().cloned());

        let reports = parse_axiom_reports(&combined);
        let mut declaration_results = Vec::with_capacity(declarations.len());
        let mut unapproved_axioms = Vec::new();
        for declaration in &declarations {
            match reports.get(declaration) {
                Some(Some(axioms)) => {
                    let mut axioms_ok = true;
                    for axiom in axioms {
                        let forbidden = FORBIDDEN_AXIOMS.contains(&axiom.as_str());
                        if forbidden || !approved_axioms.contains(axiom) {
                            axioms_ok = false;
                            push_unique(&mut unapproved_axioms, axiom.clone());
                        }
                        if axiom == "sorryAx" {
                            push_unique(
                                &mut sorries,
                                format!("axiom sorryAx used by `{declaration}`"),
                            );
                        }
                    }
                    declaration_results.push(LeanDeclarationResult {
                        name: declaration.clone(),
                        axioms: axioms.clone(),
                        axioms_reported: true,
                        axioms_ok,
                    });
                }
                Some(None) => declaration_results.push(LeanDeclarationResult {
                    name: declaration.clone(),
                    axioms: Vec::new(),
                    axioms_reported: true,
                    axioms_ok: true,
                }),
                None => declaration_results.push(LeanDeclarationResult {
                    name: declaration.clone(),
                    axioms: Vec::new(),
                    axioms_reported: false,
                    axioms_ok: false,
                }),
            }
        }
        if output.exit_code != Some(0)
            && !output.timed_out
            && errors.is_empty()
            && !output.truncated
        {
            errors.push(format!("Lean exited with code {:?}", output.exit_code));
        }
        let declarations_ok = !declaration_results.is_empty()
            && declaration_results
                .iter()
                .all(|declaration| declaration.axioms_reported && declaration.axioms_ok);
        let qed = !output.timed_out
            && !output.truncated
            && output.exit_code == Some(0)
            && errors.is_empty()
            && sorries.is_empty()
            && unapproved_axioms.is_empty()
            && declarations_ok;
        let status = if output.timed_out {
            "timeout"
        } else if qed {
            "qed"
        } else {
            "failed"
        };
        let reason = if qed {
            None
        } else if output.timed_out {
            Some(format!("Lean timed out after {timeout_ms} ms"))
        } else if let Some(first) = errors.first() {
            Some(first.clone())
        } else if let Some(first) = sorries.first() {
            Some(first.clone())
        } else if let Some(first) = unapproved_axioms.first() {
            Some(format!("unapproved axiom `{first}`"))
        } else if declaration_results.is_empty() {
            Some(
                "no named theorem or lemma declaration; example-only proofs are not accepted for QED"
                    .to_string(),
            )
        } else if declaration_results
            .iter()
            .any(|declaration| !declaration.axioms_reported)
        {
            Some("missing #print axioms report for at least one declaration".to_string())
        } else if output.truncated {
            Some("Lean output was truncated before the gate could complete".to_string())
        } else {
            Some("Lean did not satisfy the fail-closed QED gate".to_string())
        };
        let transcript_material = format!(
            "{}\0{}\0{}\0{}",
            command.join("\u{1f}"),
            source,
            output.stdout,
            output.stderr
        );
        let result = LeanCheckResult {
            backend: LEAN_BACKEND.to_string(),
            mode: self.config.mode().to_string(),
            command,
            exit_code: output.exit_code,
            timed_out: output.timed_out,
            qed,
            status: status.to_string(),
            declarations: declaration_results,
            approved_axioms,
            unapproved_axioms,
            sorries,
            errors,
            warnings,
            raw_stdout: output.stdout,
            raw_stderr: output.stderr,
            reason,
            duration_ms: output.duration_ms,
            truncated: output.truncated,
            source_sha256: sha256_hex(source.as_bytes()),
            transcript_sha256: sha256_hex(transcript_material.as_bytes()),
        };
        Ok(result)
    }

    /// Run Lean on a snippet and parse goal states from diagnostics/trace output.
    ///
    /// # Errors
    ///
    /// Returns backend-unavailable, validation or limit errors.
    pub fn inspect_goals(
        &self,
        source: &str,
        timeout_ms: Option<u64>,
    ) -> Result<GoalInspectionResult, FmathError> {
        if source.trim().is_empty() {
            return Err(FmathError::Validation(
                "Lean goal source is empty".to_string(),
            ));
        }
        if source.len() > MAX_LEAN_SOURCE_BYTES {
            return Err(FmathError::LimitExceeded(format!(
                "Lean source exceeds {MAX_LEAN_SOURCE_BYTES} bytes"
            )));
        }
        let (program, mut args, cwd) = self.require_command()?;
        let stripped = strip_lean_comments_and_strings(source);
        let forbidden = find_forbidden_lean_constructs(&stripped);
        if !forbidden.is_empty() {
            return Err(FmathError::Validation(format!(
                "Lean source uses forbidden compile-time construct(s): {}; remove them before goal inspection",
                forbidden.join(", ")
            )));
        }
        let timeout_ms = timeout_ms
            .unwrap_or(DEFAULT_LEAN_TIMEOUT_MS)
            .clamp(100, MAX_LEAN_TIMEOUT_MS);
        let mut temp = tempfile::Builder::new()
            .prefix("fmath-goals-")
            .suffix(".lean")
            .tempfile()
            .map_err(|error| FmathError::Io(error.to_string()))?;
        std::io::Write::write_all(&mut temp, source.as_bytes())
            .map_err(|error| FmathError::Io(error.to_string()))?;
        let path = temp.path().to_path_buf();
        args.push(path.to_string_lossy().into_owned());
        let spec = RunSpec {
            program: program.clone(),
            args: args.clone(),
            cwd,
            env: vec![],
            stdin_data: None,
            timeout_ms,
            max_output_bytes: MAX_LEAN_OUTPUT_BYTES,
        };
        let output = match run_bounded(&spec) {
            Ok(output) => output,
            Err(FmathError::Spawn { message, .. }) => {
                return Err(FmathError::BackendUnavailable {
                    backend: LEAN_BACKEND.to_string(),
                    reason: format!("could not start {}: {message}", program.display()),
                });
            }
            Err(error) => return Err(error),
        };
        drop(temp);
        let combined = format!("{}\n{}", output.stdout, output.stderr);
        let mut errors = Vec::new();
        let mut warnings = Vec::new();
        for line in combined.lines() {
            let trimmed = line.trim();
            if trimmed.contains("error:") || trimmed.contains("error(") {
                push_unique(&mut errors, trimmed.to_string());
            }
            if trimmed.contains("warning:") {
                push_unique(&mut warnings, trimmed.to_string());
            }
        }
        let goals = parse_goals(&combined);
        let note = if output.timed_out {
            Some(format!("Lean timed out after {timeout_ms} ms"))
        } else if goals.is_empty() {
            Some(
                "no goal states found; add an unfinished `by` block or a `trace_state` tactic"
                    .to_string(),
            )
        } else {
            None
        };
        let mut command = vec![program.to_string_lossy().into_owned()];
        command.extend(args.iter().cloned());
        let transcript_material = format!(
            "{}\0{}\0{}\0{}",
            command.join("\u{1f}"),
            source,
            output.stdout,
            output.stderr
        );
        Ok(GoalInspectionResult {
            backend: LEAN_BACKEND.to_string(),
            mode: self.config.mode().to_string(),
            command,
            exit_code: output.exit_code,
            timed_out: output.timed_out,
            goals,
            errors,
            warnings,
            raw_stdout: output.stdout,
            raw_stderr: output.stderr,
            duration_ms: output.duration_ms,
            truncated: output.truncated,
            transcript_sha256: sha256_hex(transcript_material.as_bytes()),
            note,
        })
    }
}

fn one_line(text: &str) -> String {
    text.lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .take(3)
        .collect::<Vec<_>>()
        .join(" | ")
}

fn push_unique(list: &mut Vec<String>, value: String) {
    if !list.contains(&value) {
        list.push(value);
    }
}

fn effective_approved_axioms(extra: Option<&[String]>) -> Vec<String> {
    let mut approved = BTreeSet::new();
    for axiom in DEFAULT_APPROVED_AXIOMS {
        approved.insert((*axiom).to_string());
    }
    if let Some(extra) = extra {
        for axiom in extra {
            let trimmed = axiom.trim();
            if !trimmed.is_empty() && !FORBIDDEN_AXIOMS.contains(&trimmed) {
                approved.insert(trimmed.to_string());
            }
        }
    }
    approved.into_iter().collect()
}

/// Strip Lean comments and string literals while preserving separators.
fn strip_lean_comments_and_strings(source: &str) -> String {
    let chars: Vec<char> = source.chars().collect();
    let mut out = String::with_capacity(source.len());
    let mut index = 0usize;
    let mut block_depth = 0usize;
    let mut in_line = false;
    let mut in_string = false;
    while index < chars.len() {
        let ch = chars[index];
        let next = chars.get(index + 1).copied();
        if in_line {
            if ch == '\n' {
                in_line = false;
                out.push('\n');
            } else {
                out.push(' ');
            }
            index += 1;
            continue;
        }
        if block_depth > 0 {
            if ch == '/' && next == Some('-') {
                block_depth += 1;
                out.push(' ');
                out.push(' ');
                index += 2;
            } else if ch == '-' && next == Some('/') {
                block_depth -= 1;
                out.push(' ');
                out.push(' ');
                index += 2;
            } else {
                out.push(if ch == '\n' { '\n' } else { ' ' });
                index += 1;
            }
            continue;
        }
        if in_string {
            if ch == '\\' && next.is_some() {
                out.push(' ');
                out.push(' ');
                index += 2;
            } else if ch == '"' {
                in_string = false;
                out.push(' ');
                index += 1;
            } else {
                out.push(if ch == '\n' { '\n' } else { ' ' });
                index += 1;
            }
            continue;
        }
        if ch == '-' && next == Some('-') {
            in_line = true;
            out.push(' ');
            out.push(' ');
            index += 2;
        } else if ch == '/' && next == Some('-') {
            block_depth = 1;
            out.push(' ');
            out.push(' ');
            index += 2;
        } else if ch == '"' {
            in_string = true;
            out.push(' ');
            index += 1;
        } else {
            out.push(ch);
            index += 1;
        }
    }
    out
}

fn is_ident_char(ch: char) -> bool {
    ch.is_alphanumeric() || ch == '_' || ch == '\''
}

fn find_forbidden_lean_constructs(code: &str) -> Vec<String> {
    FORBIDDEN_LEAN_CONSTRUCTS
        .iter()
        .filter(|construct| contains_identifier(code, construct))
        .map(|construct| (*construct).to_string())
        .collect()
}

fn contains_identifier(code: &str, needle: &str) -> bool {
    let chars: Vec<char> = code.chars().collect();
    let needle_chars: Vec<char> = needle.chars().collect();
    if needle_chars.is_empty() || needle_chars.len() > chars.len() {
        return false;
    }
    for start in 0..=chars.len() - needle_chars.len() {
        if chars[start..start + needle_chars.len()] != needle_chars[..] {
            continue;
        }
        let before_ok = start == 0 || !is_ident_char(chars[start - 1]);
        let after_index = start + needle_chars.len();
        let after_ok = after_index == chars.len() || !is_ident_char(chars[after_index]);
        if before_ok && after_ok {
            return true;
        }
    }
    false
}

fn keyword_at(chars: &[char], start: usize, keyword: &str) -> bool {
    let keyword_chars: Vec<char> = keyword.chars().collect();
    if start + keyword_chars.len() > chars.len() {
        return false;
    }
    if chars[start..start + keyword_chars.len()] != keyword_chars[..] {
        return false;
    }
    let before_ok = start == 0 || !is_ident_char(chars[start - 1]);
    let after = start + keyword_chars.len();
    let after_ok = after == chars.len() || !is_ident_char(chars[after]);
    before_ok && after_ok
}

fn extract_declarations(code: &str) -> Result<Vec<String>, FmathError> {
    let chars: Vec<char> = code.chars().collect();
    let mut names = Vec::new();
    let mut index = 0usize;
    while index < chars.len() {
        let is_theorem = keyword_at(&chars, index, "theorem");
        let is_lemma = !is_theorem && keyword_at(&chars, index, "lemma");
        if !is_theorem && !is_lemma {
            index += 1;
            continue;
        }
        let keyword_len = if is_theorem { 7 } else { 5 };
        let mut cursor = index + keyword_len;
        while cursor < chars.len() && chars[cursor].is_whitespace() {
            cursor += 1;
        }
        if cursor >= chars.len() {
            break;
        }
        if matches!(chars[cursor], ':' | '(' | '{' | '[' | '⦃' | '‖') {
            index = cursor;
            continue;
        }
        let mut name = String::new();
        if chars[cursor] == '«' {
            while cursor < chars.len() {
                name.push(chars[cursor]);
                let closed = chars[cursor] == '»' && name.len() > 1;
                cursor += 1;
                if closed {
                    break;
                }
            }
        } else {
            while cursor < chars.len() && (is_ident_char(chars[cursor]) || chars[cursor] == '.') {
                name.push(chars[cursor]);
                cursor += 1;
            }
        }
        let trimmed = name.trim_end_matches('.').to_string();
        if !trimmed.is_empty() && trimmed != "_" {
            if names.len() >= 64 {
                return Err(FmathError::LimitExceeded(
                    "Lean source declares more than 64 auditable theorems/lemmas".to_string(),
                ));
            }
            if !names.contains(&trimmed) {
                names.push(trimmed);
            }
        }
        index = cursor.max(index + 1);
    }
    Ok(names)
}

fn parse_axiom_reports(output: &str) -> BTreeMap<String, Option<Vec<String>>> {
    let lines: Vec<&str> = output.lines().map(str::trim).collect();
    let mut reports = BTreeMap::new();
    let mut index = 0usize;
    while index < lines.len() {
        let line = lines[index];
        if let Some(position) = line.find(" depends on axioms: [") {
            let name = line[..position]
                .trim()
                .trim_matches('\'')
                .trim()
                .to_string();
            let mut rest = line[position + " depends on axioms: [".len()..].to_string();
            while !rest.contains(']') && index + 1 < lines.len() {
                index += 1;
                rest.push(' ');
                rest.push_str(lines[index]);
            }
            let list = rest.split(']').next().unwrap_or(&rest);
            let axioms: Vec<String> = list
                .split(',')
                .map(str::trim)
                .filter(|item| !item.is_empty())
                .map(ToString::to_string)
                .collect();
            if !name.is_empty() {
                reports.insert(name, Some(axioms));
            }
        } else if let Some(position) = line.find(" does not depend on any axioms") {
            let name = line[..position]
                .trim()
                .trim_matches('\'')
                .trim()
                .to_string();
            if !name.is_empty() {
                reports.insert(name, None);
            }
        }
        index += 1;
    }
    reports
}

fn parse_goals(output: &str) -> Vec<LeanGoal> {
    let mut goals: Vec<LeanGoal> = Vec::new();
    let mut pending: Vec<String> = Vec::new();
    let mut case_name: Option<String> = None;
    let mut continuation: Option<usize> = None;
    for raw_line in output.lines() {
        let trimmed = raw_line.trim();
        if let Some(marker) = raw_line.find('⊢') {
            let target = raw_line[marker + '⊢'.len_utf8()..].trim().to_string();
            let hypotheses: Vec<String> = pending
                .drain(..)
                .filter(|line| {
                    let line = line.trim();
                    !line.is_empty()
                        && line != "unsolved goals"
                        && !line.starts_with("case ")
                        && !line.contains("error:")
                        && !line.contains("warning:")
                        && !line.contains("info:")
                        && !line.starts_with("unsolved goals")
                })
                .collect();
            goals.push(LeanGoal {
                case_name: case_name.take(),
                hypotheses,
                target,
            });
            continuation = Some(goals.len() - 1);
            continue;
        }
        if trimmed.is_empty() {
            pending.clear();
            continuation = None;
            continue;
        }
        if let Some(index) = continuation {
            if raw_line.starts_with(' ') || raw_line.starts_with('\t') {
                let extra = trimmed.to_string();
                if !extra.is_empty() {
                    if !goals[index].target.is_empty() {
                        goals[index].target.push(' ');
                    }
                    goals[index].target.push_str(&extra);
                }
                continue;
            }
            continuation = None;
        }
        if trimmed == "unsolved goals" || trimmed.starts_with("unsolved goals") {
            pending.clear();
            continue;
        }
        if let Some(rest) = trimmed.strip_prefix("case ") {
            case_name = Some(rest.trim().to_string());
            pending.clear();
            continue;
        }
        pending.push(raw_line.to_string());
    }
    goals
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(unix)]
    fn write_script(dir: &Path, name: &str, body: &str) -> PathBuf {
        use std::os::unix::fs::PermissionsExt;
        let path = dir.join(name);
        std::fs::write(&path, body).expect("write script");
        let mut permissions = std::fs::metadata(&path).expect("metadata").permissions();
        permissions.set_mode(0o755);
        std::fs::set_permissions(&path, permissions).expect("chmod");
        path
    }

    #[cfg(unix)]
    fn mock_lean(dir: &Path) -> PathBuf {
        write_script(
            dir,
            "mock-lean",
            r#"#!/bin/sh
if [ "$1" = "--version" ]; then
  echo "Lean (version 4.21.0, mock)"
  exit 0
fi
file="$1"
if grep -q "mock-error" "$file"; then
  echo "$file:1:0: error: type mismatch" >&2
  exit 1
fi
if grep -q "mock-sleep" "$file"; then
  exec sleep 5
fi
if grep -q "mock-sorry" "$file"; then
  echo "$file:2:0: warning: declaration uses 'sorry'" >&2
  echo "'demo' depends on axioms: [sorryAx]" >&2
  exit 0
fi
if grep -q "mock-axiom" "$file"; then
  echo "'demo' depends on axioms: [propext, MyAxiom]"
  exit 0
fi
if grep -q "mock-no-axioms" "$file"; then
  echo "'demo' does not depend on any axioms"
  exit 0
fi
if grep -q "mock-goals" "$file"; then
  echo "unsolved goals" >&2
  echo "case succ" >&2
  echo "x : Nat" >&2
  echo "h : x = 0" >&2
  echo "⊢ x + 1 = 1" >&2
  exit 1
fi
echo "'demo' depends on axioms: [propext, Classical.choice, Quot.sound]"
exit 0
"#,
        )
    }

    #[cfg(unix)]
    #[test]
    fn availability_and_qed_gate_are_honest() {
        let dir = tempfile::tempdir().expect("tempdir");
        let missing = LeanBackend::new(LeanConfig {
            lean_bin: Some(dir.path().join("missing-lean")),
            ..LeanConfig::default()
        });
        assert!(!missing.availability().available);

        let backend = LeanBackend::new(LeanConfig {
            lean_bin: Some(mock_lean(dir.path())),
            ..LeanConfig::default()
        });
        let availability = backend.availability();
        assert!(availability.available);
        assert_eq!(availability.mode, "lean");
        assert!(availability.version.expect("version").contains("mock"));

        let source = "-- mock-qed\ntheorem demo : 1 + 1 = 2 := by decide\n";
        let result = backend
            .check_proof(source, &LeanCheckOptions::default())
            .expect("check");
        assert!(result.qed, "reason: {:?}", result.reason);
        assert_eq!(result.status, "qed");
        assert_eq!(result.declarations.len(), 1);
        assert_eq!(result.declarations[0].name, "demo");
        assert_eq!(result.declarations[0].axioms.len(), 3);
        assert!(
            result.raw_stdout.contains("#print") || result.raw_stdout.contains("depends on axioms")
        );
    }

    #[cfg(unix)]
    #[test]
    fn sorry_admit_axams_errors_and_anonymous_examples_fail_closed() {
        let dir = tempfile::tempdir().expect("tempdir");
        let backend = LeanBackend::new(LeanConfig {
            lean_bin: Some(mock_lean(dir.path())),
            ..LeanConfig::default()
        });
        let options = LeanCheckOptions::default();
        let sorry = backend
            .check_proof("-- mock-sorry\ntheorem demo : True := by sorry\n", &options)
            .expect("check");
        assert!(!sorry.qed);
        assert!(!sorry.sorries.is_empty());
        assert!(sorry.unapproved_axioms.contains(&"sorryAx".to_string()));

        let admit = backend
            .check_proof("theorem demo : True := by admit\n", &options)
            .expect("check");
        assert!(!admit.qed);
        assert!(admit.sorries.iter().any(|item| item.contains("admit")));

        let custom = backend
            .check_proof("-- mock-axiom\ntheorem demo : True := trivial\n", &options)
            .expect("check");
        assert!(!custom.qed);
        assert_eq!(custom.unapproved_axioms, ["MyAxiom"]);
        let approved = backend
            .check_proof(
                "-- mock-axiom\ntheorem demo : True := trivial\n",
                &LeanCheckOptions {
                    approved_axioms: Some(vec!["MyAxiom".to_string()]),
                    ..LeanCheckOptions::default()
                },
            )
            .expect("check");
        assert!(approved.qed);

        let forbidden_approval = backend
            .check_proof(
                "-- mock-sorry\ntheorem demo : True := by sorry\n",
                &LeanCheckOptions {
                    approved_axioms: Some(vec!["sorryAx".to_string()]),
                    ..LeanCheckOptions::default()
                },
            )
            .expect("check");
        assert!(!forbidden_approval.qed);

        let no_axioms = backend
            .check_proof(
                "-- mock-no-axioms\ntheorem demo : True := trivial\n",
                &options,
            )
            .expect("check");
        assert!(no_axioms.qed);

        let error = backend
            .check_proof("-- mock-error\ntheorem demo : True := trivial\n", &options)
            .expect("check");
        assert!(!error.qed);
        assert!(!error.errors.is_empty());

        let example_only = backend
            .check_proof("example : True := trivial\n", &options)
            .expect("check");
        assert!(!example_only.qed);
        assert!(
            example_only
                .reason
                .expect("reason")
                .contains("named theorem")
        );

        // Compile-time code execution constructs are rejected before Lean runs.
        for forbidden in [
            "#eval 1 + 1",
            "unsafe def x := 1",
            "macro \"m\" : term => `(1)",
        ] {
            let error = backend
                .check_proof(
                    &format!("-- mock-qed\n{forbidden}\ntheorem demo : True := trivial\n"),
                    &options,
                )
                .expect_err("forbidden construct");
            assert!(matches!(error, FmathError::Validation(_)));
        }
        let with_option = backend
            .check_proof(
                "set_option maxHeartbeats 100000\n-- mock-qed\ntheorem demo : True := trivial\n",
                &options,
            )
            .expect("set_option must remain allowed");
        assert!(with_option.qed);
    }

    #[cfg(unix)]
    #[test]
    fn lake_mode_timeout_and_goal_inspection_work() {
        let dir = tempfile::tempdir().expect("tempdir");
        let project = dir.path().join("project");
        std::fs::create_dir_all(&project).expect("project dir");
        std::fs::write(project.join("lakefile.lean"), "-- mock lake project").expect("lakefile");
        let lake = write_script(
            dir.path(),
            "mock-lake",
            r#"#!/bin/sh
if [ "$1" = "--version" ]; then
  echo "Lake version 4.21.0 (mock)"
  exit 0
fi
if [ "$1" = "env" ] && [ "$2" = "lean" ]; then
  file="$3"
  if grep -q "mock-goals" "$file"; then
    echo "unsolved goals" >&2
    echo "case succ" >&2
    echo "x : Nat" >&2
    echo "h : x = 0" >&2
    echo "⊢ x + 1 = 1" >&2
    exit 1
  fi
  echo "'demo' depends on axioms: [propext]"
  exit 0
fi
exit 2
"#,
        );
        let backend = LeanBackend::new(LeanConfig {
            lean_bin: None,
            lake_bin: Some(lake),
            project_dir: Some(project),
        });
        let availability = backend.availability();
        assert!(availability.available);
        assert_eq!(availability.mode, "lake env lean");
        let result = backend
            .check_proof(
                "theorem demo : True := trivial\n",
                &LeanCheckOptions::default(),
            )
            .expect("check");
        assert!(result.qed);
        assert_eq!(result.mode, "lake env lean");
        assert_eq!(&result.command[1..3], ["env", "lean"]);

        let source = "theorem demo : x + 1 = 1 := by\n  -- mock-goals\n  trace_state\n  sorry\n";
        // The source contains sorry, but inspect_goals does not apply the QED gate.
        let goals = backend.inspect_goals(source, Some(5_000)).expect("goals");
        assert_eq!(goals.goals.len(), 1);
        assert_eq!(goals.goals[0].case_name.as_deref(), Some("succ"));
        assert_eq!(goals.goals[0].hypotheses, ["x : Nat", "h : x = 0"]);
        assert_eq!(goals.goals[0].target, "x + 1 = 1");

        let direct = LeanBackend::new(LeanConfig {
            lean_bin: Some(mock_lean(dir.path())),
            ..LeanConfig::default()
        });
        let timeout = direct
            .check_proof(
                "-- mock-sleep\ntheorem demo : True := trivial\n",
                &LeanCheckOptions {
                    timeout_ms: Some(100),
                    ..LeanCheckOptions::default()
                },
            )
            .expect("check");
        assert!(timeout.timed_out);
        assert!(!timeout.qed);
        assert_eq!(timeout.status, "timeout");
    }

    #[test]
    fn comment_stripping_and_declarations_are_lexical() {
        let source = r#"
-- theorem ignored : True
/- nested /- theorem alsoIgnored -/ still comment -/
def message := "theorem fake : True"
@[simp] theorem real_one (x : Nat) : x + 0 = x := by simp
private lemma real_two : True := trivial
example : True := trivial
"#;
        let stripped = strip_lean_comments_and_strings(source);
        assert!(contains_identifier(&stripped, "theorem"));
        assert!(!contains_identifier(&stripped, "sorry"));
        let names = extract_declarations(&stripped).expect("decls");
        assert_eq!(names, ["real_one", "real_two"]);
        assert!(contains_identifier("theorem x : True := by sorry", "sorry"));
        assert!(!contains_identifier(
            "theorem no_sorry : True := trivial",
            "sorry"
        ));
    }

    #[test]
    fn axiom_report_parser_handles_multiline_and_no_axioms() {
        let output = "'a' depends on axioms: [propext,\n Classical.choice]\n'b' does not depend on any axioms\n";
        let reports = parse_axiom_reports(output);
        assert_eq!(
            reports.get("a").cloned().flatten(),
            Some(vec!["propext".to_string(), "Classical.choice".to_string()])
        );
        assert_eq!(reports.get("b").cloned().flatten(), None);
        assert!(reports.contains_key("b"));
    }
}
