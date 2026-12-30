// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

//! End-to-end CLI tests, including deterministic mock Lean and Z3 runners.
//!
//! The mock backends are `sh` scripts on Unix and macOS and batch scripts on
//! Windows, so the real mock Lean and mock Z3 flows run on every platform.

use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use fmath_core::{PanelKind, validate_panel_value};
use serde_json::Value;

fn fmath(root: &Path, ledger: &Path, args: &[&str], envs: &[(&str, &Path)]) -> Output {
    // `CARGO_BIN_EXE_*` already carries `std::env::consts::EXE_SUFFIX`, so the
    // same lookup finds `fmath` on Unix and macOS and `fmath.exe` on Windows.
    let mut command = Command::new(env!("CARGO_BIN_EXE_fmath"));
    command
        .current_dir(root)
        .arg("--root")
        .arg(root)
        .arg("--ledger")
        .arg(ledger)
        .args(args);
    for (key, value) in envs {
        command.env(key, value);
    }
    command.output().expect("run fmath")
}

fn json_stdout(output: &Output) -> Value {
    assert!(
        output.status.success(),
        "fmath failed: status={:?}\nstdout={}\nstderr={}",
        output.status,
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    serde_json::from_slice(&output.stdout).expect("valid JSON stdout")
}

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

#[cfg(not(unix))]
fn write_script(dir: &Path, name: &str, body: &str) -> PathBuf {
    // Batch scripts are parsed line by line and expect CRLF line endings.
    let path = dir.join(name);
    std::fs::write(&path, body.replace('\n', "\r\n")).expect("write script");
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
if grep -q "mock-sorry" "$file"; then
  echo "$file:2:0: warning: declaration uses 'sorry'" >&2
  echo "'demo' depends on axioms: [sorryAx]" >&2
  exit 0
fi
echo "'demo' depends on axioms: [propext, Classical.choice, Quot.sound]"
exit 0
"#,
    )
}

#[cfg(not(unix))]
fn mock_lean(dir: &Path) -> PathBuf {
    write_script(
        dir,
        "mock-lean.cmd",
        r#"@echo off
if not "%~1"=="--version" goto source
echo Lean (version 4.21.0, mock)
exit /b 0
:source
findstr /c:"mock-sorry" %1 >nul 2>nul
if %errorlevel% equ 0 goto sorry
echo 'demo' depends on axioms: [propext, Classical.choice, Quot.sound]
exit /b 0
:sorry
echo %~1:2:0: warning: declaration uses 'sorry'>&2
echo 'demo' depends on axioms: [sorryAx]>&2
exit /b 0
"#,
    )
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
if grep -q "mock-unsat" "$file"; then
  echo "unsat"
  exit 0
fi
if grep -q "(get-model)" "$file"; then
  echo "sat"
  echo '(model (define-fun x () Int 5))'
  exit 0
fi
echo "sat"
exit 0
"#,
    )
}

#[cfg(not(unix))]
fn mock_z3(dir: &Path) -> PathBuf {
    write_script(
        dir,
        "mock-z3.cmd",
        r#"@echo off
if not "%~1"=="--version" goto last
echo Z3 version 4.15.0 - 64 bit (mock)
exit /b 0
:last
set "script="
:argloop
if "%~1"=="" goto source
set "script=%~1"
shift
goto argloop
:source
findstr /c:"mock-unsat" "%script%" >nul 2>nul
if %errorlevel% equ 0 goto unsat
findstr /c:"(get-model)" "%script%" >nul 2>nul
if %errorlevel% equ 0 goto model
echo sat
exit /b 0
:unsat
echo unsat
exit /b 0
:model
echo sat
echo (model (define-fun x () Int 5))
exit /b 0
"#,
    )
}

