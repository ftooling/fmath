// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Furkan Köykıran

//! Print the tool schema lock after an intentional contract change.
//!
//! `cargo run -p fmath-mcp --example schema-lock > crates/fmath-mcp/schema-lock.json`
//! then review the diff before committing.

fn main() {
    let specs = match fmath_mcp::tool_specs() {
        Ok(specs) => specs,
        Err(error) => {
            eprintln!("schema-lock: {error}");
            std::process::exit(1);
        }
    };
    match fmath_mcp::render_lock(&specs) {
        Ok(rendered) => print!("{rendered}"),
        Err(error) => {
            eprintln!("schema-lock: {error}");
            std::process::exit(1);
        }
    }
}
