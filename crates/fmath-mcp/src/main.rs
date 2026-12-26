// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

//! `fmath-mcp` stdio entry point.
//!
//! Protocol traffic uses stdout; diagnostics go to stderr so JSON-RPC frames are
//! never corrupted.

use std::path::PathBuf;

use fmath_mcp::{FmathMcpServer, serve_stdio};

const HELP: &str = "\
fmath-mcp: proof-carrying math MCP server for fcode

USAGE:
    fmath-mcp [OPTIONS]

OPTIONS:
    --root <PATH>      Workspace root (default: current directory)
    --ledger <PATH>    Ledger path; relative paths resolve inside the workspace
                       (default: .fmath/ledger.sqlite)
    --print-schema-lock Print the SHA-256 tool schema lock JSON and exit
    --print-panel <KIND> Print one declarative panel JSON payload and exit
    --version          Print the version and exit
    -h, --help         Print this help and exit
";

struct Options {
    root: PathBuf,
    ledger: PathBuf,
}

fn parse_args() -> Result<Option<Options>, String> {
    let mut args = std::env::args().skip(1);
    let mut root = std::env::current_dir().map_err(|error| error.to_string())?;
    let mut ledger = PathBuf::from(".fmath/ledger.sqlite");
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--root" => {
                root = PathBuf::from(
                    args.next()
                        .ok_or_else(|| "--root requires a path".to_string())?,
                );
            }
            "--ledger" => {
                ledger = PathBuf::from(
                    args.next()
                        .ok_or_else(|| "--ledger requires a path".to_string())?,
                );
            }
            "--print-schema-lock" => {
                let specs = fmath_mcp::tool_specs().map_err(|error| error.to_string())?;
                println!("{}", fmath_mcp::render_lock(&specs)?);
                return Ok(None);
            }
            "--print-panel" => {
                let kind_raw = args
                    .next()
                    .ok_or_else(|| "--print-panel requires a panel kind".to_string())?;
                let kind: fmath_core::PanelKind = kind_raw
                    .parse()
                    .map_err(|e: fmath_core::FmathError| e.to_string())?;
                let ledger = fmath_core::Ledger::open_in_memory().map_err(|e| e.to_string())?;
                let doctor =
                    fmath_core::DoctorReport::detect(&root, std::path::Path::new(":memory:"));
                let value = fmath_core::build_panel(
                    kind,
                    fmath_core::TableView::Ledger,
                    None,
                    &ledger,
                    &doctor,
                )
                .map_err(|e| e.to_string())?;
                println!(
                    "{}",
                    serde_json::to_string_pretty(&value).map_err(|e| e.to_string())?
                );
                return Ok(None);
            }
            "--version" => {
                println!("fmath-mcp {}", env!("CARGO_PKG_VERSION"));
                return Ok(None);
            }
            "-h" | "--help" => {
                print!("{HELP}");
                return Ok(None);
            }
            other => return Err(format!("unknown argument `{other}`; try --help")),
        }
    }
    Ok(Some(Options { root, ledger }))
}

#[tokio::main]
async fn main() -> std::process::ExitCode {
    let options = match parse_args() {
        Ok(Some(options)) => options,
        Ok(None) => return std::process::ExitCode::SUCCESS,
        Err(message) => {
            eprintln!("fmath-mcp: {message}");
            return std::process::ExitCode::FAILURE;
        }
    };
    let server = match FmathMcpServer::new(&options.root, &options.ledger) {
        Ok(server) => server,
        Err(error) => {
            eprintln!("fmath-mcp: cannot start: {error}");
            return std::process::ExitCode::FAILURE;
        }
    };
    match serve_stdio(server).await {
        Ok(_) => std::process::ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("fmath-mcp: {error}");
            std::process::ExitCode::FAILURE
        }
    }
}
