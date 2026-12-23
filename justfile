# SPDX-License-Identifier: AGPL-3.0-or-later
# Copyright (C) 2026 Furkan Köykıran

set shell := ["bash", "-euo", "pipefail", "-c"]
export CARGO_BUILD_JOBS := env_var_or_default("CARGO_BUILD_JOBS", "2")

default: check

fmt:
    cargo fmt --all

fmt-check:
    cargo fmt --all -- --check

clippy:
    cargo clippy --workspace --all-targets -- -D warnings

lint: clippy

test:
    cargo test --workspace

hygiene:
    bash scripts/check-repo-hygiene.sh

workflows:
    actionlint .github/workflows/*.yml
    zizmor .github/workflows

ci-hardening: workflows

deny:
    cargo deny check

schema-lock:
    cargo run --quiet -p fmath-mcp --example schema-lock > crates/fmath-mcp/schema-lock.json

check: fmt-check clippy test hygiene

ci: fmt-check clippy test deny workflows hygiene
    @echo "ALL LOCAL CI GATES PASSED"
