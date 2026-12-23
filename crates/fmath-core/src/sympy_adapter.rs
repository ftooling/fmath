// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

//! Optional read-only SymPy adapter.
//!
//! Security boundary: Rust parses the expression with its own grammar and sends a
//! whitelisted JSON AST to a fixed Python script. The script never calls
//! `sympify`, `eval` or `exec` on user input; it constructs SymPy objects
//! recursively from a small operator whitelist and runs with `python3 -I`.

use std::path::PathBuf;

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::error::FmathError;
use crate::expr::{Expr, Func};
use crate::run::{RunSpec, find_in_path, run_bounded};

/// Default Python probe/check timeout.
pub const SYMPY_TIMEOUT_MS: u64 = 10_000;
const SYMPY_MAX_OUTPUT: usize = 256 * 1024;
const SYMPY_VERSION_PROBE: &str = "import sympy; print(sympy.__version__)";

const SYMPY_SCRIPT: &str = r#"import json, sys
import sympy as sp

MAX_DIGITS = 2000

def build(node, symbols):
    op = node.get("op")
    if op == "num":
        num = str(node["num"])
        den = str(node["den"])
        if len(num) > MAX_DIGITS or len(den) > MAX_DIGITS:
            raise ValueError("numeric literal exceeds digit bound")
        return sp.Rational(int(num), int(den))
    if op == "var":
        name = str(node["name"])
        if len(name) > 128:
            raise ValueError("variable name exceeds bound")
        if name not in symbols:
            symbols[name] = sp.Symbol(name)
        return symbols[name]
    args = [build(arg, symbols) for arg in node.get("args", [])]
    if op == "neg" and len(args) == 1:
        return -args[0]
    if op == "add":
        return sp.Add(*args)
    if op == "mul":
        return sp.Mul(*args)
    if op == "div" and len(args) == 2:
        return args[0] / args[1]
    if op == "pow" and len(args) == 2:
        return sp.Pow(args[0], args[1])
    if op == "func":
        funcs = {
            "sin": sp.sin, "cos": sp.cos, "tan": sp.tan, "exp": sp.exp,
            "ln": sp.log, "sqrt": sp.sqrt, "abs": sp.Abs,
            "floor": sp.floor, "ceil": sp.ceiling, "min": sp.Min, "max": sp.Max,
        }
        name = node.get("name")
        if name not in funcs:
            raise ValueError("function is not whitelisted")
        return funcs[name](*args)
    raise ValueError("unknown AST node")

def main():
    try:
        payload = json.load(sys.stdin)
        symbols = {}
        lhs = build(payload["lhs"], symbols)
        rhs = build(payload["rhs"], symbols)
        diff = sp.simplify(lhs - rhs)
        text = str(diff)
        if len(text) > 4096:
            text = text[:4096]
        print(json.dumps({
            "ok": True,
            "equivalent": bool(diff == 0),
            "simplified": text,
            "sympy_version": sp.__version__,
        }))
    except Exception as exc:
        print(json.dumps({
            "ok": False,
            "error": str(exc)[:1024],
            "sympy_version": getattr(sp, "__version__", "unknown"),
        }))

if __name__ == "__main__":
    main()
"#;

/// Configuration for locating Python with SymPy.
#[derive(Debug, Clone, Default)]
pub struct SympyConfig {
    /// Explicit Python executable.
    pub python_bin: Option<PathBuf>,
}

impl SympyConfig {
    /// Detect Python from `FMATH_PYTHON_BIN` or `PATH`.
    #[must_use]
    pub fn from_env() -> Self {
        let explicit = std::env::var_os("FMATH_PYTHON_BIN")
            .filter(|value| !value.is_empty())
            .map(PathBuf::from);
        Self {
            python_bin: explicit.or_else(|| find_in_path("python3")),
        }
    }
}

