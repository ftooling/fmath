// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

//! `fmath` command-line interface.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use clap::{Parser, Subcommand};
use fmath_core::run::read_text_bounded;
use fmath_core::{
    ClaimStatus, DoctorReport, EquivalenceOptions, FmathError, Interval, LeanBackend,
    LeanCheckOptions, Ledger, Matrix, NewClaim, PanelKind, Rational, ReportFormat, SmtCheckOptions,
    TableView, UpdateClaim, Z3Backend, build_panel, check_bounds, check_equivalence,
    check_values_bounds, compute_stats, evaluate_exact,
};
use fmath_mcp::{FmathMcpServer, serve_stdio};
use serde_json::Value;

#[derive(Debug, Parser)]
#[command(
    name = "fmath",
    version,
    about = "Proof-carrying exact math and formal verification for fcode"
)]
struct Cli {
    /// Workspace root for relative files and default ledger placement.
    #[arg(long, global = true)]
    root: Option<PathBuf>,
    /// Ledger database path (relative paths resolve inside the workspace).
    #[arg(long, global = true)]
    ledger: Option<PathBuf>,
    #[command(subcommand)]
    command: Command,
}

#[derive(Debug, Subcommand)]
enum Command {
    /// Report honest availability of native exact engine, Lean, Z3, SymPy and ledger.
    Doctor {
        #[arg(long)]
        json: bool,
    },
    /// Evaluate an expression over exact rationals.
    Eval {
        expression: String,
        /// Variable binding NAME=VALUE (repeatable).
        #[arg(long = "var", value_name = "NAME=VALUE")]
        variables: Vec<String>,
        #[arg(long)]
        json: bool,
    },
    /// Check symbolic or numeric equivalence of two expressions.
    CheckEquiv {
        lhs: String,
        rhs: String,
        #[arg(long)]
        use_sympy: bool,
        #[arg(long)]
        json: bool,
    },
    /// Check a Lean 4 file under the fail-closed QED gate.
    VerifyLean {
        file: PathBuf,
        #[arg(long)]
        timeout_ms: Option<u64>,
        #[arg(long)]
        claim_id: Option<i64>,
        #[arg(long = "approve-axiom")]
        approved_axioms: Vec<String>,
        #[arg(long)]
        json: bool,
    },
    /// Inspect Lean goal states from diagnostics or trace_state output.
    InspectGoals {
        file: PathBuf,
        #[arg(long)]
        timeout_ms: Option<u64>,
        #[arg(long)]
        json: bool,
    },
    /// Check an SMT-LIB2 file under Z3.
    VerifySmt {
        file: PathBuf,
        #[arg(long)]
        timeout_ms: Option<u64>,
        #[arg(long)]
        memory_mb: Option<u64>,
        #[arg(long)]
        claim_id: Option<i64>,
        #[arg(long)]
        json: bool,
    },
    /// Manage the SQLite proof ledger.
    Ledger {
        #[command(subcommand)]
        command: LedgerCommand,
    },
    /// Exact matrix operations.
    Matrix {
        #[command(subcommand)]
        command: MatrixCommand,
    },
    /// Exact descriptive statistics and optional bounds check.
    Stats {
        #[arg(required = true, value_delimiter = ',')]
        values: Vec<String>,
        #[arg(long)]
        lower: Option<String>,
        #[arg(long)]
        upper: Option<String>,
        #[arg(long)]
        json: bool,
    },
    /// Rigorous rational interval bounds check.
    Bounds {
        expression: String,
        /// Domain binding VAR=LO..HI (repeatable).
        #[arg(long = "domain", value_name = "VAR=LO..HI")]
        domains: Vec<String>,
        #[arg(long)]
        lower: Option<String>,
        #[arg(long)]
        upper: Option<String>,
        #[arg(long)]
        json: bool,
    },
    /// Emit a strict fcode panel payload as JSON.
    Panel {
        /// status_ledger, key_value, table, log_stream or action_bar.
        kind: String,
        /// Table view: ledger or goals.
        #[arg(long)]
        view: Option<String>,
        #[arg(long)]
        claim_id: Option<i64>,
    },
    /// Run the MCP server or inspect MCP metadata.
    Mcp {
        #[command(subcommand)]
        command: McpCommand,
    },
}

