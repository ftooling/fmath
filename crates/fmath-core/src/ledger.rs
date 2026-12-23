// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

//! SQLite proof and verification ledger with fail-closed status invariants.

use std::collections::BTreeMap;
use std::fmt;
use std::path::Path;
use std::str::FromStr;

use rusqlite::types::Type;
use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};

use crate::error::FmathError;
use crate::lean::LeanCheckResult;
use crate::smt::SmtResult;

const MAX_STATEMENT_BYTES: usize = 64 * 1024;
const MAX_TITLE_BYTES: usize = 512;
const MAX_ASSUMPTIONS: usize = 64;
const MAX_ASSUMPTION_BYTES: usize = 4 * 1024;
const MAX_PROOF_BYTES: usize = 512 * 1024;
const MAX_METHOD_BYTES: usize = 256;
const MAX_GOAL_STATE_BYTES: usize = 64 * 1024;
const MAX_COUNTEREXAMPLE_BYTES: usize = 64 * 1024;
const MAX_TRANSCRIPT_BYTES: usize = 512 * 1024;

fn now_rfc3339() -> String {
    jiff::Timestamp::now().to_string()
}

fn sha256_hex(bytes: &[u8]) -> String {
    let digest = Sha256::digest(bytes);
    let mut output = String::with_capacity(64);
    for byte in digest {
        use std::fmt::Write as _;
        let _ = write!(output, "{byte:02x}");
    }
    output
}

/// Claim verification status.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ClaimStatus {
    /// Recorded but not checked.
    Unverified,
    /// Checked numerically or with the native exact engine only.
    CheckedNumeric,
    /// An SMT-LIB2 proof obligation was discharged (`unsat`).
    SmtUnsat,
    /// A Lean 4 proof passed the fail-closed kernel/axiom gate.
    QedFormal,
    /// Refuted by a concrete counterexample.
    Refuted,
}

impl ClaimStatus {
    /// All statuses in canonical order.
    pub const ALL: [Self; 5] = [
        Self::Unverified,
        Self::CheckedNumeric,
        Self::SmtUnsat,
        Self::QedFormal,
        Self::Refuted,
    ];

    /// Stable database/wire string.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Unverified => "unverified",
            Self::CheckedNumeric => "checked_numeric",
            Self::SmtUnsat => "smt_unsat",
            Self::QedFormal => "qed_formal",
            Self::Refuted => "refuted",
        }
    }

    /// Parse a status string.
    ///
    /// # Errors
    ///
    /// Returns [`FmathError::Validation`] for unknown values.
    pub fn parse(value: &str) -> Result<Self, FmathError> {
        match value.trim() {
            "unverified" => Ok(Self::Unverified),
            "checked_numeric" => Ok(Self::CheckedNumeric),
            "smt_unsat" => Ok(Self::SmtUnsat),
            "qed_formal" => Ok(Self::QedFormal),
            "refuted" => Ok(Self::Refuted),
            other => Err(FmathError::Validation(format!(
                "unknown claim status `{other}`"
            ))),
        }
    }
}

impl fmt::Display for ClaimStatus {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for ClaimStatus {
    type Err = FmathError;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        Self::parse(value)
    }
}

/// One tracked theorem, claim or verification target.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Claim {
    /// Autoincrement identifier.
    pub id: i64,
    /// Optional short title.
    pub title: Option<String>,
    /// Exact statement or claim text.
    pub statement: String,
    /// Explicit assumptions.
    pub assumptions: Vec<String>,
    /// Current verification status.
    pub status: ClaimStatus,
    /// Last method/backend associated with the status.
    pub method: Option<String>,
    /// Proof source or SMT script, when attached.
    pub proof: Option<String>,
    /// Structured counterexample, when refuted.
    pub counterexample: Option<Value>,
    /// Latest recorded goal state.
    pub goal_state: Option<String>,
    /// Reproducible transcript for the latest verified attempt.
    pub transcript: Option<Value>,
    /// Latest proof attempt id linked to this claim.
    pub latest_attempt_id: Option<i64>,
    /// Creation timestamp (RFC 3339).
    pub created_at: String,
    /// Last update timestamp (RFC 3339).
    pub updated_at: String,
}

/// Input for adding a claim.
#[derive(Debug, Clone, Default)]
pub struct NewClaim {
    /// Optional title.
    pub title: Option<String>,
    /// Statement text.
    pub statement: String,
    /// Explicit assumptions.
    pub assumptions: Vec<String>,
}

/// Partial update for an existing claim.
#[derive(Debug, Clone, Default)]
pub struct UpdateClaim {
    /// New status.
    pub status: Option<ClaimStatus>,
    /// Method/backend label.
    pub method: Option<String>,
    /// Proof source or script.
    pub proof: Option<String>,
    /// Counterexample JSON; `Value::Null` clears it.
    pub counterexample: Option<Value>,
    /// Goal state text.
    pub goal_state: Option<String>,
    /// Transcript JSON; ignored for verified proof statuses in favor of the
    /// stored proof attempt transcript.
    pub transcript: Option<Value>,
    /// Proof attempt id required to promote to `qed_formal` or `smt_unsat`.
    pub attempt_id: Option<i64>,
}

/// One stored proof attempt.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ProofAttempt {
    /// Attempt identifier.
    pub id: i64,
    /// Owning claim id.
    pub claim_id: i64,
    /// Backend identifier (`lean`, `z3`, ...).
    pub backend: String,
    /// Backend result status.
    pub status: String,
    /// Whether the backend discharged the proof obligation.
    pub qed: bool,
    /// SHA-256 of the proof input.
    pub input_sha256: String,
    /// Full bounded backend transcript.
    pub transcript: Value,
    /// Backend duration in milliseconds.
    pub duration_ms: u64,
    /// Creation timestamp.
    pub created_at: String,
}

