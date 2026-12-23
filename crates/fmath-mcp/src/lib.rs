// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

//! Native stdio MCP server for `fmath` / `fcode`.
//!
//! The server exposes 11 schema-locked tools over MCP through `rmcp` and
//! validates its embedded SHA-256 schema lock before serving.

pub mod registry;
pub mod tools;

use std::sync::Arc;

use fmath_core::{FmathError, code_for};
use rmcp::ServerHandler;
use rmcp::model::{
    CallToolRequestParams, CallToolResponse, CallToolResult, ErrorCode, Implementation,
    ListToolsResult, PaginatedRequestParams, ServerCapabilities, ServerConfig, ToolAnnotations,
};
use rmcp::service::RequestContext;
use rmcp::{ErrorData as McpError, RoleServer, ServiceExt};
use serde_json::{Map, Value, json};

pub use registry::{SCHEMA_LOCK_JSON, SchemaLockFile, render_lock, schema_sha256};
pub use tools::{
    CHECK_EQUIVALENCE, EVAL_EXACT, EXPORT_PROOF_REPORT, LEAN_CHECK_PROOF, LEAN_INSPECT_GOALS,
    LEDGER_ADD_CLAIM, LEDGER_SUMMARY, LEDGER_UPDATE_CLAIM, MATH_DOCTOR, PANEL_SNAPSHOT, SMT_CHECK,
    ToolContext, ToolSpec, tool_specs,
};

/// Server implementation name.
pub const SERVER_NAME: &str = "fmath-mcp";
/// Instructions advertised during `initialize`.
pub const SERVER_INSTRUCTIONS: &str = "Proof-carrying math tools for fcode. Use eval_exact for \
exact rational arithmetic, check_equivalence for algebraic identities and counterexamples, \
lean_check_proof for a fail-closed Lean 4 QED gate, smt_check for Z3 SMT-LIB2, and the ledger \
tools to track claims. Never describe numeric sampling or a compiled file with sorry as QED.";

/// `fmath-mcp` server state.
#[derive(Clone)]
pub struct FmathMcpServer {
    context: Arc<ToolContext>,
    specs: Arc<Vec<ToolSpec>>,
}

impl std::fmt::Debug for FmathMcpServer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("FmathMcpServer")
            .field("root", &self.context.root)
            .field("ledger", &self.context.ledger_path)
            .field("tools", &self.specs.len())
            .finish()
    }
}

impl FmathMcpServer {
    /// Build a server for a workspace root and ledger path (relative paths
    /// resolve inside the workspace).
    ///
    /// # Errors
    ///
    /// Returns workspace, ledger or schema-lock validation errors.
    pub fn new(
        root: impl AsRef<std::path::Path>,
        ledger_path: impl AsRef<std::path::Path>,
    ) -> Result<Self, FmathError> {
        let context = ToolContext::new(root, ledger_path)?;
        let specs = tool_specs()
            .map_err(|error| FmathError::Validation(format!("tool registry failed: {error}")))?;
        let server = Self {
            context: Arc::new(context),
            specs: Arc::new(specs),
        };
        server.validate()?;
        Ok(server)
    }

    /// Workspace root served by this instance.
    #[must_use]
    pub fn root(&self) -> &std::path::Path {
        &self.context.root
    }

    /// Tool names in registration order.
    #[must_use]
    pub fn tool_names(&self) -> Vec<&'static str> {
        self.specs.iter().map(|spec| spec.name).collect()
    }

    /// Convert a spec to the MCP wire definition.
    #[must_use]
    pub fn definition(spec: &ToolSpec) -> rmcp::model::Tool {
        let annotations = ToolAnnotations::with_title(spec.name)
            .read_only(spec.read_only)
            .destructive(false)
            .idempotent(false)
            .open_world(false);
        let mut tool =
            rmcp::model::Tool::new(spec.name, spec.description, Arc::clone(&spec.schema));
        tool.title = Some(spec.name.to_string());
        tool.annotations = Some(annotations);
        tool
    }

    fn spec(&self, name: &str) -> Option<&ToolSpec> {
        self.specs.iter().find(|spec| spec.name == name)
    }

    /// Validate every schema root and the embedded SHA-256 schema lock.
    ///
    /// # Errors
    ///
    /// Returns a registry error when any schema is malformed or differs from the
    /// reviewed lock.
    pub fn validate(&self) -> Result<(), FmathError> {
        for spec in self.specs.iter() {
            if spec.name.trim().is_empty() {
                return Err(FmathError::Validation(
                    "tool names must not be empty".to_string(),
                ));
            }
            if spec.schema.get("type").and_then(Value::as_str) != Some("object") {
                return Err(FmathError::Validation(format!(
                    "tool `{}` schema root must be `type: object`",
                    spec.name
                )));
            }
        }
        let lock = SchemaLockFile::embedded().map_err(FmathError::Validation)?;
        registry::validate_schema_lock(&self.specs, &lock).map_err(FmathError::Validation)
    }
}