#[derive(Debug, Subcommand)]
enum LedgerCommand {
    /// Add an unverified claim.
    Add {
        statement: String,
        #[arg(long)]
        title: Option<String>,
        #[arg(long = "assumption")]
        assumptions: Vec<String>,
        #[arg(long)]
        json: bool,
    },
    /// List claims.
    List {
        #[arg(long)]
        json: bool,
    },
    /// Show aggregate verification counts.
    Summary {
        #[arg(long)]
        json: bool,
    },
    /// Update claim status while enforcing fail-closed invariants.
    Update {
        id: i64,
        status: String,
        #[arg(long)]
        method: Option<String>,
        #[arg(long)]
        proof: Option<String>,
        /// Counterexample JSON string.
        #[arg(long)]
        counterexample: Option<String>,
        #[arg(long)]
        goal_state: Option<String>,
        #[arg(long)]
        attempt_id: Option<i64>,
        #[arg(long)]
        json: bool,
    },
    /// Export a proof report.
    Export {
        #[arg(long, default_value = "json")]
        format: String,
        #[arg(long)]
        output: Option<PathBuf>,
    },
}

#[derive(Debug, Subcommand)]
enum MatrixCommand {
    /// Determinant of a square matrix given as JSON rows.
    Det {
        matrix: String,
        #[arg(long)]
        json: bool,
    },
    /// Multiply two matrices given as JSON rows.
    Mul {
        left: String,
        right: String,
        #[arg(long)]
        json: bool,
    },
    /// Trace of a square matrix.
    Trace {
        matrix: String,
        #[arg(long)]
        json: bool,
    },
}

#[derive(Debug, Subcommand)]
enum McpCommand {
    /// Serve MCP over stdio.
    Serve,
}

struct Paths {
    root: PathBuf,
    ledger: PathBuf,
}

fn resolve_paths(cli: &Cli) -> Result<Paths, FmathError> {
    let root = match &cli.root {
        Some(root) => std::fs::canonicalize(root)
            .map_err(|error| FmathError::Io(format!("invalid --root: {error}")))?,
        None => std::env::current_dir().map_err(|error| FmathError::Io(error.to_string()))?,
    };
    let ledger = match &cli.ledger {
        Some(path) if path == Path::new(":memory:") || path.is_absolute() => path.clone(),
        Some(path) => root.join(path),
        None => root.join(".fmath/ledger.sqlite"),
    };
    Ok(Paths { root, ledger })
}

fn read_arg_file(root: &Path, file: &Path, limit: usize) -> Result<String, FmathError> {
    let resolved = if file.is_absolute() {
        file.to_path_buf()
    } else {
        root.join(file)
    };
    let canonical = std::fs::canonicalize(&resolved)
        .map_err(|error| FmathError::Io(format!("cannot resolve {}: {error}", file.display())))?;
    read_text_bounded(&canonical, limit)
}

fn parse_bindings(items: &[String]) -> Result<BTreeMap<String, String>, FmathError> {
    let mut map = BTreeMap::new();
    for item in items {
        let Some((name, value)) = item.split_once('=') else {
            return Err(FmathError::Validation(format!(
                "binding `{item}` must have the form NAME=VALUE"
            )));
        };
        if name.trim().is_empty() {
            return Err(FmathError::Validation(
                "variable name must not be empty".to_string(),
            ));
        }
        map.insert(name.trim().to_string(), value.trim().to_string());
    }
    Ok(map)
}

fn print_json<T: serde::Serialize>(value: &T) -> Result<(), FmathError> {
    println!("{}", serde_json::to_string_pretty(value)?);
    Ok(())
}

