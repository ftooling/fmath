// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

//! MCP tool registry and SHA-256 JSON-Schema lock.
//!
//! Every tool schema is hashed over canonical JSON (object keys sorted). The
//! checked-in `schema-lock.json` is embedded at compile time, so a refactor or
//! dependency change that widens a tool contract fails server validation until
//! the lock is intentionally regenerated and reviewed.

use std::collections::BTreeMap;
use std::sync::Arc;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use sha2::{Digest, Sha256};

use crate::tools::ToolSpec;

/// Lock format version.
pub const SCHEMA_LOCK_VERSION: u32 = 1;
/// Embedded lock file.
pub const SCHEMA_LOCK_JSON: &str = include_str!("../schema-lock.json");

/// Checked-in schema lock shape.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SchemaLockFile {
    /// Lock format version.
    pub lock_version: u32,
    /// Tool name to lowercase SHA-256 hex.
    pub tools: BTreeMap<String, String>,
}

impl SchemaLockFile {
    /// Parse the embedded manifest.
    ///
    /// # Errors
    ///
    /// Returns a string error when the lock is malformed or uses an unsupported
    /// format version.
    pub fn embedded() -> Result<Self, String> {
        let lock: Self = serde_json::from_str(SCHEMA_LOCK_JSON)
            .map_err(|error| format!("schema lock is invalid JSON: {error}"))?;
        if lock.lock_version != SCHEMA_LOCK_VERSION {
            return Err(format!(
                "schema lock version {} is unsupported",
                lock.lock_version
            ));
        }
        Ok(lock)
    }
}

fn canonical_json(value: &Value) -> Value {
    match value {
        Value::Object(map) => {
            let mut keys: Vec<&String> = map.keys().collect();
            keys.sort();
            let mut sorted = Map::new();
            for key in keys {
                sorted.insert(key.clone(), canonical_json(&map[key]));
            }
            Value::Object(sorted)
        }
        Value::Array(items) => Value::Array(items.iter().map(canonical_json).collect()),
        other => other.clone(),
    }
}

/// Canonical SHA-256 of one tool JSON schema object.
#[must_use]
pub fn schema_sha256(schema: &Map<String, Value>) -> String {
    let bytes = serde_json::to_vec(&canonical_json(&Value::Object(schema.clone())))
        .expect("JSON schema values always serialize");
    let digest = Sha256::digest(bytes);
    let mut output = String::with_capacity(64);
    for byte in digest {
        use std::fmt::Write as _;
        let _ = write!(output, "{byte:02x}");
    }
    output
}

/// Build the JSON Schema object for an argument type.
///
/// # Errors
///
/// Returns a string error if schemars cannot serialize the schema.
pub fn schema_of<T: JsonSchema>() -> Result<Arc<Map<String, Value>>, String> {
    let value = serde_json::to_value(schemars::schema_for!(T))
        .map_err(|error| format!("schema serialization failed: {error}"))?;
    let object = value
        .as_object()
        .cloned()
        .ok_or_else(|| "schema root is not a JSON object".to_string())?;
    Ok(Arc::new(object))
}

/// Validate that the registered specs exactly match the embedded lock.
///
/// # Errors
///
/// Returns a string error on missing, extra or mismatched entries.
pub fn validate_schema_lock(specs: &[ToolSpec], lock: &SchemaLockFile) -> Result<(), String> {
    if specs.len() != lock.tools.len() {
        return Err(format!(
            "schema lock has {} tools but {} are registered",
            lock.tools.len(),
            specs.len()
        ));
    }
    for spec in specs {
        let expected = lock
            .tools
            .get(spec.name)
            .ok_or_else(|| format!("tool `{}` is missing from the schema lock", spec.name))?;
        let actual = schema_sha256(&spec.schema);
        if actual != *expected {
            return Err(format!(
                "tool `{}` schema hash mismatch: locked {expected}, got {actual}",
                spec.name
            ));
        }
    }
    Ok(())
}

/// Render the current lock manifest for the `schema-lock` example.
///
/// # Errors
///
/// Returns a serialization error if the lock cannot be rendered.
pub fn render_lock(specs: &[ToolSpec]) -> Result<String, String> {
    let mut tools = BTreeMap::new();
    for spec in specs {
        tools.insert(spec.name.to_string(), schema_sha256(&spec.schema));
    }
    let lock = SchemaLockFile {
        lock_version: SCHEMA_LOCK_VERSION,
        tools,
    };
    let mut rendered = serde_json::to_string_pretty(&lock)
        .map_err(|error| format!("schema lock serialization failed: {error}"))?;
    rendered.push('\n');
    Ok(rendered)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tools::tool_specs;

    #[test]
    fn embedded_lock_matches_registered_schemas() {
        let specs = tool_specs().expect("specs");
        let lock = SchemaLockFile::embedded().expect("lock");
        validate_schema_lock(&specs, &lock).expect("lock validates");
        assert_eq!(lock.tools.len(), 11);
        for (name, hash) in &lock.tools {
            assert_eq!(hash.len(), 64, "{name} hash must be full SHA-256");
            assert!(hash.bytes().all(|byte| byte.is_ascii_hexdigit()));
        }
    }

    #[test]
    fn tampered_or_missing_lock_entries_are_rejected() {
        let specs = tool_specs().expect("specs");
        let mut lock = SchemaLockFile::embedded().expect("lock");
        let first = specs[0].name.to_string();
        lock.tools.insert(first.clone(), "0".repeat(64));
        assert!(validate_schema_lock(&specs, &lock).is_err());
        let mut lock = SchemaLockFile::embedded().expect("lock");
        lock.tools.remove(&first);
        assert!(validate_schema_lock(&specs, &lock).is_err());
        let mut lock = SchemaLockFile::embedded().expect("lock");
        lock.tools.insert("extra".to_string(), "0".repeat(64));
        assert!(validate_schema_lock(&specs, &lock).is_err());
    }

    #[test]
    fn canonical_hash_ignores_key_order() {
        let mut a = Map::new();
        a.insert("type".to_string(), Value::String("object".to_string()));
        a.insert("title".to_string(), Value::String("X".to_string()));
        let mut b = Map::new();
        b.insert("title".to_string(), Value::String("X".to_string()));
        b.insert("type".to_string(), Value::String("object".to_string()));
        assert_eq!(schema_sha256(&a), schema_sha256(&b));
    }
}
