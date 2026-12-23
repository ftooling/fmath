// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

//! Honest backend and ledger diagnostics (`fmath doctor`).

use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::error::FmathError;
use crate::lean::{LeanAvailability, LeanBackend};
use crate::ledger::Ledger;
use crate::smt::{SmtAvailability, Z3Backend};
use crate::sympy_adapter::{SympyAvailability, SympyBackend};

/// Native exact engine availability.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct NativeAvailability {
    /// Always true: compiled into this binary.
    pub available: bool,
    /// Engine description.
    pub engine: String,
    /// Crate version.
    pub version: String,
}

/// Optional backend availability map.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct DoctorBackends {
    /// Lean 4 / Lake backend.
    pub lean: LeanAvailability,
    /// Z3 SMT-LIB2 backend.
    pub z3: SmtAvailability,
    /// Optional SymPy adapter.
    pub sympy: SympyAvailability,
}

/// Ledger diagnostics.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct DoctorLedger {
    /// Configured ledger path.
    pub path: String,
    /// Whether the ledger opened successfully.
    pub available: bool,
    /// Error detail when opening failed.
    pub detail: Option<String>,
}

/// Complete doctor report.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct DoctorReport {
    /// Report schema version.
    pub schema_version: u32,
    /// fmath version.
    pub fmath_version: String,
    /// Detection timestamp.
    pub timestamp: String,
    /// Native engine status.
    pub native: NativeAvailability,
    /// External backend status.
    pub backends: DoctorBackends,
    /// Ledger status.
    pub ledger: DoctorLedger,
}

impl DoctorReport {
    /// Detect all backends honestly. Missing tools are reported as unavailable,
    /// never inferred from documentation or prior runs.
    #[must_use]
    pub fn detect(workspace: &Path, ledger_path: &Path) -> Self {
        let lean = LeanBackend::for_workspace(workspace).availability();
        let z3 = Z3Backend::from_env().availability();
        let sympy = SympyBackend::from_env().availability();
        let ledger = match Ledger::open(ledger_path) {
            Ok(ledger) => match ledger.summary() {
                Ok(_) => DoctorLedger {
                    path: ledger_path.to_string_lossy().into_owned(),
                    available: true,
                    detail: None,
                },
                Err(error) => DoctorLedger {
                    path: ledger_path.to_string_lossy().into_owned(),
                    available: false,
                    detail: Some(error.to_string()),
                },
            },
            Err(error) => DoctorLedger {
                path: ledger_path.to_string_lossy().into_owned(),
                available: false,
                detail: Some(error.to_string()),
            },
        };
        Self {
            schema_version: 1,
            fmath_version: env!("CARGO_PKG_VERSION").to_string(),
            timestamp: jiff::Timestamp::now().to_string(),
            native: NativeAvailability {
                available: true,
                engine: "fmath-core exact rational, polynomial, interval and ledger engine"
                    .to_string(),
                version: env!("CARGO_PKG_VERSION").to_string(),
            },
            backends: DoctorBackends { lean, z3, sympy },
            ledger,
        }
    }

    /// Convert to JSON value.
    ///
    /// # Errors
    ///
    /// Returns serialization errors.
    pub fn to_json(&self) -> Result<serde_json::Value, FmathError> {
        Ok(serde_json::to_value(self)?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn doctor_reports_native_and_never_panics_on_missing_tools() {
        let dir = tempfile::tempdir().expect("tempdir");
        let ledger = dir.path().join("ledger.sqlite");
        let report = DoctorReport::detect(dir.path(), &ledger);
        assert!(report.native.available);
        assert_eq!(report.schema_version, 1);
        assert!(report.ledger.available);
        assert_eq!(report.backends.lean.backend, "lean");
        assert_eq!(report.backends.z3.backend, "z3");
        assert_eq!(report.backends.sympy.backend, "sympy");
        let json = report.to_json().expect("json");
        assert_eq!(json["native"]["available"], true);
        assert!(json["backends"]["lean"].get("available").is_some());
    }
}
