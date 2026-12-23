// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

//! Z3 / SMT-LIB2 backend with strict process limits and structured model output.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::error::FmathError;
use crate::run::{RunSpec, find_in_path, run_bounded};
use crate::sexpr::{SExpr, parse_all};

/// Backend identifier.
pub const SMT_BACKEND: &str = "z3";
/// Default solver timeout.
pub const DEFAULT_SMT_TIMEOUT_MS: u64 = 10_000;
/// Maximum accepted solver timeout.
pub const MAX_SMT_TIMEOUT_MS: u64 = 120_000;
/// Default memory cap in megabytes.
pub const DEFAULT_SMT_MEMORY_MB: u64 = 512;
/// Minimum memory cap in megabytes.
pub const MIN_SMT_MEMORY_MB: u64 = 16;
/// Maximum memory cap in megabytes.
pub const MAX_SMT_MEMORY_MB: u64 = 16_384;
/// Maximum SMT-LIB2 script size.
pub const MAX_SMT_SCRIPT_BYTES: usize = 512 * 1024;
/// Maximum captured bytes per output stream.
pub const MAX_SMT_OUTPUT_BYTES: usize = 1024 * 1024;

fn sha256_hex(bytes: &[u8]) -> String {
    let digest = Sha256::digest(bytes);
    let mut output = String::with_capacity(64);
    for byte in digest {
        use std::fmt::Write as _;
        let _ = write!(output, "{byte:02x}");
    }
    output
}

/// Configuration for locating Z3.
#[derive(Debug, Clone, Default)]
pub struct SmtConfig {
    /// Explicit `z3` executable.
    pub z3_bin: Option<PathBuf>,
}

impl SmtConfig {
    /// Detect Z3 from `FMATH_Z3_BIN` or `PATH`.
    #[must_use]
    pub fn from_env() -> Self {
        let explicit = std::env::var_os("FMATH_Z3_BIN")
            .filter(|value| !value.is_empty())
            .map(PathBuf::from);
        Self {
            z3_bin: explicit.or_else(|| find_in_path("z3")),
        }
    }
}

/// Availability report for Z3.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct SmtAvailability {
    /// Whether Z3 could be started.
    pub available: bool,
    /// Backend identifier.
    pub backend: String,
    /// Resolved binary path.
    pub z3_bin: Option<String>,
    /// Version line.
    pub version: Option<String>,
    /// Reason when unavailable.
    pub reason: Option<String>,
}

/// Options for one SMT check.
#[derive(Debug, Clone, Default)]
pub struct SmtCheckOptions {
    /// Timeout in milliseconds, clamped to 100..=120,000.
    pub timeout_ms: Option<u64>,
    /// Memory cap in megabytes, clamped to 16..=16,384.
    pub memory_mb: Option<u64>,
}

/// One parameter in an SMT function definition.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct SmtParam {
    /// Parameter name.
    pub name: String,
    /// SMT sort rendered as text.
    pub sort: String,
}

/// One `define-fun` entry from a Z3 model.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct SmtFunctionDef {
    /// Function or constant name.
    pub name: String,
    /// Parameter list.
    pub params: Vec<SmtParam>,
    /// Return sort rendered as text.
    pub return_sort: String,
    /// Body expression rendered as text.
    pub body: String,
}

/// Structured counterexample model extracted from Z3 output.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, Default)]
pub struct SmtModel {
    /// Zero-arity constants rendered as SMT-LIB expressions.
    pub bindings: BTreeMap<String, String>,
    /// All function definitions including constants.
    pub functions: Vec<SmtFunctionDef>,
}

