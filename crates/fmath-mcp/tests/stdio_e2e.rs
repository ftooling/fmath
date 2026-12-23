// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

//! Real stdio JSON-RPC end-to-end test against the compiled `fmath-mcp` binary.

use std::process::Stdio;
use std::time::Duration;

use fmath_core::{PanelKind, validate_panel_value};
use serde_json::{Value, json};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::process::{Child, ChildStdin, ChildStdout, Command};

struct Client {
    child: Child,
    stdin: ChildStdin,
    stdout: BufReader<ChildStdout>,
    next_id: u64,
}

impl Client {
    async fn start(root: &std::path::Path) -> Self {
        let mut child = Command::new(env!("CARGO_BIN_EXE_fmath-mcp"))
            .arg("--root")
            .arg(root)
            .arg("--ledger")
            .arg(":memory:")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .expect("spawn fmath-mcp");
        let stdin = child.stdin.take().expect("stdin");
        let stdout = BufReader::new(child.stdout.take().expect("stdout"));
        Self {
            child,
            stdin,
            stdout,
            next_id: 1,
        }
    }

    async fn send(&mut self, message: &Value) {
        let line = serde_json::to_string(message).expect("json");
        self.stdin.write_all(line.as_bytes()).await.expect("write");
        self.stdin.write_all(b"\n").await.expect("write newline");
        self.stdin.flush().await.expect("flush");
    }

    async fn read_message(&mut self) -> Value {
        let mut line = String::new();
        let read = tokio::time::timeout(Duration::from_secs(30), self.stdout.read_line(&mut line))
            .await
            .expect("response timeout")
            .expect("read line");
        assert!(read > 0, "server closed stdout unexpectedly");
        serde_json::from_str(&line).expect("valid JSON-RPC line")
    }

    async fn request(&mut self, method: &str, params: Value) -> Value {
        let id = self.next_id;
        self.next_id += 1;
        self.send(&json!({
            "jsonrpc": "2.0",
            "id": id,
            "method": method,
            "params": params,
        }))
        .await;
        loop {
            let message = self.read_message().await;
            if message.get("id").and_then(Value::as_u64) == Some(id) {
                return message;
            }
        }
    }

    async fn call_tool(&mut self, name: &str, arguments: Value) -> Value {
        self.request("tools/call", json!({"name": name, "arguments": arguments}))
            .await
    }

    async fn shutdown(mut self) -> std::process::ExitStatus {
        let _ = self.stdin.shutdown().await;
        drop(self.stdin);
        let _ = self.stdout.into_inner();
        tokio::time::timeout(Duration::from_secs(15), self.child.wait())
            .await
            .expect("server exit timeout")
            .expect("wait")
    }
}

#[tokio::test]
async fn stdio_jsonrpc_round_trip_and_fail_closed_ledger() {
    let dir = tempfile::tempdir().expect("tempdir");
    let mut client = Client::start(dir.path()).await;

    let initialize = client
        .request(
            "initialize",
            json!({
                "protocolVersion": "2025-11-25",
                "capabilities": {},
                "clientInfo": {"name": "fmath-e2e", "version": "0.1.0"},
            }),
        )
        .await;
    assert_eq!(initialize["result"]["serverInfo"]["name"], "fmath-mcp");
    assert!(initialize["result"]["capabilities"]["tools"].is_object());
    client
        .send(&json!({"jsonrpc": "2.0", "method": "notifications/initialized"}))
        .await;

    let listed = client.request("tools/list", json!({})).await;
    let tools = listed["result"]["tools"].as_array().expect("tools array");
    assert_eq!(tools.len(), 11);
    let names: Vec<&str> = tools
        .iter()
        .filter_map(|tool| tool["name"].as_str())
        .collect();
    for expected in [
        "math_doctor",
        "eval_exact",
        "check_equivalence",
        "lean_check_proof",
        "lean_inspect_goals",
        "smt_check",
        "ledger_add_claim",
        "ledger_update_claim",
        "ledger_summary",
        "export_proof_report",
        "panel_snapshot",
    ] {
        assert!(names.contains(&expected), "missing tool {expected}");
    }
    for tool in tools {
        assert_eq!(tool["inputSchema"]["type"], "object");
    }

    let eval = client
        .call_tool(
            "eval_exact",
            json!({"expression": "(x + 1/6) / 2", "variables": {"x": "1/3"}}),
        )
        .await;
    assert_eq!(eval["result"]["isError"], false);
    assert_eq!(eval["result"]["structuredContent"]["canonical"], "1/4");
    let text = eval["result"]["content"][0]["text"].as_str().expect("text");
    let parsed: Value = serde_json::from_str(text).expect("content JSON");
    assert_eq!(parsed["canonical"], "1/4");

    let equivalent = client
        .call_tool(
            "check_equivalence",
            json!({"lhs": "(x + 1)^2", "rhs": "x^2 + 2*x + 1"}),
        )
        .await;
    assert_eq!(
        equivalent["result"]["structuredContent"]["status"],
        "equivalent"
    );
    assert_eq!(
        equivalent["result"]["structuredContent"]["equivalent"],
        true
    );

    let action_bar = client
        .call_tool("panel_snapshot", json!({"panel": "action_bar"}))
        .await;
    let payload = &action_bar["result"]["structuredContent"];
    validate_panel_value(PanelKind::ActionBar, payload).expect("strict action bar");
    let mut keys: Vec<&str> = payload
        .as_object()
        .expect("object")
        .keys()
        .map(String::as_str)
        .collect();
    keys.sort_unstable();
    assert_eq!(keys, ["actions", "kind", "schema_version"]);
    assert_eq!(payload["schema_version"], 1);

    let added = client
        .call_tool(
            "ledger_add_claim",
            json!({"title": "E2E", "statement": "2 + 2 = 4"}),
        )
        .await;
    assert_eq!(added["result"]["isError"], false);
    let claim_id = added["result"]["structuredContent"]["id"]
        .as_i64()
        .expect("id");
    assert_eq!(added["result"]["structuredContent"]["status"], "unverified");

    let rejected = client
        .call_tool(
            "ledger_update_claim",
            json!({"id": claim_id, "status": "qed_formal"}),
        )
        .await;
    assert_eq!(rejected["result"]["isError"], true);
    assert_eq!(
        rejected["result"]["structuredContent"]["error"]["code"],
        "ledger_invariant"
    );

    let status_panel = client
        .call_tool("panel_snapshot", json!({"panel": "status_ledger"}))
        .await;
    let status_payload = &status_panel["result"]["structuredContent"];
    validate_panel_value(PanelKind::StatusLedger, status_payload).expect("strict status ledger");
    assert_eq!(status_payload["schema_version"], 1);
    assert_eq!(status_payload["items"][0]["value"], "1");

    let doctor = client.call_tool("math_doctor", json!({})).await;
    assert_eq!(
        doctor["result"]["structuredContent"]["native"]["available"],
        true
    );
    assert!(doctor["result"]["structuredContent"]["backends"]["lean"]["available"].is_boolean());

    let status = client.shutdown().await;
    assert!(
        status.success(),
        "server must exit cleanly after stdin closes"
    );
}
