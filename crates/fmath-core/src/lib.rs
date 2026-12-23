// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

//! Native deterministic math, proof ledger and formal backend adapters for
//! `fmath` / `fcode`.
//!
//! The crate is offline-first: exact arithmetic, symbolic equivalence checking,
//! counterexample search, interval bounds, matrix/statistics helpers and the
//! SQLite ledger work without Lean, Z3 or Python. External backends are honest
//! optional adapters that report availability and never fabricate a proof.

pub mod bigint;
pub mod doctor;
pub mod equiv;
pub mod error;
pub mod expr;
pub mod interval;
pub mod lean;
pub mod ledger;
pub mod matrix;
pub mod panel;
pub mod poly;
pub mod rational;
pub mod run;
pub mod sexpr;
pub mod smt;
pub mod stats;
pub mod sympy_adapter;

pub use bigint::BigInt;
pub use doctor::DoctorReport;
pub use equiv::{
    Counterexample, EquivalenceOptions, EquivalenceResult, ExactEvalResult, SpotCheckResult,
    check_equivalence, evaluate_exact, spot_check,
};
pub use error::{FmathError, code_for};
pub use expr::{Expr, Func};
pub use interval::{BoundsResult, Interval, check_bounds, eval_interval};
pub use lean::{
    DEFAULT_APPROVED_AXIOMS, GoalInspectionResult, LeanAvailability, LeanBackend, LeanCheckOptions,
    LeanCheckResult, LeanConfig, LeanDeclarationResult, LeanGoal,
};
pub use ledger::{
    Claim, ClaimStatus, ExportedReport, Ledger, LedgerSummary, NewClaim, ProofAttempt,
    ReportFormat, UpdateClaim, transcript_is_lean_qed, transcript_is_smt_unsat,
};
pub use matrix::Matrix;
pub use panel::{
    MAX_PANEL_JSON_BYTES, PANEL_SCHEMA_VERSION, PanelKind, TableView, build_panel,
    validate_panel_value,
};
pub use poly::{Poly, RationalFunction};
pub use rational::Rational;
pub use smt::{SmtAvailability, SmtCheckOptions, SmtConfig, SmtModel, SmtResult, Z3Backend};
pub use stats::{StatsBoundsResult, StatsSummary, check_values_bounds, compute_stats};
pub use sympy_adapter::{SympyAvailability, SympyBackend, SympyConfig, SympyOutcome};

/// Crate version reported by `math_doctor`.
pub const VERSION: &str = env!("CARGO_PKG_VERSION");