/// Result of running an SMT-LIB2 script under Z3.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct SmtResult {
    /// Backend identifier.
    pub backend: String,
    /// Primary command vector.
    pub command: Vec<String>,
    /// Exit code when the solver exited normally.
    pub exit_code: Option<i32>,
    /// Timeout flag.
    pub timed_out: bool,
    /// Final status: `sat`, `unsat`, `unknown`, `timeout`, or `error`.
    pub status: String,
    /// All status atoms observed in output order.
    pub statuses: Vec<String>,
    /// True only for a clean single `unsat` result.
    pub qed: bool,
    /// Convenience flag for `status == "sat"`.
    pub sat: bool,
    /// Convenience flag for `status == "unsat"`.
    pub unsat: bool,
    /// Convenience flag for `status == "unknown"`.
    pub unknown: bool,
    /// Structured model when satisfiable.
    pub model: Option<SmtModel>,
    /// Solver error messages.
    pub errors: Vec<String>,
    /// Bounded stdout of the primary run.
    pub raw_output: String,
    /// Bounded stderr of the primary run.
    pub raw_stderr: String,
    /// Wall-clock milliseconds including an auto-model follow-up run.
    pub duration_ms: u64,
    /// Whether primary output capture was truncated.
    pub truncated: bool,
    /// Whether a second run appended `(get-model)`.
    pub auto_model_requested: bool,
    /// SHA-256 of the script sent to the solver.
    pub script_sha256: String,
    /// SHA-256 of command, script and outputs.
    pub transcript_sha256: String,
    /// Why the run was not QED, or model-extraction context.
    pub reason: Option<String>,
}

/// Z3 SMT-LIB2 backend.
#[derive(Debug, Clone, Default)]
pub struct Z3Backend {
    config: SmtConfig,
}

impl Z3Backend {
    /// Build from explicit config.
    #[must_use]
    pub fn new(config: SmtConfig) -> Self {
        Self { config }
    }

    /// Build from environment and `PATH`.
    #[must_use]
    pub fn from_env() -> Self {
        Self::new(SmtConfig::from_env())
    }

    /// Borrow the configuration.
    #[must_use]
    pub fn config(&self) -> &SmtConfig {
        &self.config
    }