/// Availability report for the optional SymPy adapter.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct SympyAvailability {
    /// Whether `python3` and SymPy both work.
    pub available: bool,
    /// Backend identifier.
    pub backend: String,
    /// Python executable path.
    pub python_bin: Option<String>,
    /// SymPy version string.
    pub version: Option<String>,
    /// Reason when unavailable.
    pub reason: Option<String>,
}

/// Result of a SymPy equivalence check.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct SympyOutcome {
    /// Backend identifier.
    pub backend: String,
    /// Whether SymPy simplified the difference to zero.
    pub equivalent: bool,
    /// Rendered simplified difference, bounded by the script.
    pub simplified: Option<String>,
    /// SymPy version reported by the subprocess.
    pub sympy_version: String,
    /// Wall-clock milliseconds.
    pub duration_ms: u64,
}

/// Convert a whitelisted expression AST into JSON for the fixed SymPy script.
#[must_use]
pub fn ast_to_json(expr: &Expr) -> Value {
    match expr {
        Expr::Num(value) => json!({
            "op": "num",
            "num": value.numerator().to_string(),
            "den": value.denominator().to_string(),
        }),
        Expr::Var(name) => json!({"op": "var", "name": name}),
        Expr::Neg(inner) => json!({"op": "neg", "args": [ast_to_json(inner)]}),
        Expr::Add(items) => json!({
            "op": "add",
            "args": items.iter().map(ast_to_json).collect::<Vec<_>>(),
        }),
        Expr::Mul(items) => json!({
            "op": "mul",
            "args": items.iter().map(ast_to_json).collect::<Vec<_>>(),
        }),
        Expr::Div(left, right) => json!({
            "op": "div",
            "args": [ast_to_json(left), ast_to_json(right)],
        }),
        Expr::Pow(base, exponent) => json!({
            "op": "pow",
            "args": [ast_to_json(base), ast_to_json(exponent)],
        }),
        Expr::Func(func, args) => json!({
            "op": "func",
            "name": func_name(*func),
            "args": args.iter().map(ast_to_json).collect::<Vec<_>>(),
        }),
    }
}

const fn func_name(func: Func) -> &'static str {
    func.name()
}

/// SymPy adapter.
#[derive(Debug, Clone, Default)]
pub struct SympyBackend {
    config: SympyConfig,
}

impl SympyBackend {
    /// Build from explicit config.
    #[must_use]
    pub fn new(config: SympyConfig) -> Self {
        Self { config }
    }

    /// Build from environment and `PATH`.
    #[must_use]
    pub fn from_env() -> Self {
        Self::new(SympyConfig::from_env())
    }

    /// Probe whether `python3 -I` can import SymPy.
    #[must_use]
    pub fn availability(&self) -> SympyAvailability {
        let base = SympyAvailability {
            available: false,
            backend: "sympy".to_string(),
            python_bin: self
                .config
                .python_bin
                .as_ref()
                .map(|path| path.to_string_lossy().into_owned()),
            version: None,
            reason: None,
        };
        let Some(python) = &self.config.python_bin else {
            return SympyAvailability {
                reason: Some(
                    "python3 was not found on PATH and FMATH_PYTHON_BIN is unset".to_string(),
                ),
                ..base
            };
        };
        if !python.is_file() {
            return SympyAvailability {
                reason: Some(format!(
                    "python binary does not exist: {}",
                    python.display()
                )),
                ..base
            };
        }
        let spec = RunSpec {
            program: python.clone(),
            args: vec![
                "-I".to_string(),
                "-B".to_string(),
                "-c".to_string(),
                SYMPY_VERSION_PROBE.to_string(),
            ],
            cwd: None,
            env: vec![],
            stdin_data: None,
            timeout_ms: 5_000,
            max_output_bytes: 64 * 1024,
        };
        match run_bounded(&spec) {
            Ok(output) if output.exit_code == Some(0) && !output.timed_out => {
                let version = output
                    .stdout
                    .lines()
                    .map(str::trim)
                    .find(|line| !line.is_empty())
                    .map(ToString::to_string);
                if version.is_some() {
                    SympyAvailability {
                        available: true,
                        version,
                        ..base
                    }
                } else {
                    SympyAvailability {
                        reason: Some("python3 probe returned no version".to_string()),
                        ..base
                    }
                }
            }
            Ok(output) if output.timed_out => SympyAvailability {
                reason: Some("python3 SymPy probe timed out".to_string()),
                ..base
            },
            Ok(output) => {
                // Prefer the final non-empty stderr line: for a missing module
                // this is `ModuleNotFoundError: No module named 'sympy'` rather
                // than the unhelpful `Traceback (most recent call last):` header.
                let detail = output
                    .stderr
                    .lines()
                    .map(str::trim)
                    .rev()
                    .find(|line| !line.is_empty())
                    .filter(|line| !line.starts_with("Traceback"))
                    .unwrap_or("python3 could not import sympy")
                    .to_string();
                SympyAvailability {
                    reason: Some(detail),
                    ..base
                }
            }
            Err(error) => SympyAvailability {
                reason: Some(error.to_string()),
                ..base
            },
        }
    }

