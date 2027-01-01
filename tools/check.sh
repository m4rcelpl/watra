#!/bin/sh
# Everything that must pass before a merge. No hardware needed.
# Usage: tools/check.sh             checks everything
#        tools/check.sh --changed   only the parts that the changes since origin/main can break
set -eu
cd "$(dirname "$0")/.."

workspace() {
    cargo fmt --all --check
    cargo clippy --workspace --all-targets --quiet -- -D warnings
    cargo test --workspace --quiet
}
firmware() {
    (cd firmware/browser && cargo fmt --check && cargo clippy --release --quiet --target wasm32-unknown-unknown -- -D warnings)
    cd firmware
    cargo fmt --check
    while read -r board _; do
        cargo clippy --release --features "$board" --target-dir "target/$board" --quiet -- -D warnings
    done <boards.txt
}
flasher() {
    cd flasher
    cargo fmt --check
    cargo clippy --locked --all-targets --quiet -- -D warnings
    cargo test --locked --quiet
}
scripts() {
    for f in web/*.js crates/watra-panel/web/*.js landing/*.js tools/*.mjs; do node --check "$f"; done
    node tools/check-language.mjs
}

# The parts that the files on the input can break.
affected() {
    echo scripts
    while read -r f; do
        case "$f" in
        "" | *.md | landing/* | tools/*.mjs) ;;
        # Watra Flash shows this one too.
        web/icon.svg) echo workspace flasher ;;
        # The workspace packs the page for the controller, exactly as the firmware does.
        web/* | crates/watra-panel/web/* | hub/* | crates/watra-sim/*) echo workspace ;;
        flasher/*) echo flasher ;;
        # Everything else is shared, or we do not know. Then nothing is left out.
        *) echo workspace firmware flasher ;;
        esac
    done
}

case "${1:-}" in
"") parts="workspace firmware flasher scripts" ;;
--changed)
    base=$(git merge-base origin/main HEAD)
    changed=$(git diff --name-only --no-renames "$base" && git ls-files --others --exclude-standard)
    parts=$(echo "$changed" | affected | tr ' ' '\n' | sort -u)
    ;;
*)
    echo "Usage: tools/check.sh [--changed]" >&2
    exit 2
    ;;
esac

logs=$(mktemp -d)
trap 'rm -rf "$logs"' EXIT
trap 'kill $(jobs -p) 2>/dev/null; exit 130' INT TERM
# The parts build in separate directories, so none waits for another.
for part in $parts; do
    (set -e; "$part") >"$logs/$part" 2>&1 &
    echo $! >"$logs/$part.pid"
done
failed=
for part in $parts; do
    wait "$(cat "$logs/$part.pid")" || failed="$failed $part"
done
# Only what failed is worth reading.
for part in $failed; do
    echo "== $part"
    cat "$logs/$part"
done >&2
[ -z "$failed" ] || { echo "Failed:$failed" >&2; exit 1; }
echo "Passed:" $parts