    /// Probe availability and version.
    #[must_use]
    pub fn availability(&self) -> SmtAvailability {
        let base = SmtAvailability {
            available: false,
            backend: SMT_BACKEND.to_string(),
            z3_bin: self
                .config
                .z3_bin
                .as_ref()
                .map(|path| path.to_string_lossy().into_owned()),
            version: None,
            reason: None,
        };
        let Some(z3) = &self.config.z3_bin else {
            return SmtAvailability {
                reason: Some(
                    "z3 binary was not found on PATH and FMATH_Z3_BIN is unset".to_string(),
                ),
                ..base
            };
        };
        if !z3.is_file() {
            return SmtAvailability {
                reason: Some(format!("z3 binary does not exist: {}", z3.display())),
                ..base
            };
        }
        let spec = RunSpec {
            program: z3.clone(),
            args: vec!["--version".to_string()],
            cwd: None,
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
                SmtAvailability {
                    available: true,
                    version,
                    ..base
                }
            }
            Ok(output) if output.timed_out => SmtAvailability {
                reason: Some("version probe timed out".to_string()),
                ..base
            },
            Ok(output) => SmtAvailability {
                reason: Some(format!("version probe exited with {:?}", output.exit_code)),
                ..base
            },
            Err(error) => SmtAvailability {
                reason: Some(error.to_string()),
                ..base
            },
        }
    }

    fn require_z3(&self) -> Result<PathBuf, FmathError> {
        let z3 = self
            .config
            .z3_bin
            .clone()
            .ok_or_else(|| FmathError::BackendUnavailable {
                backend: SMT_BACKEND.to_string(),
                reason: "z3 binary was not found on PATH and FMATH_Z3_BIN is unset".to_string(),
            })?;
        if !z3.is_file() {
            return Err(FmathError::BackendUnavailable {
                backend: SMT_BACKEND.to_string(),
                reason: format!("z3 binary does not exist: {}", z3.display()),
            });
        }
        Ok(z3)
    }

    /// Run one SMT-LIB2 script under Z3.
    ///
    /// # Errors
    ///
    /// Returns backend-unavailable for a missing Z3 binary, validation errors
    /// for empty scripts and limit errors for oversized scripts.
    pub fn check_script(
        &self,
        script: &str,
        options: &SmtCheckOptions,
    ) -> Result<SmtResult, FmathError> {
        if script.trim().is_empty() {
            return Err(FmathError::Validation(
                "SMT-LIB2 script is empty".to_string(),
            ));
        }
        if script.len() > MAX_SMT_SCRIPT_BYTES {
            return Err(FmathError::LimitExceeded(format!(
                "SMT-LIB2 script exceeds {MAX_SMT_SCRIPT_BYTES} bytes"
            )));
        }
        let z3 = self.require_z3()?;
        let timeout_ms = options
            .timeout_ms
            .unwrap_or(DEFAULT_SMT_TIMEOUT_MS)
            .clamp(100, MAX_SMT_TIMEOUT_MS);
        let memory_mb = options
            .memory_mb
            .unwrap_or(DEFAULT_SMT_MEMORY_MB)
            .clamp(MIN_SMT_MEMORY_MB, MAX_SMT_MEMORY_MB);
        let parsed = parse_all(script).ok();
        if let Some(forms) = &parsed {
            for form in forms {
                if form.head() == Some("set-option")
                    && let SExpr::List(items) = form
                    && let Some(SExpr::Atom(option)) = items.get(1)
                    && matches!(
                        option.as_str(),
                        ":timeout" | ":memory_max_size" | ":memory_high_watermark"
                    )
                {
                    return Err(FmathError::Validation(format!(
                        "SMT-LIB2 script must not override resource option `{option}`; use timeout_ms and memory_mb instead"
                    )));
                }
            }
        }
        let has_get_model = parsed
            .as_ref()
            .is_some_and(|forms| forms.iter().any(|form| form.head() == Some("get-model")));
        let check_count = parsed.as_ref().map_or(0, |forms| {
            forms
                .iter()
                .filter(|form| form.head() == Some("check-sat"))
                .count()
        });
        let single_trailing_check = parsed.as_ref().is_some_and(|forms| {
            forms.len() >= 2
                && forms.last().and_then(SExpr::head) == Some("check-sat")
                && check_count == 1
        });
        let auto_model = !has_get_model && single_trailing_check;

        let primary = self.run_once(&z3, script, timeout_ms, memory_mb)?;
        let parsed_primary = parse_all(&primary.output.stdout).unwrap_or_default();
        let (statuses, mut errors) =
            parse_statuses_and_errors(&parsed_primary, &primary.output.stdout);
        let mut model = extract_model(&parsed_primary);
        let mut duration_ms = primary.output.duration_ms;
        let mut extra_output = String::new();
        let mut note: Option<String> = None;
        let mut auto_model_requested = false;

        let mut status = if primary.output.timed_out {
            "timeout".to_string()
        } else if parsed.is_none() {
            errors
                .push("SMT-LIB2 script could not be parsed as top-level S-expressions".to_string());
            "error".to_string()
        } else if check_count == 0 {
            note = Some("SMT-LIB2 script contains no top-level (check-sat) command".to_string());
            "error".to_string()
        } else if statuses.len() != check_count {
            errors.push(format!(
                "expected {check_count} check-sat status line(s) but parsed {}; output may contain echo spoofing or malformed lines",
                statuses.len()
            ));
            "error".to_string()
        } else if let Some(last) = statuses.last() {
            last.clone()
        } else {
            "error".to_string()
        };
        if primary.output.timed_out {
            note = Some(format!("Z3 timed out after {timeout_ms} ms"));
        }
        let mut truncated = primary.output.truncated;

        if status == "sat" && model.is_none() && auto_model && !primary.output.timed_out {
            auto_model_requested = true;
            let script_with_model = format!("{}\n(get-model)\n", script.trim_end());
            let follow_up = self.run_once(&z3, &script_with_model, timeout_ms, memory_mb)?;
            duration_ms = duration_ms.saturating_add(follow_up.output.duration_ms);
            truncated |= follow_up.output.truncated;
            extra_output = format!("{}\n{}", follow_up.output.stdout, follow_up.output.stderr);
            if follow_up.output.timed_out {
                note = Some(format!(
                    "Z3 produced sat but the automatic (get-model) follow-up timed out after {timeout_ms} ms"
                ));
            } else {
                let follow_forms = parse_all(&follow_up.output.stdout).unwrap_or_default();
                model = extract_model(&follow_forms);
                if model.is_none() {
                    note = Some(
                        "Z3 produced sat but no parseable (define-fun ...) model was returned"
                            .to_string(),
                    );
                }
            }
        } else if status == "sat" && model.is_none() {
            note = Some(
                "Z3 produced sat; add a trailing (check-sat) or explicit (get-model) to extract a model"
                    .to_string(),
            );
        }
        if let Some(first_error) = errors.first().cloned()
            && status == "error"
        {
            note.get_or_insert(first_error);
        }
        if primary.output.exit_code != Some(0)
            && status != "timeout"
            && errors.is_empty()
            && !truncated
        {
            errors.push(format!(
                "z3 exited with code {:?}",
                primary.output.exit_code
            ));
            status = "error".to_string();
        }
        if statuses.len() > 1 {
            note = Some(format!(
                "script emitted {} check-sat decisions: {}; only a single clean unsat counts as QED",
                statuses.len(),
                statuses.join(", ")
            ));
        }
        let qed = parsed.is_some()
            && check_count == 1
            && status == "unsat"
            && statuses.len() == 1
            && errors.is_empty()
            && !truncated
            && !primary.output.timed_out
            && primary.output.exit_code == Some(0);
        let reason = if qed {
            None
        } else if primary.output.timed_out {
            Some(format!("Z3 timed out after {timeout_ms} ms"))
        } else if status == "error" || !errors.is_empty() {
            Some(
                errors
                    .first()
                    .cloned()
                    .unwrap_or_else(|| "Z3 returned an error".to_string()),
            )
        } else {
            note.clone()
        };
        let mut command = vec![z3.to_string_lossy().into_owned()];
        command.extend(primary.args.iter().cloned());
        let transcript_material = format!(
            "{}\0{}\0{}\0{}\0{}",
            command.join("\u{1f}"),
            script,
            primary.output.stdout,
            primary.output.stderr,
            extra_output
        );
        Ok(SmtResult {
            backend: SMT_BACKEND.to_string(),
            command,
            exit_code: primary.output.exit_code,
            timed_out: primary.output.timed_out,
            sat: status == "sat",
            unsat: status == "unsat",
            unknown: status == "unknown",
            status: status.clone(),
            statuses,
            qed,
            model,
            errors,
            raw_output: primary.output.stdout,
            raw_stderr: primary.output.stderr,
            duration_ms,
            truncated,
            auto_model_requested,
            script_sha256: sha256_hex(script.as_bytes()),
            transcript_sha256: sha256_hex(transcript_material.as_bytes()),
            reason,
        })
    }

    fn run_once(
        &self,
        z3: &Path,
        script: &str,
        timeout_ms: u64,
        memory_mb: u64,
    ) -> Result<PrimaryRun, FmathError> {
        let mut temp = tempfile::Builder::new()
            .prefix("fmath-smt-")
            .suffix(".smt2")
            .tempfile()
            .map_err(|error| FmathError::Io(error.to_string()))?;
        std::io::Write::write_all(&mut temp, script.as_bytes())
            .map_err(|error| FmathError::Io(error.to_string()))?;
        let path = temp.path().to_path_buf();
        let seconds = timeout_ms.div_ceil(1000).max(1);
        let args = vec![
            "-smt2".to_string(),
            format!("-T:{seconds}"),
            format!("-memory:{memory_mb}"),
            path.to_string_lossy().into_owned(),
        ];
        let spec = RunSpec {
            program: z3.to_path_buf(),
            args: args.clone(),
            cwd: None,
            env: vec![],
            stdin_data: None,
            timeout_ms,
            max_output_bytes: MAX_SMT_OUTPUT_BYTES,
        };
        let output = match run_bounded(&spec) {
            Ok(output) => output,
            Err(FmathError::Spawn { message, .. }) => {
                return Err(FmathError::BackendUnavailable {
                    backend: SMT_BACKEND.to_string(),
                    reason: format!("could not start {}: {message}", z3.display()),
                });
            }
            Err(error) => return Err(error),
        };
        drop(temp);
        Ok(PrimaryRun { args, output })
    }
}

