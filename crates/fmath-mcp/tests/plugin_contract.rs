// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

//! Validates the v2 vertical plugin pack against the shared fcode contract.

use std::collections::BTreeSet;
use std::path::Path;

use serde_json::Value;

fn manifest() -> Value {
    let raw = include_str!("../../../plugin/fcode-plugin.toml");
    let parsed: toml::Value = toml::from_str(raw).expect("plugin manifest must parse as TOML");
    serde_json::to_value(parsed).expect("TOML converts to JSON value")
}

fn strings(value: &Value, key: &str) -> Vec<String> {
    value
        .get(key)
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .filter_map(Value::as_str)
                .map(ToString::to_string)
                .collect()
        })
        .unwrap_or_default()
}

#[test]
fn plugin_manifest_matches_v2_vertical_contract() {
    let manifest = manifest();
    assert_eq!(manifest["name"], "fmath");
    assert_eq!(manifest["version"], "0.1.0");
    let capabilities = strings(&manifest, "capabilities");
    for required in [
        "commands.register",
        "process",
        "ui.panels",
        "vertical.mode",
        "mcp.bridge",
    ] {
        assert!(
            capabilities.iter().any(|cap| cap == required),
            "missing capability {required}"
        );
    }

    let vertical = &manifest["vertical"];
    assert_eq!(vertical["id"], "fmath");
    assert_eq!(vertical["display_name"], "fMath");
    assert_eq!(vertical["accent_hex"], "#3B82F6");
    assert_eq!(vertical["accent_ink_dark"], "#6BA3FF");
    assert_eq!(vertical["accent_ink_light"], "#1D5FD0");
    assert_eq!(vertical["default_mode"], "math");

    let prompt_file = vertical["system_prompt_file"]
        .as_str()
        .expect("prompt file");
    let plugin_root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../plugin");
    let prompt_path = plugin_root.join(prompt_file);
    assert!(prompt_path.is_file(), "prompt file missing");
    assert!(
        !prompt_path.is_symlink(),
        "prompt file must not be a symlink"
    );
    let prompt = std::fs::read_to_string(&prompt_path).expect("prompt readable");
    assert!(!prompt.trim().is_empty());
    assert!(prompt.len() <= 64 * 1024);
    assert!(
        !prompt.contains('\u{2014}'),
        "prompt must not contain em-dashes"
    );

    let modes = manifest["modes"].as_array().expect("modes");
    let mode_ids: BTreeSet<&str> = modes
        .iter()
        .filter_map(|mode| mode["id"].as_str())
        .collect();
    assert_eq!(mode_ids, BTreeSet::from(["math", "prove"]));
    let slashes: BTreeSet<&str> = modes
        .iter()
        .filter_map(|mode| mode["slash_command"].as_str())
        .collect();
    assert_eq!(slashes, BTreeSet::from(["/math", "/prove"]));
    let slash_set: BTreeSet<String> = slashes.iter().map(|slash| (*slash).to_string()).collect();
    for mode in modes {
        assert!(
            ["ask", "plan", "auto-edit", "swarm-auto"]
                .contains(&mode["permission_profile"].as_str().expect("profile"))
        );
        for capability in strings(mode, "required_capabilities") {
            assert!(
                capabilities.contains(&capability),
                "mode requires undeclared capability {capability}"
            );
        }
        let append = mode["system_prompt_append"]
            .as_str()
            .expect("prompt append");
        assert!(!append.trim().is_empty());
        assert!(append.len() <= 32 * 1024);
    }

    let commands = manifest["commands"].as_array().expect("commands");
    let mut command_names = BTreeSet::new();
    let mut panel_commands = BTreeSet::new();
    for command in commands {
        let name = command["name"].as_str().expect("command name");
        assert!(
            command_names.insert(name.to_string()),
            "duplicate command {name}"
        );
        let executable = command["executable"].as_str().expect("executable");
        assert_eq!(executable, "fmath");
        assert!(!executable.contains('/') && !executable.contains('\\'));
        let args = strings(command, "args");
        assert!(!args.is_empty());
        if args.first().map(String::as_str) == Some("panel") {
            panel_commands.insert(name.to_string());
            assert!(
                [
                    "status_ledger",
                    "key_value",
                    "table",
                    "log_stream",
                    "action_bar"
                ]
                .contains(&args[1].as_str())
            );
        }
    }
    for required in [
        "math-panel-status",
        "math-panel-goals",
        "math-panel-ledger",
        "math-doctor",
        "math-verify",
        "math-verify-smt",
        "math-export",
    ] {
        assert!(
            command_names.contains(required),
            "missing command {required}"
        );
    }

    let bridges = manifest["mcp_bridges"].as_array().expect("mcp bridges");
    assert_eq!(bridges.len(), 1);
    assert_eq!(bridges[0]["name"], "fmath");
    assert_eq!(bridges[0]["command"], "fmath-mcp");

    let panels = manifest["ui_panels"].as_array().expect("ui panels");
    let mut panel_ids = BTreeSet::new();
    let mut slots = BTreeSet::new();
    let mut kinds = BTreeSet::new();
    let mut action_bar_actions = Vec::new();
    for panel in panels {
        let id = panel["id"].as_str().expect("panel id");
        assert!(panel_ids.insert(id.to_string()), "duplicate panel {id}");
        let slot = panel["slot"].as_str().expect("slot");
        assert!(["sidebar", "inspector", "topbar_badge", "workbench_tab"].contains(&slot));
        slots.insert(slot.to_string());
        let kind = panel["kind"].as_str().expect("kind");
        assert!(
            [
                "status_ledger",
                "key_value",
                "table",
                "log_stream",
                "action_bar"
            ]
            .contains(&kind)
        );
        kinds.insert(kind.to_string());
        if let Some(source) = panel.get("source_command").and_then(Value::as_str) {
            assert!(
                command_names.contains(source),
                "undeclared source command {source}"
            );
        }
        let refresh = panel["refresh_on"].as_str().unwrap_or("manual");
        assert!(["session_start", "turn_end", "manual"].contains(&refresh));
        if kind == "action_bar" {
            for action in panel["actions"].as_array().into_iter().flatten() {
                let command = action["command"].as_str().expect("action command");
                let normalized = command.trim_start_matches('/');
                let is_declared = command_names.contains(normalized);
                let is_mode =
                    slash_set.contains(command) || slash_set.contains(&format!("/{normalized}"));
                assert!(
                    is_declared || is_mode,
                    "action command `{command}` must be a declared command or vertical mode"
                );
                action_bar_actions.push((
                    action["id"].as_str().expect("action id").to_string(),
                    command.to_string(),
                    strings(action, "args"),
                ));
            }
        }
    }
    assert!(slots.contains("topbar_badge"));
    assert!(slots.contains("inspector"));
    assert!(slots.contains("workbench_tab"));
    assert!(kinds.contains("status_ledger"));
    assert!(kinds.contains("table"));
    assert!(kinds.contains("action_bar"));
    assert!(!action_bar_actions.is_empty());
    let verify = action_bar_actions
        .iter()
        .find(|(id, _, _)| id == "verify")
        .expect("verify action");
    assert_eq!(verify.1, "/prove");
    let export = action_bar_actions
        .iter()
        .find(|(id, _, _)| id == "export-qed")
        .expect("export action");
    assert_eq!(export.1, "math-export");
    assert_eq!(export.2, ["--format", "markdown"]);

    // The two panel source commands that back table panels must be declared.
    assert!(panel_commands.contains("math-panel-goals"));
    assert!(panel_commands.contains("math-panel-ledger"));
}
