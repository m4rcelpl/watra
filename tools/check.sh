#!/bin/sh
# Everything that must pass before a commit. No hardware needed.
set -eu
cd "$(dirname "$0")/.."
cargo fmt --all --check
cargo clippy --workspace --all-targets --quiet -- -D warnings
cargo test --workspace --quiet
(
    cd firmware
    cargo fmt --check
    while read -r board _; do
        cargo clippy --release --features "$board" --target-dir "target/$board" --quiet -- -D warnings
    done <boards.txt
)
(cd firmware/browser && cargo fmt --check && cargo clippy --release --quiet --target wasm32-unknown-unknown -- -D warnings)
(cd flasher && cargo fmt --check && cargo clippy --locked --all-targets --quiet -- -D warnings && cargo test --locked --quiet)
for f in web/*.js crates/watra-panel/web/*.js landing/*.js tools/*.mjs; do node --check "$f"; done
node tools/check-language.mjs
echo "All checks passed"