struct PrimaryRun {
    args: Vec<String>,
    output: crate::run::RunOutput,
}

fn parse_statuses_and_errors(forms: &[SExpr], stdout: &str) -> (Vec<String>, Vec<String>) {
    let mut statuses = Vec::new();
    let mut errors = Vec::new();
    for form in forms {
        match form {
            SExpr::Atom(atom) if matches!(atom.as_str(), "sat" | "unsat" | "unknown") => {
                statuses.push(atom.clone());
            }
            SExpr::List(items) if form.head() == Some("error") => {
                let message = items
                    .iter()
                    .skip(1)
                    .map(SExpr::render)
                    .collect::<Vec<_>>()
                    .join(" ");
                errors.push(message);
            }
            _ => {}
        }
    }
    if forms.is_empty() {
        for line in stdout.lines() {
            let trimmed = line.trim();
            if matches!(trimmed, "sat" | "unsat" | "unknown") {
                statuses.push(trimmed.to_string());
            }
        }
    }
    (statuses, errors)
}

fn extract_model(forms: &[SExpr]) -> Option<SmtModel> {
    for form in forms {
        let SExpr::List(items) = form else {
            continue;
        };
        let entries: &[SExpr] = if items.first().and_then(|item| match item {
            SExpr::Atom(atom) => Some(atom.as_str()),
            _ => None,
        }) == Some("model")
        {
            &items[1..]
        } else if items
            .first()
            .and_then(SExpr::head)
            .is_some_and(|head| head == "define-fun")
        {
            &items[..]
        } else {
            continue;
        };
        let mut model = SmtModel::default();
        for entry in entries {
            if let Some((definition, is_constant)) = parse_define_fun(entry) {
                if is_constant {
                    model
                        .bindings
                        .insert(definition.name.clone(), definition.body.clone());
                }
                model.functions.push(definition);
            }
        }
        if !model.functions.is_empty() {
            return Some(model);
        }
    }
    None
}