fn parse_domains(items: &[String]) -> Result<BTreeMap<String, Interval>, FmathError> {
    let mut domains = BTreeMap::new();
    for item in items {
        let Some((name, range)) = item.split_once('=') else {
            return Err(FmathError::Validation(format!(
                "domain `{item}` must have the form VAR=LO..HI"
            )));
        };
        let Some((lo, hi)) = range.split_once("..") else {
            return Err(FmathError::Validation(format!(
                "range `{range}` must have the form LO..HI"
            )));
        };
        let name = name.trim();
        if name.is_empty() {
            return Err(FmathError::Validation(
                "domain variable name must not be empty".to_string(),
            ));
        }
        domains.insert(
            name.to_string(),
            Interval::new(Rational::parse(lo)?, Rational::parse(hi)?)?,
        );
    }
    Ok(domains)
}

fn status_label_qed(qed: bool) -> &'static str {
    if qed { "QED" } else { "REJECTED" }
}

fn run_doctor(paths: &Paths, json: bool) -> Result<ExitCode, FmathError> {
    let report = DoctorReport::detect(&paths.root, &paths.ledger);
    if json {
        print_json(&report)?;
    } else {
        println!("fmath {}", report.fmath_version);
        println!("native exact engine: available ({})", report.native.engine);
        println!(
            "lean: {} ({})",
            if report.backends.lean.available {
                "available"
            } else {
                "unavailable"
            },
            report
                .backends
                .lean
                .version
                .clone()
                .or_else(|| report.backends.lean.reason.clone())
                .unwrap_or_else(|| "no detail".to_string())
        );
        println!(
            "z3: {} ({})",
            if report.backends.z3.available {
                "available"
            } else {
                "unavailable"
            },
            report
                .backends
                .z3
                .version
                .clone()
                .or_else(|| report.backends.z3.reason.clone())
                .unwrap_or_else(|| "no detail".to_string())
        );
        println!(
            "sympy: {} ({})",
            if report.backends.sympy.available {
                "available"
            } else {
                "unavailable"
            },
            report
                .backends
                .sympy
                .version
                .clone()
                .or_else(|| report.backends.sympy.reason.clone())
                .unwrap_or_else(|| "no detail".to_string())
        );
        println!(
            "ledger: {} ({})",
            if report.ledger.available {
                "ready"
            } else {
                "unavailable"
            },
            report.ledger.path
        );
    }
    Ok(ExitCode::SUCCESS)
}

fn run_eval(
    paths: &Paths,
    expression: String,
    variables: Vec<String>,
    json: bool,
) -> Result<ExitCode, FmathError> {
    let _ = paths;
    let bindings = parse_bindings(&variables)?;
    let result = evaluate_exact(&expression, &bindings)?;
    if json {
        print_json(&result)?;
    } else {
        println!("{}", result.canonical);
    }
    Ok(ExitCode::SUCCESS)
}

fn run_check_equiv(
    lhs: String,
    rhs: String,
    use_sympy: bool,
    json: bool,
) -> Result<ExitCode, FmathError> {
    let result = check_equivalence(&lhs, &rhs, EquivalenceOptions { use_sympy })?;
    if json {
        print_json(&result)?;
    } else {
        println!("status: {}", result.status);
        println!("method: {}", result.method);
        if let Some(value) = result.equivalent {
            println!("equivalent: {value}");
        }
        if let Some(counterexample) = &result.counterexample {
            println!("counterexample: {counterexample:?}");
        }
        if let Some(note) = &result.note {
            println!("note: {note}");
        }
    }
    Ok(ExitCode::SUCCESS)
}

fn promote_lean_if_requested(
    paths: &Paths,
    claim_id: Option<i64>,
    result: &fmath_core::LeanCheckResult,
    source: &str,
) -> Result<Option<String>, FmathError> {
    let Some(claim_id) = claim_id else {
        return Ok(None);
    };
    let mut ledger = Ledger::open(&paths.ledger)?;
    let attempt = ledger.record_lean_attempt(claim_id, result, source)?;
    let claim = if result.qed {
        ledger.update_claim(
            claim_id,
            UpdateClaim {
                status: Some(ClaimStatus::QedFormal),
                method: Some("lean".to_string()),
                proof: Some(source.to_string()),
                attempt_id: Some(attempt.id),
                ..UpdateClaim::default()
            },
        )?
    } else {
        ledger
            .get_claim(claim_id)?
            .ok_or_else(|| FmathError::Ledger(format!("unknown claim {claim_id}")))?
    };
    Ok(Some(claim.status.to_string()))
}

