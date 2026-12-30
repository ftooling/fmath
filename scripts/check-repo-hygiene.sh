#!/usr/bin/env bash
# SPDX-License-Identifier: AGPL-3.0-or-later
# Copyright (C) 2026 Furkan Köykıran
#
# Repository hygiene gate for fmath: zero em-dash characters (U+2014), zero
# private absolute home paths, zero AI/bot commit trailers, zero banned chrono
# crate usage, zero obvious secret material, pinned plugin brand tokens and
# sorry/admit-free Lean examples.
set -euo pipefail

root="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$root"
fail=0

note() {
  echo "hygiene: FAIL: $*" >&2
  fail=1
}

# `.git` is a directory in a normal checkout but a gitdir pointer file in a git
# worktree, so both spellings are excluded from content scans.
excludes=(--exclude-dir=.git --exclude=.git --exclude-dir=target --exclude-dir=node_modules --exclude-dir=dist --exclude-dir=__pycache__)

# 1. Zero em-dashes (U+2014) in any text file outside build/vendor dirs. The
# pattern is built from the raw UTF-8 bytes (octal escapes, same form as the
# sibling hygiene scripts) because bash 3.2 and non-UTF-8 locales keep the
# $'\u2014' form as literal ASCII text, which makes grep below match
# this script itself instead of real em-dashes.
emdash=$'\342\200\224'
hits="$(grep -rIl "${excludes[@]}" -- "$emdash" . 2>/dev/null || true)"
if [ -n "$hits" ]; then
  note "em-dash (U+2014) found in:"
  printf '%s\n' "$hits" >&2
fi

# 2. No private absolute home paths in repository content. The hygiene scripts
# themselves are excluded because they contain the pattern definitions below.
hits="$(grep -rInE "${excludes[@]}" --exclude=check-repo-hygiene.sh --exclude=check-hygiene.sh \
  '(/home/[A-Za-z0-9._-]+|/Users/[A-Za-z0-9._-]+|[A-Za-z]:\\\\Users\\\\)' . 2>/dev/null || true)"
if [ -n "$hits" ]; then
  note "private absolute path found in:"
  printf '%s\n' "$hits" >&2
fi

# 3. chrono is banned; timestamps use jiff.
hits="$(grep -RInE "${excludes[@]}" --include='Cargo.toml' --include='*.rs' \
  '\bchrono\b|chrono::' crates Cargo.toml 2>/dev/null || true)"
if [ -n "$hits" ]; then
  note "chrono reference found in Rust sources:"
  printf '%s\n' "$hits" >&2
fi

# 4. Commit trailers must not contain AI/bot attributions.
if git rev-parse --is-inside-work-tree >/dev/null 2>&1; then
  hits="$(git log --format='%B' 2>/dev/null | grep -Ein \
    '^(Co-authored-by:.*(claude|gpt|copilot|opencode|bot|assistant)|Generated with|Signed-off-by:.*(bot|ai))' || true)"
  if [ -n "$hits" ]; then
    note "AI/bot commit trailer found:"
    printf '%s\n' "$hits" >&2
  fi
fi

# 5. No obvious credential material in repository files. The hygiene scripts
# are excluded because they contain the pattern definitions below.
secret_patterns=(
  'AKIA[0-9A-Z]{16}'
  'ghp_[A-Za-z0-9]{20,}'
  'gho_[A-Za-z0-9]{20,}'
  'github_pat_[A-Za-z0-9_]{20,}'
  'glpat-[A-Za-z0-9_-]{20,}'
  'sk-[A-Za-z0-9]{20,}'
  'sk_live_[0-9a-zA-Z]{16,}'
  'xox[baprs]-[0-9A-Za-z-]{10,}'
  '-----BEGIN [A-Z ]*PRIVATE KEY-----'
  'BEGIN (RSA|OPENSSH|EC) PRIVATE KEY'
)
for pattern in "${secret_patterns[@]}"; do
  hits="$(grep -rInE "${excludes[@]}" --exclude=check-repo-hygiene.sh --exclude=check-hygiene.sh \
    -- "$pattern" . 2>/dev/null || true)"
  if [ -n "$hits" ]; then
    note "possible secret material matching $pattern:"
    printf '%s\n' "$hits" >&2
  fi
done

# 6. Plugin brand and vertical contract pins.
for needle in 'accent_hex = "#3B82F6"' 'accent_ink_dark = "#6BA3FF"' 'accent_ink_light = "#1D5FD0"'; do
  grep -Fq "$needle" plugin/fcode-plugin.toml || note "missing plugin brand token: $needle"
done

# 7. No forbidden sorry/admit tactics in example Lean files.
if [ -d examples/lean ]; then
  hits="$(grep -RInE '\b(sorry|admit)\b' examples/lean 2>/dev/null || true)"
  if [ -n "$hits" ]; then
    note "example Lean file contains sorry/admit:"
    printf '%s\n' "$hits" >&2
  fi
fi

if [ "$fail" -ne 0 ]; then
  exit 1
fi
echo "hygiene: PASS"
