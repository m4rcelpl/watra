#!/bin/sh
# Everything that must pass before a commit. No hardware needed.
set -eu
cd "$(dirname "$0")/.."
cargo fmt --all --check
cargo clippy --workspace --all-targets --quiet -- -D warnings
cargo test --workspace --quiet
(cd firmware && cargo fmt --check && cargo clippy --release --quiet -- -D warnings)
(cd firmware && cargo clippy --release --features nanoc6 --target-dir target/nanoc6 --quiet -- -D warnings)
(cd firmware/browser && cargo fmt --check && cargo clippy --release --quiet --target wasm32-unknown-unknown -- -D warnings)
for f in web/*.js crates/watra-panel/web/*.js; do node --check "$f"; done
echo "All checks passed"