fn run_verify_lean(
    paths: &Paths,
    file: PathBuf,
    timeout_ms: Option<u64>,
    claim_id: Option<i64>,
    approved_axioms: Vec<String>,
    json: bool,
) -> Result<ExitCode, FmathError> {
    let source = read_arg_file(&paths.root, &file, fmath_core::lean::MAX_LEAN_SOURCE_BYTES)?;
    let backend = LeanBackend::for_workspace(&paths.root);
    let options = LeanCheckOptions {
        timeout_ms,
        approved_axioms: if approved_axioms.is_empty() {
            None
        } else {
            Some(approved_axioms)
        },
    };
    let result = backend.check_proof(&source, &options)?;
    let claim_status = promote_lean_if_requested(paths, claim_id, &result, &source)?;
    if json {
        let mut value = serde_json::to_value(&result)?;
        if let Some(object) = value.as_object_mut()
            && let Some(status) = &claim_status
        {
            object.insert("claim_status".to_string(), Value::String(status.clone()));
        }
        print_json(&value)?;
    } else {
        println!("Lean 4 verification: {}", status_label_qed(result.qed));
        println!("status: {}", result.status);
        println!("mode: {}", result.mode);
        for declaration in &result.declarations {
            println!(
                "declaration {}: axioms [{}] reported={} ok={}",
                declaration.name,
                declaration.axioms.join(", "),
                declaration.axioms_reported,
                declaration.axioms_ok
            );
        }
        if !result.sorries.is_empty() {
            println!("sorry/admit findings: {}", result.sorries.join("; "));
        }
        if !result.unapproved_axioms.is_empty() {
            println!("unapproved axioms: {}", result.unapproved_axioms.join(", "));
        }
        if let Some(reason) = &result.reason {
            println!("reason: {reason}");
        }
    }
    Ok(if result.qed {
        ExitCode::SUCCESS
    } else {
        ExitCode::from(2)
    })
}

fn run_inspect_goals(
    paths: &Paths,
    file: PathBuf,
    timeout_ms: Option<u64>,
    json: bool,
) -> Result<ExitCode, FmathError> {
    let source = read_arg_file(&paths.root, &file, fmath_core::lean::MAX_LEAN_SOURCE_BYTES)?;
    let backend = LeanBackend::for_workspace(&paths.root);
    let result = backend.inspect_goals(&source, timeout_ms)?;
    if json {
        print_json(&result)?;
    } else if result.goals.is_empty() {
        println!("no goals found");
        if let Some(note) = &result.note {
            println!("note: {note}");
        }
    } else {
        for (index, goal) in result.goals.iter().enumerate() {
            println!("goal {}:", index + 1);
            if let Some(case_name) = &goal.case_name {
                println!("  case {case_name}");
            }
            for hypothesis in &goal.hypotheses {
                println!("  {hypothesis}");
            }
            println!("  ⊢ {}", goal.target);
        }
    }
    Ok(ExitCode::SUCCESS)
}

fn promote_smt_if_requested(
    paths: &Paths,
    claim_id: Option<i64>,
    result: &fmath_core::SmtResult,
    script: &str,
) -> Result<Option<String>, FmathError> {
    let Some(claim_id) = claim_id else {
        return Ok(None);
    };
    let mut ledger = Ledger::open(&paths.ledger)?;
    let attempt = ledger.record_smt_attempt(claim_id, result, script)?;
    let current = ledger
        .get_claim(claim_id)?
        .ok_or_else(|| FmathError::Ledger(format!("unknown claim {claim_id}")))?;
    let claim = if result.qed && current.status != ClaimStatus::QedFormal {
        ledger.update_claim(
            claim_id,
            UpdateClaim {
                status: Some(ClaimStatus::SmtUnsat),
                method: Some("z3".to_string()),
                proof: Some(script.to_string()),
                attempt_id: Some(attempt.id),
                ..UpdateClaim::default()
            },
        )?
    } else {
        current
    };
    Ok(Some(claim.status.to_string()))
}