impl ServerHandler for FmathMcpServer {
    fn get_info(&self) -> ServerConfig {
        let capabilities = ServerCapabilities::builder().enable_tools().build();
        let server_info = Implementation::new(SERVER_NAME, env!("CARGO_PKG_VERSION"));
        ServerConfig::new(capabilities)
            .with_server_info(server_info)
            .with_instructions(SERVER_INSTRUCTIONS)
    }

    async fn list_tools(
        &self,
        _request: Option<PaginatedRequestParams>,
        _context: RequestContext<RoleServer>,
    ) -> Result<ListToolsResult, McpError> {
        let tools = self.specs.iter().map(Self::definition).collect();
        Ok(ListToolsResult::with_all_items(tools))
    }

    async fn call_tool(
        &self,
        request: CallToolRequestParams,
        _context: RequestContext<RoleServer>,
    ) -> Result<CallToolResponse, McpError> {
        let Some(spec) = self.spec(request.name.as_ref()) else {
            return Err(McpError::new(
                ErrorCode::METHOD_NOT_FOUND,
                format!("unknown tool `{}`", request.name),
                None,
            ));
        };
        let arguments = request
            .arguments
            .map(Value::Object)
            .unwrap_or_else(|| Value::Object(Map::new()));
        let handler = spec.handler;
        let context = Arc::clone(&self.context);
        let tool = spec.name;
        let result = tokio::task::spawn_blocking(move || handler(&context, arguments))
            .await
            .map_err(|error| {
                McpError::internal_error(format!("tool task failed: {error}"), None)
            })?;
        match result {
            Ok(value) => Ok(CallToolResult::structured(value).into()),
            Err(error) => Ok(CallToolResult::structured_error(json!({
                "error": {
                    "code": code_for(&error),
                    "message": error.to_string(),
                },
                "tool": tool,
            }))
            .into()),
        }
    }
}

/// Serve MCP over stdin/stdout until the peer closes the pipe.
///
/// # Errors
///
/// Returns schema-lock validation or transport errors.
pub async fn serve_stdio(server: FmathMcpServer) -> Result<rmcp::service::QuitReason, FmathError> {
    server.validate()?;
    let running = server
        .serve(rmcp::transport::stdio())
        .await
        .map_err(|error| FmathError::Io(format!("MCP transport init failed: {error}")))?;
    running
        .waiting()
        .await
        .map_err(|error| FmathError::Io(format!("MCP transport failed: {error}")))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn server_validates_schema_lock_and_exposes_exact_tools() {
        let dir = tempfile::tempdir().expect("tempdir");
        let server = FmathMcpServer::new(dir.path(), ":memory:").expect("server");
        server.validate().expect("valid");
        let names = server.tool_names();
        assert_eq!(
            names,
            [
                MATH_DOCTOR,
                EVAL_EXACT,
                CHECK_EQUIVALENCE,
                LEAN_CHECK_PROOF,
                LEAN_INSPECT_GOALS,
                SMT_CHECK,
                LEDGER_ADD_CLAIM,
                LEDGER_UPDATE_CLAIM,
                LEDGER_SUMMARY,
                EXPORT_PROOF_REPORT,
                PANEL_SNAPSHOT,
            ]
        );
        assert_eq!(names.len(), 11);
    }
}
