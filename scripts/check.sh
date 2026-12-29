#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")/.."
for path in README.md ACCEPTANCE.md CODE_OF_CONDUCT.md SECURITY.md CONTRIBUTING.md .github/PULL_REQUEST_TEMPLATE.md .github/ISSUE_TEMPLATE/{bug,feature}.md .github/workflows/{check,release}.yml; do
  test -s "$path"
done
for path in scripts/*.sh; do
  bash -n "$path"
done
grep -Fxq '## Acceptance' ACCEPTANCE.md
if [[ -e sources.tsv || -f scripts/verify.sh ]]; then
  bash scripts/verify.sh
fi
if [[ ! -f Cargo.toml ]]; then
  if [[ -d src || -f Cargo.lock ]] || [[ -n $(git ls-files -- '*.rs' '*/Cargo.toml') ]]; then
    echo 'A Rust source tree needs a root manifest' >&2
    exit 1
  fi
  echo 'Project structure verified. No Rust runtime has been implemented yet.'
  exit 0
fi
test -s Cargo.lock
cargo fmt --all -- --check
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo test --workspace --locked
cargo build --workspace --release --locked