fn run_verify_smt(
    paths: &Paths,
    file: PathBuf,
    timeout_ms: Option<u64>,
    memory_mb: Option<u64>,
    claim_id: Option<i64>,
    json: bool,
) -> Result<ExitCode, FmathError> {
    let script = read_arg_file(&paths.root, &file, fmath_core::smt::MAX_SMT_SCRIPT_BYTES)?;
    let backend = Z3Backend::from_env();
    let result = backend.check_script(
        &script,
        &SmtCheckOptions {
            timeout_ms,
            memory_mb,
        },
    )?;
    let claim_status = promote_smt_if_requested(paths, claim_id, &result, &script)?;
    if json {
        let mut value = serde_json::to_value(&result)?;
        if let Some(object) = value.as_object_mut()
            && let Some(status) = &claim_status
        {
            object.insert("claim_status".to_string(), Value::String(status.clone()));
        }
        print_json(&value)?;
    } else {
        println!("Z3 SMT check: {}", result.status);
        println!("statuses: {}", result.statuses.join(", "));
        if let Some(model) = &result.model {
            println!(
                "model bindings: {}",
                serde_json::to_string(&model.bindings)?
            );
        }
        if let Some(reason) = &result.reason {
            println!("reason: {reason}");
        }
    }
    Ok(match result.status.as_str() {
        "sat" | "unsat" | "unknown" => ExitCode::SUCCESS,
        _ => ExitCode::from(2),
    })
}

fn run_ledger(paths: &Paths, command: LedgerCommand) -> Result<ExitCode, FmathError> {
    match command {
        LedgerCommand::Add {
            statement,
            title,
            assumptions,
            json,
        } => {
            let mut ledger = Ledger::open(&paths.ledger)?;
            let claim = ledger.add_claim(NewClaim {
                title,
                statement,
                assumptions,
            })?;
            if json {
                print_json(&claim)?;
            } else {
                println!("claim #{} added ({})", claim.id, claim.status);
            }
        }
        LedgerCommand::List { json } => {
            let ledger = Ledger::open(&paths.ledger)?;
            let claims = ledger.list_claims()?;
            if json {
                print_json(&claims)?;
            } else if claims.is_empty() {
                println!("no claims recorded");
            } else {
                for claim in claims {
                    println!(
                        "#{} [{}] {} :: {}",
                        claim.id,
                        claim.status,
                        claim.title.as_deref().unwrap_or("-"),
                        claim.statement.replace('\n', " ")
                    );
                }
            }
        }
        LedgerCommand::Summary { json } => {
            let ledger = Ledger::open(&paths.ledger)?;
            let summary = ledger.summary()?;
            if json {
                print_json(&summary)?;
            } else {
                println!("claims: {}", summary.total_claims);
                println!("attempts: {}", summary.total_attempts);
                for (status, count) in &summary.by_status {
                    println!("{status}: {count}");
                }
            }
        }
        LedgerCommand::Update {
            id,
            status,
            method,
            proof,
            counterexample,
            goal_state,
            attempt_id,
            json,
        } => {
            let mut ledger = Ledger::open(&paths.ledger)?;
            let parsed_status = ClaimStatus::parse(&status)?;
            let counterexample = match counterexample {
                Some(text) => Some(serde_json::from_str::<Value>(&text).map_err(|error| {
                    FmathError::Validation(format!("invalid counterexample JSON: {error}"))
                })?),
                None => None,
            };
            let claim = ledger.update_claim(
                id,
                UpdateClaim {
                    status: Some(parsed_status),
                    method,
                    proof,
                    counterexample,
                    goal_state,
                    transcript: None,
                    attempt_id,
                },
            )?;
            if json {
                print_json(&claim)?;
            } else {
                println!("claim #{} updated ({})", claim.id, claim.status);
            }
        }
        LedgerCommand::Export { format, output } => {
            let ledger = Ledger::open(&paths.ledger)?;
            let report = ledger.export_report(ReportFormat::parse(&format)?)?;
            if let Some(output) = output {
                if let Some(parent) = output.parent()
                    && !parent.as_os_str().is_empty()
                {
                    std::fs::create_dir_all(parent)
                        .map_err(|error| FmathError::Io(error.to_string()))?;
                }
                std::fs::write(&output, report.content.as_bytes())
                    .map_err(|error| FmathError::Io(error.to_string()))?;
                println!(
                    "wrote {} bytes to {} (sha256 {})",
                    report.bytes,
                    output.display(),
                    report.sha256
                );
            } else {
                print!("{}", report.content);
            }
        }
    }
    Ok(ExitCode::SUCCESS)
}

