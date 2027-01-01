#!/bin/sh
# Updates a real board through a session, over every link, as the hub of this computer. The hub itself
# must not run meanwhile. The board has to be paired with it, on the cable and in a network, with
# firmware from tools/flash.sh that knows updates.
# Two releases are needed to use both places for firmware. The second one stays on the board.
# Usage: tools/test-update.sh FILE NEWER_FILE
#
# WATRA_BRIDGE is the Bluetooth helper, if it is not in hub/bridge/macos/build.
set -eu
[ -r "${1:-}" ] && [ -r "${2:-}" ] || { sed -n '2,6s/^# //p' "$0" >&2; exit 2; }
if pgrep -x watra >/dev/null; then
    echo "Stop the hub first" >&2
    exit 1
fi
first=$(cd "$(dirname "$1")" && pwd)/$(basename "$1")
second=$(cd "$(dirname "$2")" && pwd)/$(basename "$2")
cd "$(dirname "$0")/.."
export WATRA_BRIDGE="${WATRA_BRIDGE:-$PWD/hub/bridge/macos/build/WatraBluetooth.app}"

run() { # link, what happens to the new firmware, file
    echo "== $1 $2"
    WATRA_LINK=$1 WATRA_THEN=$2 WATRA_FILE=$3 \
        cargo test --release --quiet -p watra-hub updates_a_real_board -- --ignored --nocapture
}
# Not confirmed, so the restart brings the older one back.
run usb back "$first"
run ble confirm "$first"
run wifi confirm "$second"
echo "OK: updated over every link, into both places, and back once"