#[test]
fn cli_native_tools_and_panels_work() {
    let dir = tempfile::tempdir().expect("tempdir");
    let ledger = dir.path().join("native.sqlite");

    let doctor = json_stdout(&fmath(dir.path(), &ledger, &["doctor", "--json"], &[]));
    assert_eq!(doctor["native"]["available"], true);
    assert_eq!(doctor["schema_version"], 1);

    let eval = json_stdout(&fmath(
        dir.path(),
        &ledger,
        &["eval", "(x + 1/6) / 2", "--var", "x=1/3", "--json"],
        &[],
    ));
    assert_eq!(eval["canonical"], "1/4");

    let equivalent = json_stdout(&fmath(
        dir.path(),
        &ledger,
        &["check-equiv", "(x + 1)^2", "x^2 + 2*x + 1", "--json"],
        &[],
    ));
    assert_eq!(equivalent["status"], "equivalent");

    let refuted = json_stdout(&fmath(
        dir.path(),
        &ledger,
        &["check-equiv", "sin(x) + 1", "1", "--json"],
        &[],
    ));
    assert_eq!(refuted["status"], "refuted");
    assert!(refuted["counterexample"]["assignment"]["x"].is_string());

    let det = json_stdout(&fmath(
        dir.path(),
        &ledger,
        &["matrix", "det", r#"[["1","2"],["3","4"]]"#, "--json"],
        &[],
    ));
    assert_eq!(det["determinant"], "-2");

    let stats = json_stdout(&fmath(
        dir.path(),
        &ledger,
        &["stats", "1,2,3,4", "--json"],
        &[],
    ));
    assert_eq!(stats["summary"]["mean"], "5/2");
    assert_eq!(stats["summary"]["variance_sample"], "5/3");

    let bounds = json_stdout(&fmath(
        dir.path(),
        &ledger,
        &[
            "bounds", "x^2 + 1", "--domain", "x=1..2", "--lower", "2", "--upper", "5", "--json",
        ],
        &[],
    ));
    assert_eq!(bounds["status"], "proven");
    assert_eq!(bounds["proven"], true);

    let action_bar = json_stdout(&fmath(dir.path(), &ledger, &["panel", "action_bar"], &[]));
    validate_panel_value(PanelKind::ActionBar, &action_bar).expect("strict action bar");
    assert_eq!(action_bar["actions"].as_array().map(Vec::len), Some(4));
}

#[test]
fn cli_ledger_and_mock_backends_round_trip() {
    let dir = tempfile::tempdir().expect("tempdir");
    let ledger = dir.path().join("ledger.sqlite");
    let lean = mock_lean(dir.path());
    let z3 = mock_z3(dir.path());

    let refuted_claim = json_stdout(&fmath(
        dir.path(),
        &ledger,
        &[
            "ledger",
            "add",
            "x^2 > 0",
            "--title",
            "Strict positivity",
            "--json",
        ],
        &[],
    ));
    let refuted_id = refuted_claim["id"].as_i64().expect("id");
    let updated = json_stdout(&fmath(
        dir.path(),
        &ledger,
        &[
            "ledger",
            "update",
            &refuted_id.to_string(),
            "refuted",
            "--method",
            "numeric_spot_check",
            "--counterexample",
            r#"{"x":"0"}"#,
            "--json",
        ],
        &[],
    ));
    assert_eq!(updated["status"], "refuted");

    let lean_claim = json_stdout(&fmath(
        dir.path(),
        &ledger,
        &[
            "ledger",
            "add",
            "1 + 1 = 2",
            "--title",
            "Lean toy",
            "--json",
        ],
        &[],
    ));
    let lean_claim_id = lean_claim["id"].as_i64().expect("id");
    std::fs::write(
        dir.path().join("proof.lean"),
        "-- mock-qed\ntheorem demo : 1 + 1 = 2 := by decide\n",
    )
    .expect("write proof");
    let lean_result = json_stdout(&fmath(
        dir.path(),
        &ledger,
        &[
            "verify-lean",
            "proof.lean",
            "--claim-id",
            &lean_claim_id.to_string(),
            "--json",
        ],
        &[("FMATH_LEAN_BIN", &lean)],
    ));
    assert_eq!(lean_result["qed"], true);
    assert_eq!(lean_result["status"], "qed");
    assert_eq!(lean_result["declarations"][0]["name"], "demo");
    assert_eq!(lean_result["claim_status"], "qed_formal");
    assert_eq!(
        lean_result["approved_axioms"].as_array().map(Vec::len),
        Some(3)
    );

    std::fs::write(
        dir.path().join("sorry.lean"),
        "-- mock-sorry\ntheorem demo : True := by sorry\n",
    )
    .expect("write sorry");
    let sorry_output = fmath(
        dir.path(),
        &ledger,
        &["verify-lean", "sorry.lean", "--json"],
        &[("FMATH_LEAN_BIN", &lean)],
    );
    assert_eq!(sorry_output.status.code(), Some(2));
    let sorry_json: Value = serde_json::from_slice(&sorry_output.stdout).expect("json");
    assert_eq!(sorry_json["qed"], false);
    assert!(
        !sorry_json["sorries"]
            .as_array()
            .expect("sorries")
            .is_empty()
    );
    assert!(
        sorry_json["unapproved_axioms"]
            .as_array()
            .expect("axioms")
            .iter()
            .any(|axiom| axiom == "sorryAx")
    );

    let smt_claim = json_stdout(&fmath(
        dir.path(),
        &ledger,
        &["ledger", "add", "SMT contradiction", "--json"],
        &[],
    ));
    let smt_claim_id = smt_claim["id"].as_i64().expect("id");
    std::fs::write(
        dir.path().join("unsat.smt2"),
        "(set-logic QF_LIA)\n(assert (mock-unsat))\n(check-sat)\n",
    )
    .expect("write smt");
    let smt_result = json_stdout(&fmath(
        dir.path(),
        &ledger,
        &[
            "verify-smt",
            "unsat.smt2",
            "--claim-id",
            &smt_claim_id.to_string(),
            "--json",
        ],
        &[("FMATH_Z3_BIN", &z3)],
    ));
    assert_eq!(smt_result["status"], "unsat");
    assert_eq!(smt_result["qed"], true);
    assert_eq!(smt_result["claim_status"], "smt_unsat");

    std::fs::write(
        dir.path().join("sat.smt2"),
        "(set-logic QF_LIA)\n(assert (mock-sat))\n(check-sat)\n",
    )
    .expect("write sat");
    let sat_result = json_stdout(&fmath(
        dir.path(),
        &ledger,
        &["verify-smt", "sat.smt2", "--json"],
        &[("FMATH_Z3_BIN", &z3)],
    ));
    assert_eq!(sat_result["status"], "sat");
    assert_eq!(sat_result["auto_model_requested"], true);
    assert_eq!(sat_result["model"]["bindings"]["x"], "5");

    let summary = json_stdout(&fmath(
        dir.path(),
        &ledger,
        &["ledger", "summary", "--json"],
        &[],
    ));
    assert_eq!(summary["total_claims"], 3);
    assert_eq!(summary["qed_formal"], 1);
    assert_eq!(summary["smt_unsat"], 1);
    assert_eq!(summary["refuted"], 1);

    let panel = json_stdout(&fmath(
        dir.path(),
        &ledger,
        &["panel", "status_ledger"],
        &[],
    ));
    validate_panel_value(PanelKind::StatusLedger, &panel).expect("strict panel");
    assert_eq!(panel["badge"]["tone"], "ok");

    let table = json_stdout(&fmath(
        dir.path(),
        &ledger,
        &["panel", "table", "--view", "goals"],
        &[],
    ));
    validate_panel_value(PanelKind::Table, &table).expect("strict table");
    assert_eq!(table["rows"].as_array().map(Vec::len), Some(0));
    assert_eq!(table["empty_text"], "No proof goals recorded yet.");

    let report = json_stdout(&fmath(
        dir.path(),
        &ledger,
        &["ledger", "export", "--format", "json"],
        &[],
    ));
    assert_eq!(report["summary"]["qed_formal"], 1);
    assert_eq!(report["claims"].as_array().map(Vec::len), Some(3));
    assert_eq!(report["attempts"].as_array().map(Vec::len), Some(2));

    let output_path = dir.path().join("report.md");
    let export = fmath(
        dir.path(),
        &ledger,
        &[
            "ledger",
            "export",
            "--format",
            "markdown",
            "--output",
            output_path.to_str().expect("utf8"),
        ],
        &[],
    );
    assert!(export.status.success());
    let markdown = std::fs::read_to_string(&output_path).expect("markdown");
    assert!(markdown.contains("Reproducible transcripts"));
    assert!(markdown.contains("Lean toy"));
}