/// Aggregate ledger summary.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LedgerSummary {
    /// Total claims.
    pub total_claims: u64,
    /// Total proof attempts.
    pub total_attempts: u64,
    /// Counts for every status, including zeros.
    pub by_status: BTreeMap<String, u64>,
    /// Count of `qed_formal` claims.
    pub qed_formal: u64,
    /// Count of `smt_unsat` claims.
    pub smt_unsat: u64,
    /// Count of `refuted` claims.
    pub refuted: u64,
    /// Count of `checked_numeric` claims.
    pub checked_numeric: u64,
    /// Count of `unverified` claims.
    pub unverified: u64,
    /// Latest claim update, if any.
    pub latest_updated_at: Option<String>,
}

/// Export format.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReportFormat {
    /// One JSON object.
    Json,
    /// Newline-delimited JSON records.
    Jsonl,
    /// Markdown report.
    Markdown,
}

impl ReportFormat {
    /// Parse a format name.
    ///
    /// # Errors
    ///
    /// Returns a validation error for unknown formats.
    pub fn parse(value: &str) -> Result<Self, FmathError> {
        match value.trim().to_ascii_lowercase().as_str() {
            "json" => Ok(Self::Json),
            "jsonl" | "ndjson" => Ok(Self::Jsonl),
            "markdown" | "md" => Ok(Self::Markdown),
            other => Err(FmathError::Validation(format!(
                "unknown report format `{other}`"
            ))),
        }
    }

    /// Canonical format name.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Json => "json",
            Self::Jsonl => "jsonl",
            Self::Markdown => "markdown",
        }
    }
}

struct NewAttempt<'a> {
    claim_id: i64,
    backend: &'a str,
    status: &'a str,
    qed: bool,
    input_sha256: &'a str,
    transcript: &'a Value,
    duration_ms: u64,
}

/// Generated proof report.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExportedReport {
    /// Report format.
    pub format: String,
    /// Generation timestamp.
    pub generated_at: String,
    /// Rendered report content.
    pub content: String,
    /// Byte length of `content`.
    pub bytes: usize,
    /// SHA-256 of `content`.
    pub sha256: String,
}

/// SQLite ledger handle.
pub struct Ledger {
    conn: Connection,
}

impl fmt::Debug for Ledger {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Ledger").finish_non_exhaustive()
    }
}

impl Ledger {
    /// Open or create a ledger database file. The special path `:memory:` creates
    /// an in-memory database.
    ///
    /// # Errors
    ///
    /// Returns I/O or SQLite errors.
    pub fn open(path: &Path) -> Result<Self, FmathError> {
        let conn = if path.as_os_str() == ":memory:" {
            Connection::open_in_memory()?
        } else {
            if let Some(parent) = path.parent()
                && !parent.as_os_str().is_empty()
            {
                std::fs::create_dir_all(parent)
                    .map_err(|error| FmathError::Io(error.to_string()))?;
            }
            let conn = Connection::open(path)?;
            let _ = conn.execute_batch("PRAGMA journal_mode = WAL; PRAGMA synchronous = NORMAL;");
            conn
        };
        let ledger = Self { conn };
        ledger.configure()?;
        Ok(ledger)
    }

    /// Open an in-memory ledger for tests.
    ///
    /// # Errors
    ///
    /// Returns SQLite errors.
    pub fn open_in_memory() -> Result<Self, FmathError> {
        let ledger = Self {
            conn: Connection::open_in_memory()?,
        };
        ledger.configure()?;
        Ok(ledger)
    }

    fn configure(&self) -> Result<(), FmathError> {
        self.conn
            .execute_batch("PRAGMA foreign_keys = ON; PRAGMA busy_timeout = 5000;")?;
        self.conn.execute_batch(
            r#"
            CREATE TABLE IF NOT EXISTS claims (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                title TEXT,
                statement TEXT NOT NULL,
                assumptions TEXT NOT NULL DEFAULT '[]',
                status TEXT NOT NULL DEFAULT 'unverified'
                    CHECK (status IN ('unverified','checked_numeric','smt_unsat','qed_formal','refuted')),
                method TEXT,
                proof TEXT,
                counterexample TEXT,
                goal_state TEXT,
                transcript TEXT,
                latest_attempt_id INTEGER,
                created_at TEXT NOT NULL,
                updated_at TEXT NOT NULL
            );
            CREATE TABLE IF NOT EXISTS proof_attempts (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                claim_id INTEGER NOT NULL REFERENCES claims(id) ON DELETE CASCADE,
                backend TEXT NOT NULL,
                status TEXT NOT NULL,
                qed INTEGER NOT NULL CHECK (qed IN (0,1)),
                input_sha256 TEXT NOT NULL,
                transcript TEXT NOT NULL,
                duration_ms INTEGER NOT NULL DEFAULT 0,
                created_at TEXT NOT NULL
            );
            CREATE INDEX IF NOT EXISTS idx_attempts_claim ON proof_attempts(claim_id);
            "#,
        )?;
        Ok(())
    }

    fn parse_json_column<T: serde::de::DeserializeOwned>(
        raw: String,
        column: usize,
    ) -> rusqlite::Result<T> {
        serde_json::from_str(&raw).map_err(|error| {
            rusqlite::Error::FromSqlConversionFailure(column, Type::Text, Box::new(error))
        })
    }

