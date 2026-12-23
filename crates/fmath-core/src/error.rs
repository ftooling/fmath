// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

//! Typed error surface for the native math core, backends and ledger.

use thiserror::Error;

/// Stable error code used by MCP structured errors and the CLI.
pub fn code_for(error: &FmathError) -> &'static str {
    match error {
        FmathError::Parse(_) => "parse_error",
        FmathError::Eval(_) => "eval_error",
        FmathError::DivisionByZero => "division_by_zero",
        FmathError::MissingVariable(_) => "missing_variable",
        FmathError::UnsupportedExact(_) => "unsupported_exact",
        FmathError::LimitExceeded(_) => "limit_exceeded",
        FmathError::BackendUnavailable { .. } => "backend_unavailable",
        FmathError::BackendFailed { .. } => "backend_failed",
        FmathError::Timeout { .. } => "timeout",
        FmathError::Ledger(_) => "ledger_error",
        FmathError::LedgerInvariant(_) => "ledger_invariant",
        FmathError::Io(_) => "io_error",
        FmathError::Serialization(_) => "serialization_error",
        FmathError::Validation(_) => "validation_error",
        FmathError::Spawn { .. } => "spawn_error",
        FmathError::Sympy(_) => "sympy_error",
    }
}

/// Every failure mode of `fmath-core`.
#[derive(Debug, Clone, Error)]
pub enum FmathError {
    /// Expression, rational, matrix or SMT input could not be parsed.
    #[error("parse error: {0}")]
    Parse(String),
    /// Evaluation failed for a mathematical reason.
    #[error("evaluation error: {0}")]
    Eval(String),
    /// Division by zero or a zero denominator polynomial/interval.
    #[error("division by zero")]
    DivisionByZero,
    /// An expression referenced a variable with no binding.
    #[error("missing variable: {0}")]
    MissingVariable(String),
    /// Exact evaluation does not support this function or non-integer exponent.
    #[error("unsupported exact operation: {0}")]
    UnsupportedExact(String),
    /// An input, output or intermediate object exceeded a documented bound.
    #[error("limit exceeded: {0}")]
    LimitExceeded(String),
    /// An optional external backend is not installed or not runnable.
    #[error("backend {backend} is unavailable: {reason}")]
    BackendUnavailable {
        /// Backend name (`lean`, `z3`, `sympy`).
        backend: String,
        /// Human-readable reason.
        reason: String,
    },
    /// An external backend exited abnormally or returned malformed output.
    #[error("backend {backend} failed: {message}")]
    BackendFailed {
        /// Backend name.
        backend: String,
        /// Human-readable failure.
        message: String,
    },
    /// An external backend exceeded its wall-clock budget.
    #[error("backend {backend} timed out after {timeout_ms} ms")]
    Timeout {
        /// Backend name.
        backend: String,
        /// Timeout in milliseconds.
        timeout_ms: u64,
    },
    /// SQLite ledger failure.
    #[error("ledger error: {0}")]
    Ledger(String),
    /// The ledger refused an invalid or unverified status transition.
    #[error("ledger invariant violated: {0}")]
    LedgerInvariant(String),
    /// Filesystem failure.
    #[error("I/O error: {0}")]
    Io(String),
    /// JSON serialization failure.
    #[error("serialization error: {0}")]
    Serialization(String),
    /// Caller input failed validation.
    #[error("validation error: {0}")]
    Validation(String),
    /// A child process could not be spawned.
    #[error("failed to spawn {program}: {message}")]
    Spawn {
        /// Program path.
        program: String,
        /// OS error text.
        message: String,
    },
    /// SymPy adapter error.
    #[error("sympy error: {0}")]
    Sympy(String),
}

impl From<std::io::Error> for FmathError {
    fn from(error: std::io::Error) -> Self {
        Self::Io(error.to_string())
    }
}

impl From<serde_json::Error> for FmathError {
    fn from(error: serde_json::Error) -> Self {
        Self::Serialization(error.to_string())
    }
}

impl From<rusqlite::Error> for FmathError {
    fn from(error: rusqlite::Error) -> Self {
        Self::Ledger(error.to_string())
    }
}
