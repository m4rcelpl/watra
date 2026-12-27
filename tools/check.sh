#!/bin/sh
# Everything that must pass before a commit. No hardware needed.
set -eu
cd "$(dirname "$0")/.."
cargo fmt --all --check
cargo clippy --workspace --all-targets --quiet -- -D warnings
cargo test --workspace --quiet
(cd firmware && cargo fmt --check && cargo clippy --release --quiet -- -D warnings)
for f in web/*.js; do node --check "$f"; done
echo "All checks passed"
