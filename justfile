set shell := ["bash", "-euo", "pipefail", "-c"]
export CARGO_BUILD_JOBS := env_var_or_default("CARGO_BUILD_JOBS", "2")

fmt-check:
    cargo fmt --all -- --check

lint:
    cargo clippy --workspace --all-targets -- -D warnings

test:
    cargo test --workspace

deny:
    cargo deny check

ci-hardening:
    zizmor .github/workflows
    actionlint .github/workflows/*.yml

hygiene:
    bash scripts/check-hygiene.sh

ci: fmt-check lint test deny ci-hardening hygiene
    @echo "ALL LOCAL CI GATES PASSED"