    fn claim_from_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<Claim> {
        let assumptions_raw: String = row.get(3)?;
        let status_raw: String = row.get(4)?;
        let counterexample_raw: Option<String> = row.get(7)?;
        let transcript_raw: Option<String> = row.get(9)?;
        let status = ClaimStatus::parse(&status_raw).map_err(|error| {
            rusqlite::Error::FromSqlConversionFailure(4, Type::Text, Box::new(error))
        })?;
        let assumptions: Vec<String> = Self::parse_json_column(assumptions_raw, 3)?;
        let counterexample = match counterexample_raw {
            Some(raw) => Some(Self::parse_json_column(raw, 7)?),
            None => None,
        };
        let transcript = match transcript_raw {
            Some(raw) => Some(Self::parse_json_column(raw, 9)?),
            None => None,
        };
        Ok(Claim {
            id: row.get(0)?,
            title: row.get(1)?,
            statement: row.get(2)?,
            assumptions,
            status,
            method: row.get(5)?,
            proof: row.get(6)?,
            counterexample,
            goal_state: row.get(8)?,
            transcript,
            latest_attempt_id: row.get(10)?,
            created_at: row.get(11)?,
            updated_at: row.get(12)?,
        })
    }

    fn attempt_from_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<ProofAttempt> {
        let transcript_raw: String = row.get(6)?;
        let transcript: Value = Self::parse_json_column(transcript_raw, 6)?;
        let qed_int: i64 = row.get(4)?;
        let duration: i64 = row.get(7)?;
        Ok(ProofAttempt {
            id: row.get(0)?,
            claim_id: row.get(1)?,
            backend: row.get(2)?,
            status: row.get(3)?,
            qed: qed_int != 0,
            input_sha256: row.get(5)?,
            transcript,
            duration_ms: u64::try_from(duration).unwrap_or(0),
            created_at: row.get(8)?,
        })
    }

    /// Add a new unverified claim.
    ///
    /// # Errors
    ///
    /// Returns validation errors for empty or oversized input and SQLite errors.
    pub fn add_claim(&mut self, input: NewClaim) -> Result<Claim, FmathError> {
        let statement = input.statement.trim().to_string();
        if statement.is_empty() {
            return Err(FmathError::Validation(
                "claim statement must not be empty".to_string(),
            ));
        }
        if statement.len() > MAX_STATEMENT_BYTES {
            return Err(FmathError::LimitExceeded(format!(
                "claim statement exceeds {MAX_STATEMENT_BYTES} bytes"
            )));
        }
        let title = input
            .title
            .map(|title| title.trim().to_string())
            .filter(|title| !title.is_empty());
        if title
            .as_ref()
            .is_some_and(|title| title.len() > MAX_TITLE_BYTES)
        {
            return Err(FmathError::LimitExceeded(format!(
                "claim title exceeds {MAX_TITLE_BYTES} bytes"
            )));
        }
        if input.assumptions.len() > MAX_ASSUMPTIONS {
            return Err(FmathError::LimitExceeded(format!(
                "claim declares more than {MAX_ASSUMPTIONS} assumptions"
            )));
        }
        let mut assumptions = Vec::with_capacity(input.assumptions.len());
        for assumption in input.assumptions {
            let trimmed = assumption.trim().to_string();
            if trimmed.len() > MAX_ASSUMPTION_BYTES {
                return Err(FmathError::LimitExceeded(format!(
                    "assumption exceeds {MAX_ASSUMPTION_BYTES} bytes"
                )));
            }
            assumptions.push(trimmed);
        }
        let assumptions_json = serde_json::to_string(&assumptions)?;
        let now = now_rfc3339();
        self.conn.execute(
            "INSERT INTO claims (title, statement, assumptions, status, created_at, updated_at)
             VALUES (?1, ?2, ?3, 'unverified', ?4, ?4)",
            params![title, statement, assumptions_json, now],
        )?;
        let id = self.conn.last_insert_rowid();
        self.get_claim(id)?
            .ok_or_else(|| FmathError::Ledger("inserted claim disappeared".to_string()))
    }

    /// Fetch one claim by id.
    ///
    /// # Errors
    ///
    /// Returns SQLite or JSON conversion errors.
    pub fn get_claim(&self, id: i64) -> Result<Option<Claim>, FmathError> {
        let claim = self
            .conn
            .query_row(
                "SELECT id, title, statement, assumptions, status, method, proof,
                        counterexample, goal_state, transcript, latest_attempt_id,
                        created_at, updated_at
                 FROM claims WHERE id = ?1",
                params![id],
                Self::claim_from_row,
            )
            .optional()?;
        Ok(claim)
    }

    /// List all claims ordered by id.
    ///
    /// # Errors
    ///
    /// Returns SQLite or JSON conversion errors.
    pub fn list_claims(&self) -> Result<Vec<Claim>, FmathError> {
        let mut statement = self.conn.prepare(
            "SELECT id, title, statement, assumptions, status, method, proof,
                    counterexample, goal_state, transcript, latest_attempt_id,
                    created_at, updated_at
             FROM claims ORDER BY id ASC",
        )?;
        let rows = statement.query_map([], Self::claim_from_row)?;
        let mut claims = Vec::new();
        for row in rows {
            claims.push(row?);
        }
        Ok(claims)
    }

    /// Record a Lean proof attempt for a claim. A result that claims QED but
    /// whose transcript fails the fail-closed gate is rejected as an invariant
    /// error instead of being stored as verified.
    ///
    /// # Errors
    ///
    /// Returns ledger invariant, validation or SQLite errors.
    pub fn record_lean_attempt(
        &mut self,
        claim_id: i64,
        result: &LeanCheckResult,
        source: &str,
    ) -> Result<ProofAttempt, FmathError> {
        let transcript = serde_json::to_value(result)?;
        if result.qed && !transcript_is_lean_qed(&transcript) {
            return Err(FmathError::LedgerInvariant(
                "Lean result claimed QED but transcript failed the fail-closed gate".to_string(),
            ));
        }
        let qed = result.qed && transcript_is_lean_qed(&transcript);
        self.insert_attempt(NewAttempt {
            claim_id,
            backend: "lean",
            status: &result.status,
            qed,
            input_sha256: &sha256_hex(source.as_bytes()),
            transcript: &transcript,
            duration_ms: result.duration_ms,
        })
    }