fn run_matrix(command: MatrixCommand) -> Result<ExitCode, FmathError> {
    match command {
        MatrixCommand::Det { matrix, json } => {
            let value = Matrix::from_json(&matrix)?.determinant()?;
            if json {
                print_json(&serde_json::json!({"determinant": value.to_string()}))?;
            } else {
                println!("{value}");
            }
        }
        MatrixCommand::Mul { left, right, json } => {
            let product = Matrix::from_json(&left)?.multiply(&Matrix::from_json(&right)?)?;
            let rows: Vec<Vec<String>> = (0..product.rows())
                .map(|row| {
                    (0..product.cols())
                        .map(|col| {
                            product
                                .get(row, col)
                                .map(ToString::to_string)
                                .unwrap_or_default()
                        })
                        .collect()
                })
                .collect();
            if json {
                print_json(&serde_json::json!({"rows": rows}))?;
            } else {
                println!("{}", serde_json::to_string(&rows)?);
            }
        }
        MatrixCommand::Trace { matrix, json } => {
            let value = Matrix::from_json(&matrix)?.trace()?;
            if json {
                print_json(&serde_json::json!({"trace": value.to_string()}))?;
            } else {
                println!("{value}");
            }
        }
    }
    Ok(ExitCode::SUCCESS)
}

fn run_stats(
    values: Vec<String>,
    lower: Option<String>,
    upper: Option<String>,
    json: bool,
) -> Result<ExitCode, FmathError> {
    let parsed: Result<Vec<Rational>, _> =
        values.iter().map(|value| Rational::parse(value)).collect();
    let parsed = parsed?;
    let summary = compute_stats(&parsed)?;
    let bounds = if lower.is_some() || upper.is_some() {
        let lower = lower.as_deref().map(Rational::parse).transpose()?;
        let upper = upper.as_deref().map(Rational::parse).transpose()?;
        Some(check_values_bounds(
            &parsed,
            lower.as_ref(),
            upper.as_ref(),
        )?)
    } else {
        None
    };
    if json {
        print_json(&serde_json::json!({"summary": summary, "bounds": bounds}))?;
    } else {
        println!("count: {}", summary.count);
        println!("mean: {}", summary.mean);
        println!("median: {}", summary.median);
        println!("min: {}", summary.min);
        println!("max: {}", summary.max);
        println!("variance (population): {}", summary.variance_population);
        if let Some(sample) = &summary.variance_sample {
            println!("variance (sample): {sample}");
        }
        if let Some(bounds) = bounds {
            println!(
                "bounds: within={} violations={:?}",
                bounds.within_bounds, bounds.violations
            );
        }
    }
    Ok(ExitCode::SUCCESS)
}

fn run_bounds(
    expression: String,
    domains: Vec<String>,
    lower: Option<String>,
    upper: Option<String>,
    json: bool,
) -> Result<ExitCode, FmathError> {
    let parsed = parse_domains(&domains)?;
    let lower = lower.as_deref().map(Rational::parse).transpose()?;
    let upper = upper.as_deref().map(Rational::parse).transpose()?;
    let result = check_bounds(&expression, &parsed, lower, upper)?;
    if json {
        print_json(&result)?;
    } else {
        println!("bounds: {}", result.status);
        println!(
            "interval: [{} , {}]",
            result.interval.lo, result.interval.hi
        );
        if let Some(counterexample) = &result.counterexample {
            println!("counterexample: {counterexample:?}");
        }
    }
    Ok(ExitCode::SUCCESS)
}