fn parse_define_fun(entry: &SExpr) -> Option<(SmtFunctionDef, bool)> {
    let SExpr::List(items) = entry else {
        return None;
    };
    if items.first().and_then(|item| match item {
        SExpr::Atom(atom) => Some(atom.as_str()),
        _ => None,
    }) != Some("define-fun")
    {
        return None;
    }
    if items.len() < 5 {
        return None;
    }
    let name = match &items[1] {
        SExpr::Atom(atom) => atom.clone(),
        _ => return None,
    };
    let SExpr::List(param_items) = &items[2] else {
        return None;
    };
    let mut params = Vec::new();
    for param in param_items {
        let SExpr::List(pair) = param else {
            return None;
        };
        if pair.len() < 2 {
            return None;
        }
        let param_name = match &pair[0] {
            SExpr::Atom(atom) => atom.clone(),
            _ => return None,
        };
        let sort = pair[1..]
            .iter()
            .map(SExpr::render)
            .collect::<Vec<_>>()
            .join(" ");
        params.push(SmtParam {
            name: param_name,
            sort,
        });
    }
    let return_sort = items[3].render();
    let body = items[4].render();
    let is_constant = params.is_empty();
    Some((
        SmtFunctionDef {
            name,
            params,
            return_sort,
            body,
        },
        is_constant,
    ))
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
    fn mock_z3(dir: &Path) -> PathBuf {
        write_script(
            dir,
            "mock-z3",
            r#"#!/bin/sh
if [ "$1" = "--version" ]; then
  echo "Z3 version 4.15.0 - 64 bit (mock)"
  exit 0
fi
for last in "$@"; do :; done
file="$last"
if grep -q "mock-timeout" "$file"; then
  exec sleep 5
fi
if grep -q "mock-echo-spoof" "$file"; then
  echo "unsat"
  exit 0
fi
if grep -q "mock-invalid" "$file"; then
  echo '(error "line 1 column 5: unknown constant")'
  exit 1
fi
if grep -q "mock-unknown" "$file"; then
  echo "unknown"
  exit 0
fi
if grep -q "mock-unsat" "$file"; then
  echo "unsat"
  exit 0
fi
if grep -q "(get-model)" "$file"; then
  echo "sat"
  echo '(model (define-fun x () Int 5) (define-fun y () Int (- 3)) (define-fun f ((a Int)) Int (+ a 1)))'
  exit 0
fi
echo "sat"
exit 0
"#,
        )
    }

    #[cfg(unix)]
    #[test]
    fn sat_unsat_unknown_and_model_extraction() {
        let dir = tempfile::tempdir().expect("tempdir");
        let missing = Z3Backend::new(SmtConfig {
            z3_bin: Some(dir.path().join("missing-z3")),
        });
        assert!(!missing.availability().available);
        assert!(matches!(
            missing.check_script("(check-sat)", &SmtCheckOptions::default()),
            Err(FmathError::BackendUnavailable { .. })
        ));

        let backend = Z3Backend::new(SmtConfig {
            z3_bin: Some(mock_z3(dir.path())),
        });
        let availability = backend.availability();
        assert!(availability.available);
        assert!(availability.version.expect("version").contains("4.15"));

        let sat = backend
            .check_script(
                "(set-logic QF_LIA)\n(declare-fun x () Int)\n(assert (mock-sat))\n(check-sat)\n",
                &SmtCheckOptions::default(),
            )
            .expect("sat");
        assert_eq!(sat.status, "sat");
        assert!(sat.sat && !sat.unsat && !sat.qed);
        assert!(sat.auto_model_requested);
        let model = sat.model.expect("model");
        assert_eq!(model.bindings.get("x").map(String::as_str), Some("5"));
        assert_eq!(model.bindings.get("y").map(String::as_str), Some("(- 3)"));
        assert_eq!(model.functions.len(), 3);
        assert_eq!(model.functions[2].name, "f");
        assert_eq!(model.functions[2].params[0].sort, "Int");

        let unsat = backend
            .check_script(
                "(set-logic QF_LIA)\n(assert (mock-unsat))\n(check-sat)\n",
                &SmtCheckOptions::default(),
            )
            .expect("unsat");
        assert_eq!(unsat.status, "unsat");
        assert!(unsat.unsat && unsat.qed);
        assert!(!unsat.auto_model_requested);

        let unknown = backend
            .check_script(
                "(assert (mock-unknown))\n(check-sat)\n",
                &SmtCheckOptions::default(),
            )
            .expect("unknown");
        assert_eq!(unknown.status, "unknown");
        assert!(!unknown.qed);
    }

    #[cfg(unix)]
    #[test]
    fn errors_and_timeouts_are_typed_and_bounded() {
        let dir = tempfile::tempdir().expect("tempdir");
        let backend = Z3Backend::new(SmtConfig {
            z3_bin: Some(mock_z3(dir.path())),
        });
        let invalid = backend
            .check_script(
                "(assert (mock-invalid))\n(check-sat)\n",
                &SmtCheckOptions::default(),
            )
            .expect("invalid");
        assert_eq!(invalid.status, "error");
        assert!(!invalid.qed);
        assert!(!invalid.errors.is_empty());
        assert!(invalid.errors[0].contains("unknown constant"));

        let timeout = backend
            .check_script(
                "(assert (mock-timeout))\n(check-sat)\n",
                &SmtCheckOptions {
                    timeout_ms: Some(100),
                    memory_mb: Some(64),
                },
            )
            .expect("timeout");
        assert!(timeout.timed_out);
        assert_eq!(timeout.status, "timeout");
        assert!(!timeout.qed);
        assert!(timeout.command.iter().any(|arg| arg == "-memory:64"));

        // A script that echoes "unsat" without a check-sat must never count as QED.
        let spoof = backend
            .check_script(
                "(echo \"unsat\")\n; mock-echo-spoof\n",
                &SmtCheckOptions::default(),
            )
            .expect("spoof run");
        assert_eq!(spoof.status, "error");
        assert!(!spoof.qed, "echo spoofing must never satisfy the QED gate");

        // Resource options are controlled by the harness, not by the script.
        let override_error = backend
            .check_script(
                "(set-option :timeout 999999)\n(check-sat)\n",
                &SmtCheckOptions::default(),
            )
            .expect_err("resource override must be rejected");
        assert!(matches!(override_error, FmathError::Validation(_)));
    }

    #[test]
    fn model_parser_handles_bare_define_fun_lists() {
        let forms = parse_all(
            "(\n  (define-fun a () (_ BitVec 8) #x2a)\n  (define-fun g ((x Int) (y Bool)) Int (ite y x 0))\n)\n",
        )
        .expect("parse");
        let model = extract_model(&forms).expect("model");
        assert_eq!(model.bindings.get("a").map(String::as_str), Some("#x2a"));
        assert_eq!(model.functions.len(), 2);
        assert_eq!(model.functions[1].params.len(), 2);
        assert_eq!(model.functions[1].body, "(ite y x 0)");
    }
}