    /// Record an SMT proof attempt for a claim.
    ///
    /// # Errors
    ///
    /// Returns ledger invariant, validation or SQLite errors.
    pub fn record_smt_attempt(
        &mut self,
        claim_id: i64,
        result: &SmtResult,
        script: &str,
    ) -> Result<ProofAttempt, FmathError> {
        let transcript = serde_json::to_value(result)?;
        if result.qed && !transcript_is_smt_unsat(&transcript) {
            return Err(FmathError::LedgerInvariant(
                "SMT result claimed QED but transcript failed the fail-closed gate".to_string(),
            ));
        }
        let qed = result.qed && transcript_is_smt_unsat(&transcript);
        self.insert_attempt(NewAttempt {
            claim_id,
            backend: "z3",
            status: &result.status,
            qed,
            input_sha256: &sha256_hex(script.as_bytes()),
            transcript: &transcript,
            duration_ms: result.duration_ms,
        })
    }

    fn insert_attempt(&mut self, attempt: NewAttempt<'_>) -> Result<ProofAttempt, FmathError> {
        let NewAttempt {
            claim_id,
            backend,
            status,
            qed,
            input_sha256,
            transcript,
            duration_ms,
        } = attempt;
        if self.get_claim(claim_id)?.is_none() {
            return Err(FmathError::Ledger(format!(
                "cannot record attempt for unknown claim {claim_id}"
            )));
        }
        let transcript_json = serde_json::to_string(transcript)?;
        let now = now_rfc3339();
        let duration_i64 = i64::try_from(duration_ms).unwrap_or(i64::MAX);
        self.conn.execute(
            "INSERT INTO proof_attempts
                (claim_id, backend, status, qed, input_sha256, transcript, duration_ms, created_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
            params![
                claim_id,
                backend,
                status,
                i64::from(qed),
                input_sha256,
                transcript_json,
                duration_i64,
                now
            ],
        )?;
        let id = self.conn.last_insert_rowid();
        self.get_attempt(id)?
            .ok_or_else(|| FmathError::Ledger("inserted attempt disappeared".to_string()))
    }

    /// Fetch one proof attempt.
    ///
    /// # Errors
    ///
    /// Returns SQLite or JSON conversion errors.
    pub fn get_attempt(&self, id: i64) -> Result<Option<ProofAttempt>, FmathError> {
        let attempt = self
            .conn
            .query_row(
                "SELECT id, claim_id, backend, status, qed, input_sha256, transcript,
                        duration_ms, created_at
                 FROM proof_attempts WHERE id = ?1",
                params![id],
                Self::attempt_from_row,
            )
            .optional()?;
        Ok(attempt)
    }

    /// List proof attempts, newest first for UI use.
    ///
    /// # Errors
    ///
    /// Returns SQLite or JSON conversion errors.
    pub fn list_attempts(
        &self,
        claim_id: Option<i64>,
        limit: Option<usize>,
    ) -> Result<Vec<ProofAttempt>, FmathError> {
        let limit_i64 = i64::try_from(limit.unwrap_or(10_000))
            .unwrap_or(i64::MAX)
            .max(1);
        let mut attempts = Vec::new();
        if let Some(claim_id) = claim_id {
            let mut statement = self.conn.prepare(
                "SELECT id, claim_id, backend, status, qed, input_sha256, transcript,
                        duration_ms, created_at
                 FROM proof_attempts WHERE claim_id = ?1 ORDER BY id DESC LIMIT ?2",
            )?;
            let rows = statement.query_map(params![claim_id, limit_i64], Self::attempt_from_row)?;
            for row in rows {
                attempts.push(row?);
            }
        } else {
            let mut statement = self.conn.prepare(
                "SELECT id, claim_id, backend, status, qed, input_sha256, transcript,
                        duration_ms, created_at
                 FROM proof_attempts ORDER BY id DESC LIMIT ?1",
            )?;
            let rows = statement.query_map(params![limit_i64], Self::attempt_from_row)?;
            for row in rows {
                attempts.push(row?);
            }
        }
        Ok(attempts)
    }

    /// List all proof attempts in chronological order for export.
    ///
    /// # Errors
    ///
    /// Returns SQLite or JSON conversion errors.
    pub fn list_all_attempts_chronological(&self) -> Result<Vec<ProofAttempt>, FmathError> {
        let mut statement = self.conn.prepare(
            "SELECT id, claim_id, backend, status, qed, input_sha256, transcript,
                    duration_ms, created_at
             FROM proof_attempts ORDER BY id ASC",
        )?;
        let rows = statement.query_map([], Self::attempt_from_row)?;
        let mut attempts = Vec::new();
        for row in rows {
            attempts.push(row?);
        }
        Ok(attempts)
    }

    /// Update a claim while enforcing fail-closed status invariants.
    ///
    /// `qed_formal` requires a stored Lean attempt whose transcript passes
    /// [`transcript_is_lean_qed`]; `smt_unsat` requires a stored Z3 `unsat`
    /// attempt; `refuted` requires a counterexample; `checked_numeric` requires a
    /// method label.
    ///
    /// # Errors
    ///
    /// Returns [`FmathError::LedgerInvariant`] when an invariant is violated and
    /// [`FmathError::Ledger`] when the claim does not exist.
    pub fn update_claim(
        &mut self,
        claim_id: i64,
        update: UpdateClaim,
    ) -> Result<Claim, FmathError> {
        let current = self
            .get_claim(claim_id)?
            .ok_or_else(|| FmathError::Ledger(format!("unknown claim {claim_id}")))?;
        if let Some(method) = &update.method
            && method.len() > MAX_METHOD_BYTES
        {
            return Err(FmathError::LimitExceeded(format!(
                "method label exceeds {MAX_METHOD_BYTES} bytes"
            )));
        }
        if let Some(goal_state) = &update.goal_state
            && goal_state.len() > MAX_GOAL_STATE_BYTES
        {
            return Err(FmathError::LimitExceeded(format!(
                "goal_state exceeds {MAX_GOAL_STATE_BYTES} bytes"
            )));
        }
        if let Some(counterexample) = &update.counterexample
            && !counterexample.is_null()
            && serde_json::to_vec(counterexample)?.len() > MAX_COUNTEREXAMPLE_BYTES
        {
            return Err(FmathError::LimitExceeded(format!(
                "counterexample JSON exceeds {MAX_COUNTEREXAMPLE_BYTES} bytes"
            )));
        }
        if let Some(transcript) = &update.transcript
            && serde_json::to_vec(transcript)?.len() > MAX_TRANSCRIPT_BYTES
        {
            return Err(FmathError::LimitExceeded(format!(
                "transcript JSON exceeds {MAX_TRANSCRIPT_BYTES} bytes"
            )));
        }
        let explicit_attempt = match update.attempt_id {
            Some(id) => {
                let attempt = self.get_attempt(id)?.ok_or_else(|| {
                    FmathError::LedgerInvariant(format!("proof attempt {id} does not exist"))
                })?;
                if attempt.claim_id != claim_id {
                    return Err(FmathError::LedgerInvariant(format!(
                        "proof attempt {id} belongs to a different claim"
                    )));
                }
                Some(attempt)
            }
            None => None,
        };
        let attempt_id = explicit_attempt
            .as_ref()
            .map(|attempt| attempt.id)
            .or(current.latest_attempt_id);
        let attempt = match &explicit_attempt {
            Some(attempt) => Some(attempt.clone()),
            None => match attempt_id {
                Some(id) => self.get_attempt(id)?,
                None => None,
            },
        };
        let next_status = update.status.unwrap_or(current.status);
        let mut final_method = update.method.clone().or_else(|| current.method.clone());
        let mut final_proof = update.proof.clone().or_else(|| current.proof.clone());
        let final_counterexample = match &update.counterexample {
            Some(Value::Null) => None,
            Some(value) => Some(value.clone()),
            None => current.counterexample.clone(),
        };
        let final_goal_state = update
            .goal_state
            .clone()
            .or_else(|| current.goal_state.clone());
        let mut final_transcript = update
            .transcript
            .clone()
            .or_else(|| current.transcript.clone());

        match next_status {
            ClaimStatus::QedFormal => {
                let attempt = attempt.as_ref().ok_or_else(|| {
                    FmathError::LedgerInvariant(
                        "qed_formal requires a verified Lean proof attempt id".to_string(),
                    )
                })?;
                if attempt.claim_id != claim_id {
                    return Err(FmathError::LedgerInvariant(
                        "proof attempt belongs to a different claim".to_string(),
                    ));
                }
                if attempt.backend != "lean"
                    || !attempt.qed
                    || attempt.status != "qed"
                    || !transcript_is_lean_qed(&attempt.transcript)
                {
                    return Err(FmathError::LedgerInvariant(
                        "qed_formal requires a stored Lean attempt that passed the fail-closed gate"
                            .to_string(),
                    ));
                }
                if let Some(method) = &update.method
                    && method != "lean"
                {
                    return Err(FmathError::LedgerInvariant(
                        "qed_formal method must be `lean`".to_string(),
                    ));
                }
                final_method = Some("lean".to_string());
                final_transcript = Some(attempt.transcript.clone());
                final_proof = Some(update.proof.clone().unwrap_or_else(|| {
                    format!(
                        "verified by Lean proof attempt #{} (input sha256 {})",
                        attempt.id, attempt.input_sha256
                    )
                }));
            }
            ClaimStatus::SmtUnsat => {
                let attempt = attempt.as_ref().ok_or_else(|| {
                    FmathError::LedgerInvariant(
                        "smt_unsat requires a verified Z3 proof attempt id".to_string(),
                    )
                })?;
                if attempt.claim_id != claim_id {
                    return Err(FmathError::LedgerInvariant(
                        "proof attempt belongs to a different claim".to_string(),
                    ));
                }
                if !attempt.backend.starts_with("z3")
                    || !attempt.qed
                    || attempt.status != "unsat"
                    || !transcript_is_smt_unsat(&attempt.transcript)
                {
                    return Err(FmathError::LedgerInvariant(
                        "smt_unsat requires a stored Z3 attempt whose transcript is clean unsat"
                            .to_string(),
                    ));
                }
                if let Some(method) = &update.method
                    && method != "z3"
                {
                    return Err(FmathError::LedgerInvariant(
                        "smt_unsat method must be `z3`".to_string(),
                    ));
                }
                final_method = Some("z3".to_string());
                final_transcript = Some(attempt.transcript.clone());
                final_proof = Some(update.proof.clone().unwrap_or_else(|| {
                    format!(
                        "verified by Z3 proof attempt #{} (input sha256 {})",
                        attempt.id, attempt.input_sha256
                    )
                }));
            }
            ClaimStatus::Refuted => {
                if final_counterexample.as_ref().is_none_or(Value::is_null) {
                    return Err(FmathError::LedgerInvariant(
                        "refuted requires a non-null counterexample".to_string(),
                    ));
                }
            }
            ClaimStatus::CheckedNumeric => {
                let method_ok = final_method
                    .as_deref()
                    .is_some_and(|method| !method.trim().is_empty());
                if !method_ok {
                    return Err(FmathError::LedgerInvariant(
                        "checked_numeric requires a non-empty method label".to_string(),
                    ));
                }
                final_method = final_method.map(|method| method.trim().to_string());
            }
            ClaimStatus::Unverified => {}
        }
        if let Some(proof) = &final_proof
            && proof.len() > MAX_PROOF_BYTES
        {
            return Err(FmathError::LimitExceeded(format!(
                "proof text exceeds {MAX_PROOF_BYTES} bytes"
            )));
        }
        let counterexample_json = final_counterexample
            .as_ref()
            .map(serde_json::to_string)
            .transpose()?;
        let transcript_json = final_transcript
            .as_ref()
            .map(serde_json::to_string)
            .transpose()?;
        let now = now_rfc3339();
        self.conn.execute(
            "UPDATE claims
             SET status = ?1, method = ?2, proof = ?3, counterexample = ?4,
                 goal_state = ?5, transcript = ?6, latest_attempt_id = ?7,
                 updated_at = ?8
             WHERE id = ?9",
            params![
                next_status.as_str(),
                final_method,
                final_proof,
                counterexample_json,
                final_goal_state,
                transcript_json,
                attempt_id,
                now,
                claim_id
            ],
        )?;
        self.get_claim(claim_id)?
            .ok_or_else(|| FmathError::Ledger("updated claim disappeared".to_string()))
    }

    /// Aggregate status summary.
    ///
    /// # Errors
    ///
    /// Returns SQLite errors.
    pub fn summary(&self) -> Result<LedgerSummary, FmathError> {
        let mut by_status = BTreeMap::new();
        for status in ClaimStatus::ALL {
            by_status.insert(status.as_str().to_string(), 0u64);
        }
        let mut statement = self
            .conn
            .prepare("SELECT status, COUNT(*) FROM claims GROUP BY status")?;
        let rows = statement.query_map([], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, i64>(1)?))
        })?;
        for row in rows {
            let (status, count) = row?;
            by_status.insert(status, u64::try_from(count).unwrap_or(0));
        }
        let total_claims: i64 = self
            .conn
            .query_row("SELECT COUNT(*) FROM claims", [], |row| row.get(0))?;
        let total_attempts: i64 =
            self.conn
                .query_row("SELECT COUNT(*) FROM proof_attempts", [], |row| row.get(0))?;
        let latest_updated_at: Option<String> =
            self.conn
                .query_row("SELECT MAX(updated_at) FROM claims", [], |row| row.get(0))?;
        let count = |status: ClaimStatus| by_status.get(status.as_str()).copied().unwrap_or(0);
        Ok(LedgerSummary {
            total_claims: u64::try_from(total_claims).unwrap_or(0),
            total_attempts: u64::try_from(total_attempts).unwrap_or(0),
            qed_formal: count(ClaimStatus::QedFormal),
            smt_unsat: count(ClaimStatus::SmtUnsat),
            refuted: count(ClaimStatus::Refuted),
            checked_numeric: count(ClaimStatus::CheckedNumeric),
            unverified: count(ClaimStatus::Unverified),
            by_status,
            latest_updated_at,
        })
    }

    /// Export a reproducible proof report.
    ///
    /// # Errors
    ///
    /// Returns SQLite or serialization errors.
    pub fn export_report(&self, format: ReportFormat) -> Result<ExportedReport, FmathError> {
        let generated_at = now_rfc3339();
        let summary = self.summary()?;
        let claims = self.list_claims()?;
        let attempts = self.list_all_attempts_chronological()?;
        let content = match format {
            ReportFormat::Json => {
                let payload = serde_json::json!({
                    "schema_version": 1,
                    "generator": "fmath",
                    "generated_at": generated_at,
                    "summary": summary,
                    "claims": claims,
                    "attempts": attempts,
                });
                format!("{}\n", serde_json::to_string_pretty(&payload)?)
            }
            ReportFormat::Jsonl => {
                let mut output = String::new();
                output.push_str(&serde_json::to_string(&serde_json::json!({
                    "type": "meta",
                    "schema_version": 1,
                    "generator": "fmath",
                    "generated_at": generated_at,
                    "summary": summary,
                }))?);
                output.push('\n');
                for claim in &claims {
                    output.push_str(&serde_json::to_string(&serde_json::json!({
                        "type": "claim",
                        "claim": claim,
                    }))?);
                    output.push('\n');
                }
                for attempt in &attempts {
                    output.push_str(&serde_json::to_string(&serde_json::json!({
                        "type": "attempt",
                        "attempt": attempt,
                    }))?);
                    output.push('\n');
                }
                output
            }
            ReportFormat::Markdown => {
                let mut output = String::new();
                output.push_str("# fmath proof report\n\n");
                output.push_str(&format!("- Generated: {generated_at}\n"));
                output.push_str(&format!("- Claims: {}\n", summary.total_claims));
                output.push_str(&format!("- Proof attempts: {}\n", summary.total_attempts));
                output.push_str(&format!("- Formal QED: {}\n", summary.qed_formal));
                output.push_str(&format!("- SMT unsat: {}\n", summary.smt_unsat));
                output.push_str(&format!("- Refuted: {}\n", summary.refuted));
                output.push_str(&format!("- Checked numeric: {}\n", summary.checked_numeric));
                output.push_str(&format!("- Unverified: {}\n\n", summary.unverified));
                output.push_str("## Claims\n\n");
                if claims.is_empty() {
                    output.push_str("No claims recorded.\n");
                } else {
                    output.push_str("| ID | Status | Method | Title | Statement | Updated |\n");
                    output.push_str("|---:|---|---|---|---|---|\n");
                    for claim in &claims {
                        let title = escape_markdown(claim.title.as_deref().unwrap_or("-"));
                        let statement = escape_markdown(&claim.statement);
                        let method = escape_markdown(claim.method.as_deref().unwrap_or("-"));
                        output.push_str(&format!(
                            "| {} | {} | {} | {} | {} | {} |\n",
                            claim.id, claim.status, method, title, statement, claim.updated_at
                        ));
                    }
                }
                output.push_str("\n## Proof attempts\n\n");
                if attempts.is_empty() {
                    output.push_str("No proof attempts recorded.\n");
                } else {
                    output.push_str("| ID | Claim | Backend | Status | QED | Duration ms | SHA-256 | Created |\n");
                    output.push_str("|---:|---:|---|---|---|---:|---|---|\n");
                    for attempt in &attempts {
                        output.push_str(&format!(
                            "| {} | {} | {} | {} | {} | {} | `{}` | {} |\n",
                            attempt.id,
                            attempt.claim_id,
                            attempt.backend,
                            attempt.status,
                            attempt.qed,
                            attempt.duration_ms,
                            attempt.input_sha256,
                            attempt.created_at
                        ));
                    }
                    output.push_str("\n### Reproducible transcripts\n\n");
                    for attempt in &attempts {
                        output.push_str(&format!(
                            "#### Attempt {}\n\n```json\n{}\n```\n\n",
                            attempt.id,
                            serde_json::to_string_pretty(&attempt.transcript)?
                        ));
                    }
                }
                output
            }
        };
        let bytes = content.len();
        let sha256 = sha256_hex(content.as_bytes());
        Ok(ExportedReport {
            format: format.as_str().to_string(),
            generated_at,
            content,
            bytes,
            sha256,
        })
    }
}