    /// Check equivalence via the fixed SymPy script.
    ///
    /// # Errors
    ///
    /// Returns [`FmathError::BackendUnavailable`] when Python or SymPy is absent,
    /// [`FmathError::Timeout`] on timeout and [`FmathError::Sympy`] for a
    /// malformed or failed SymPy response.
    pub fn check_equivalence(&self, lhs: &Expr, rhs: &Expr) -> Result<SympyOutcome, FmathError> {
        let availability = self.availability();
        if !availability.available {
            return Err(FmathError::BackendUnavailable {
                backend: "sympy".to_string(),
                reason: availability
                    .reason
                    .unwrap_or_else(|| "SymPy is not available".to_string()),
            });
        }
        let python =
            self.config
                .python_bin
                .clone()
                .ok_or_else(|| FmathError::BackendUnavailable {
                    backend: "sympy".to_string(),
                    reason: "python3 binary is not configured".to_string(),
                })?;
        let payload = serde_json::to_vec(&json!({
            "lhs": ast_to_json(lhs),
            "rhs": ast_to_json(rhs),
        }))?;
        let spec = RunSpec {
            program: python,
            args: vec![
                "-I".to_string(),
                "-B".to_string(),
                "-c".to_string(),
                SYMPY_SCRIPT.to_string(),
            ],
            cwd: None,
            env: vec![("PYTHONDONTWRITEBYTECODE".to_string(), "1".to_string())],
            stdin_data: Some(payload),
            timeout_ms: SYMPY_TIMEOUT_MS,
            max_output_bytes: SYMPY_MAX_OUTPUT,
        };
        let output = match run_bounded(&spec) {
            Ok(output) => output,
            Err(FmathError::Spawn { message, .. }) => {
                return Err(FmathError::BackendUnavailable {
                    backend: "sympy".to_string(),
                    reason: message,
                });
            }
            Err(error) => return Err(error),
        };
        if output.timed_out {
            return Err(FmathError::Timeout {
                backend: "sympy".to_string(),
                timeout_ms: SYMPY_TIMEOUT_MS,
            });
        }
        if output.truncated {
            return Err(FmathError::LimitExceeded(
                "SymPy output exceeded 256 KiB".to_string(),
            ));
        }
        if output.exit_code != Some(0) {
            return Err(FmathError::Sympy(format!(
                "python exited with {:?}: {}",
                output.exit_code,
                output.stderr.trim()
            )));
        }
        let response: Value = serde_json::from_str(output.stdout.trim()).map_err(|error| {
            FmathError::Sympy(format!(
                "invalid JSON from SymPy adapter: {error}; stderr: {}",
                output.stderr.trim()
            ))
        })?;
        if response.get("ok").and_then(Value::as_bool) != Some(true) {
            let message = response
                .get("error")
                .and_then(Value::as_str)
                .unwrap_or("SymPy adapter reported an error");
            return Err(FmathError::Sympy(message.to_string()));
        }
        let equivalent = response
            .get("equivalent")
            .and_then(Value::as_bool)
            .ok_or_else(|| FmathError::Sympy("SymPy response omitted equivalent".to_string()))?;
        let simplified = response
            .get("simplified")
            .and_then(Value::as_str)
            .map(ToString::to_string);
        let sympy_version = response
            .get("sympy_version")
            .and_then(Value::as_str)
            .unwrap_or("unknown")
            .to_string();
        Ok(SympyOutcome {
            backend: "sympy".to_string(),
            equivalent,
            simplified,
            sympy_version,
            duration_ms: output.duration_ms,
        })
    }
}