fn run_panel(
    paths: &Paths,
    kind: String,
    view: Option<String>,
    claim_id: Option<i64>,
) -> Result<ExitCode, FmathError> {
    let kind = kind.parse::<PanelKind>()?;
    let view = match view {
        Some(view) => view.parse::<TableView>()?,
        None => TableView::Ledger,
    };
    let doctor = DoctorReport::detect(&paths.root, &paths.ledger);
    let ledger = Ledger::open(&paths.ledger)?;
    let value = build_panel(kind, view, claim_id, &ledger, &doctor)?;
    fmath_core::validate_panel_value(kind, &value)?;
    println!("{}", serde_json::to_string(&value)?);
    Ok(ExitCode::SUCCESS)
}

fn run_mcp(paths: &Paths) -> Result<ExitCode, FmathError> {
    let server = FmathMcpServer::new(&paths.root, &paths.ledger)?;
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|error| FmathError::Io(format!("tokio runtime failed: {error}")))?;
    runtime
        .block_on(serve_stdio(server))
        .map_err(|error| FmathError::Io(error.to_string()))?;
    Ok(ExitCode::SUCCESS)
}

fn dispatch(cli: Cli) -> Result<ExitCode, FmathError> {
    let paths = resolve_paths(&cli)?;
    match cli.command {
        Command::Doctor { json } => run_doctor(&paths, json),
        Command::Eval {
            expression,
            variables,
            json,
        } => run_eval(&paths, expression, variables, json),
        Command::CheckEquiv {
            lhs,
            rhs,
            use_sympy,
            json,
        } => run_check_equiv(lhs, rhs, use_sympy, json),
        Command::VerifyLean {
            file,
            timeout_ms,
            claim_id,
            approved_axioms,
            json,
        } => run_verify_lean(&paths, file, timeout_ms, claim_id, approved_axioms, json),
        Command::InspectGoals {
            file,
            timeout_ms,
            json,
        } => run_inspect_goals(&paths, file, timeout_ms, json),
        Command::VerifySmt {
            file,
            timeout_ms,
            memory_mb,
            claim_id,
            json,
        } => run_verify_smt(&paths, file, timeout_ms, memory_mb, claim_id, json),
        Command::Ledger { command } => run_ledger(&paths, command),
        Command::Matrix { command } => run_matrix(command),
        Command::Stats {
            values,
            lower,
            upper,
            json,
        } => run_stats(values, lower, upper, json),
        Command::Bounds {
            expression,
            domains,
            lower,
            upper,
            json,
        } => run_bounds(expression, domains, lower, upper, json),
        Command::Panel {
            kind,
            view,
            claim_id,
        } => run_panel(&paths, kind, view, claim_id),
        Command::Mcp { command } => match command {
            McpCommand::Serve => run_mcp(&paths),
        },
    }
}

fn main() -> ExitCode {
    let cli = Cli::parse();
    let json_error = matches!(
        &cli.command,
        Command::VerifyLean { json: true, .. }
            | Command::VerifySmt { json: true, .. }
            | Command::Doctor { json: true, .. }
            | Command::Eval { json: true, .. }
            | Command::CheckEquiv { json: true, .. }
            | Command::InspectGoals { json: true, .. }
            | Command::Stats { json: true, .. }
            | Command::Bounds { json: true, .. }
    );
    match dispatch(cli) {
        Ok(code) => code,
        Err(error) => {
            if json_error {
                let payload = serde_json::json!({
                    "ok": false,
                    "error": {
                        "code": fmath_core::code_for(&error),
                        "message": error.to_string(),
                    }
                });
                println!("{payload}");
            } else {
                eprintln!("fmath: {error}");
            }
            ExitCode::from(1)
        }
    }
}