fn escape_markdown(text: &str) -> String {
    text.replace('|', "\\|").replace('\n', " ")
}

/// Fail-closed check for a stored Lean transcript.
#[must_use]
pub fn transcript_is_lean_qed(transcript: &Value) -> bool {
    if transcript.get("qed").and_then(Value::as_bool) != Some(true)
        || transcript.get("status").and_then(Value::as_str) != Some("qed")
    {
        return false;
    }
    let empty_array = |key: &str| {
        transcript
            .get(key)
            .and_then(Value::as_array)
            .is_some_and(Vec::is_empty)
    };
    if !empty_array("sorries") || !empty_array("unapproved_axioms") || !empty_array("errors") {
        return false;
    }
    let Some(declarations) = transcript.get("declarations").and_then(Value::as_array) else {
        return false;
    };
    !declarations.is_empty()
        && declarations.iter().all(|declaration| {
            declaration.get("axioms_reported").and_then(Value::as_bool) == Some(true)
                && declaration.get("axioms_ok").and_then(Value::as_bool) == Some(true)
                && declaration
                    .get("axioms")
                    .and_then(Value::as_array)
                    .is_some_and(|axioms| {
                        axioms.iter().all(|axiom| {
                            axiom
                                .as_str()
                                .is_some_and(|name| name != "sorryAx" && name != "admit")
                        })
                    })
        })
}