/// Convenience function used by [`crate::equiv::check_equivalence`].
///
/// # Errors
///
/// Propagates adapter errors.
pub fn check_equivalence_sympy(lhs: &Expr, rhs: &Expr) -> Result<SympyOutcome, FmathError> {
    SympyBackend::from_env().check_equivalence(lhs, rhs)
}

#[cfg(all(test, unix))]
fn write_script(dir: &std::path::Path, name: &str, body: &str) -> PathBuf {
    use std::os::unix::fs::PermissionsExt;
    let path = dir.join(name);
    std::fs::write(&path, body).expect("write script");
    let mut permissions = std::fs::metadata(&path).expect("metadata").permissions();
    permissions.set_mode(0o755);
    std::fs::set_permissions(&path, permissions).expect("chmod");
    path
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ast_bridge_is_whitelisted_and_script_has_no_eval() {
        let expr = Expr::parse("sin(x/2) + 1/3").expect("parse");
        let value = ast_to_json(&expr);
        assert_eq!(value["op"], "add");
        let text = value.to_string();
        assert!(text.contains("\"op\":\"func\""));
        assert!(text.contains("\"name\":\"sin\""));
        assert!(!SYMPY_SCRIPT.contains("sympify"));
        assert!(!SYMPY_SCRIPT.contains("eval("));
        assert!(!SYMPY_SCRIPT.contains("exec("));
    }

    #[cfg(unix)]
    #[test]
    fn missing_python_is_unavailable_and_mock_bridge_works() {
        let dir = tempfile::tempdir().expect("tempdir");
        let missing = SympyBackend::new(SympyConfig {
            python_bin: Some(dir.path().join("missing-python")),
        });
        assert!(!missing.availability().available);
        let expr = Expr::parse("x + 1").expect("parse");
        assert!(matches!(
            missing.check_equivalence(&expr, &expr),
            Err(FmathError::BackendUnavailable { .. })
        ));

        let mock = write_script(
            dir.path(),
            "mock-python",
            r#"#!/bin/sh
if [ "$1" = "-I" ] && [ "$2" = "-B" ] && [ "$3" = "-c" ]; then
  case "$4" in
    *"print(sympy.__version__)"*) echo "9.9.mock"; exit 0;;
    *) cat >/dev/null; echo '{"ok": true, "equivalent": true, "simplified": "0", "sympy_version": "9.9.mock"}'; exit 0;;
  esac
fi
exit 2
"#,
        );
        let backend = SympyBackend::new(SympyConfig {
            python_bin: Some(mock),
        });
        assert!(backend.availability().available);
        let outcome = backend.check_equivalence(&expr, &expr).expect("check");
        assert!(outcome.equivalent);
        assert_eq!(outcome.sympy_version, "9.9.mock");

        let failing = write_script(
            dir.path(),
            "mock-python-missing-sympy",
            r#"#!/bin/sh
echo "Traceback (most recent call last):" >&2
echo "ModuleNotFoundError: No module named 'sympy'" >&2
exit 1
"#,
        );
        let unavailable = SympyBackend::new(SympyConfig {
            python_bin: Some(failing),
        })
        .availability();
        assert!(!unavailable.available);
        let reason = unavailable.reason.expect("reason");
        assert!(
            reason.contains("ModuleNotFoundError"),
            "reason was {reason}"
        );
        assert!(!reason.starts_with("Traceback"), "reason was {reason}");
    }
}