/// Fail-closed check for a stored SMT transcript.
#[must_use]
pub fn transcript_is_smt_unsat(transcript: &Value) -> bool {
    transcript.get("qed").and_then(Value::as_bool) == Some(true)
        && transcript.get("status").and_then(Value::as_str) == Some("unsat")
        && transcript.get("sat").and_then(Value::as_bool) == Some(false)
        && transcript.get("timed_out").and_then(Value::as_bool) == Some(false)
        && transcript
            .get("errors")
            .and_then(Value::as_array)
            .is_some_and(Vec::is_empty)
        && transcript
            .get("statuses")
            .and_then(Value::as_array)
            .is_some_and(|statuses| statuses.len() == 1)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::lean::{LeanCheckResult, LeanDeclarationResult};

    fn valid_lean_result() -> LeanCheckResult {
        LeanCheckResult {
            backend: "lean".to_string(),
            mode: "lean".to_string(),
            command: vec!["lean".to_string(), "proof.lean".to_string()],
            exit_code: Some(0),
            timed_out: false,
            qed: true,
            status: "qed".to_string(),
            declarations: vec![LeanDeclarationResult {
                name: "demo".to_string(),
                axioms: vec!["propext".to_string()],
                axioms_reported: true,
                axioms_ok: true,
            }],
            approved_axioms: vec!["propext".to_string()],
            unapproved_axioms: vec![],
            sorries: vec![],
            errors: vec![],
            warnings: vec![],
            raw_stdout: "'demo' depends on axioms: [propext]".to_string(),
            raw_stderr: String::new(),
            reason: None,
            duration_ms: 12,
            truncated: false,
            source_sha256: "a".repeat(64),
            transcript_sha256: "b".repeat(64),
        }
    }

    #[test]
    fn qed_formal_requires_verified_attempt() {
        let mut ledger = Ledger::open_in_memory().expect("ledger");
        let claim = ledger
            .add_claim(NewClaim {
                title: Some("Addition".to_string()),
                statement: "1 + 1 = 2".to_string(),
                assumptions: vec![],
            })
            .expect("claim");
        assert_eq!(claim.status, ClaimStatus::Unverified);

        let direct = ledger.update_claim(
            claim.id,
            UpdateClaim {
                status: Some(ClaimStatus::QedFormal),
                ..UpdateClaim::default()
            },
        );
        assert!(matches!(direct, Err(FmathError::LedgerInvariant(_))));

        let result = valid_lean_result();
        let attempt = ledger
            .record_lean_attempt(claim.id, &result, "theorem demo : True := trivial")
            .expect("attempt");
        assert!(attempt.qed);
        let updated = ledger
            .update_claim(
                claim.id,
                UpdateClaim {
                    status: Some(ClaimStatus::QedFormal),
                    attempt_id: Some(attempt.id),
                    ..UpdateClaim::default()
                },
            )
            .expect("promote");
        assert_eq!(updated.status, ClaimStatus::QedFormal);
        assert_eq!(updated.method.as_deref(), Some("lean"));
        assert!(updated.transcript.is_some());

        let mut bad = valid_lean_result();
        bad.sorries = vec!["source contains `sorry`".to_string()];
        assert!(matches!(
            ledger.record_lean_attempt(claim.id, &bad, "theorem demo : True := sorry"),
            Err(FmathError::LedgerInvariant(_))
        ));

        let other_claim = ledger
            .add_claim(NewClaim {
                statement: "other".to_string(),
                ..NewClaim::default()
            })
            .expect("claim");
        assert!(matches!(
            ledger.update_claim(
                other_claim.id,
                UpdateClaim {
                    status: Some(ClaimStatus::QedFormal),
                    attempt_id: Some(attempt.id),
                    ..UpdateClaim::default()
                }
            ),
            Err(FmathError::LedgerInvariant(_))
        ));
    }

    #[test]
    fn status_invariants_and_summary_work() {
        let mut ledger = Ledger::open_in_memory().expect("ledger");
        let claim = ledger
            .add_claim(NewClaim {
                statement: "x^2 >= 0".to_string(),
                ..NewClaim::default()
            })
            .expect("claim");
        assert!(matches!(
            ledger.update_claim(
                claim.id,
                UpdateClaim {
                    status: Some(ClaimStatus::Refuted),
                    ..UpdateClaim::default()
                }
            ),
            Err(FmathError::LedgerInvariant(_))
        ));
        let refuted = ledger
            .update_claim(
                claim.id,
                UpdateClaim {
                    status: Some(ClaimStatus::Refuted),
                    counterexample: Some(serde_json::json!({"x": "1"})),
                    method: Some("numeric_spot_check".to_string()),
                    ..UpdateClaim::default()
                },
            )
            .expect("refute");
        assert_eq!(refuted.status, ClaimStatus::Refuted);
        assert!(refuted.counterexample.is_some());

        assert!(
            ledger
                .update_claim(
                    claim.id,
                    UpdateClaim {
                        status: Some(ClaimStatus::CheckedNumeric),
                        ..UpdateClaim::default()
                    }
                )
                .is_ok()
        );
        let summary = ledger.summary().expect("summary");
        assert_eq!(summary.total_claims, 1);
        assert_eq!(summary.checked_numeric, 1);
        assert_eq!(summary.by_status.get("unverified"), Some(&0));

        for update in [
            UpdateClaim {
                method: Some("m".repeat(MAX_METHOD_BYTES + 1)),
                status: Some(ClaimStatus::CheckedNumeric),
                ..UpdateClaim::default()
            },
            UpdateClaim {
                goal_state: Some("g".repeat(MAX_GOAL_STATE_BYTES + 1)),
                ..UpdateClaim::default()
            },
            UpdateClaim {
                counterexample: Some(
                    serde_json::json!({"x": "c".repeat(MAX_COUNTEREXAMPLE_BYTES + 1)}),
                ),
                status: Some(ClaimStatus::Refuted),
                ..UpdateClaim::default()
            },
            UpdateClaim {
                transcript: Some(serde_json::json!({"x": "t".repeat(MAX_TRANSCRIPT_BYTES + 1)})),
                ..UpdateClaim::default()
            },
        ] {
            assert!(matches!(
                ledger.update_claim(claim.id, update),
                Err(FmathError::LimitExceeded(_))
            ));
        }
        assert!(matches!(
            ledger.update_claim(
                claim.id,
                UpdateClaim {
                    attempt_id: Some(999_999),
                    ..UpdateClaim::default()
                }
            ),
            Err(FmathError::LedgerInvariant(_))
        ));
    }

    #[test]
    fn file_persistence_and_report_exports() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("nested").join("ledger.sqlite");
        {
            let mut ledger = Ledger::open(&path).expect("open");
            let claim = ledger
                .add_claim(NewClaim {
                    title: Some("Test".to_string()),
                    statement: "2 + 2 = 4".to_string(),
                    assumptions: vec!["Peano arithmetic".to_string()],
                })
                .expect("claim");
            let result = valid_lean_result();
            let attempt = ledger
                .record_lean_attempt(claim.id, &result, "theorem demo : 2 + 2 = 4 := rfl")
                .expect("attempt");
            ledger
                .update_claim(
                    claim.id,
                    UpdateClaim {
                        status: Some(ClaimStatus::QedFormal),
                        attempt_id: Some(attempt.id),
                        ..UpdateClaim::default()
                    },
                )
                .expect("promote");
        }
        let ledger = Ledger::open(&path).expect("reopen");
        let summary = ledger.summary().expect("summary");
        assert_eq!(summary.qed_formal, 1);
        assert_eq!(summary.total_attempts, 1);

        let json = ledger.export_report(ReportFormat::Json).expect("json");
        assert!(json.content.contains("\"qed_formal\""));
        let parsed: Value = serde_json::from_str(&json.content).expect("valid json");
        assert_eq!(parsed["claims"].as_array().map(Vec::len), Some(1));
        assert_eq!(json.sha256.len(), 64);

        let jsonl = ledger.export_report(ReportFormat::Jsonl).expect("jsonl");
        assert_eq!(jsonl.content.lines().count(), 3);
        assert!(
            jsonl
                .content
                .lines()
                .all(|line| serde_json::from_str::<Value>(line).is_ok())
        );

        let markdown = ledger.export_report(ReportFormat::Markdown).expect("md");
        assert!(markdown.content.contains("# fmath proof report"));
        assert!(markdown.content.contains("Reproducible transcripts"));
    }

    #[test]
    fn transcript_gates_reject_sorry_and_non_unsat() {
        let mut value = serde_json::to_value(valid_lean_result()).expect("json");
        assert!(transcript_is_lean_qed(&value));
        value["sorries"] = serde_json::json!(["source contains `sorry`"]);
        assert!(!transcript_is_lean_qed(&value));
        value["sorries"] = serde_json::json!([]);
        value["unapproved_axioms"] = serde_json::json!(["sorryAx"]);
        assert!(!transcript_is_lean_qed(&value));

        let smt = serde_json::json!({
            "qed": true, "status": "unsat", "sat": false, "timed_out": false,
            "errors": [], "statuses": ["unsat"]
        });
        assert!(transcript_is_smt_unsat(&smt));
        let not_unsat = serde_json::json!({
            "qed": false, "status": "sat", "sat": true, "timed_out": false,
            "errors": [], "statuses": ["sat"]
        });
        assert!(!transcript_is_smt_unsat(&not_unsat));
    }
}
