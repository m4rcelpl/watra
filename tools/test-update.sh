#!/bin/sh
# Updates a real board through a session, as the hub of this computer, which must not run meanwhile.
# The board needs firmware that knows updates, with a lower number than the file, and has to be paired.
# Usage: tools/test-update.sh usb|wifi|ble confirm|back FILE
#   confirm: keeps the new firmware. back: does not, and restarts, so that the older one comes back
#   ble: WATRA_BRIDGE is the Bluetooth helper, if it is not in bridge/macos/build
set -eu
case "${1:-} ${2:-}" in
    "usb confirm" | "usb back" | "wifi confirm" | "wifi back" | "ble confirm" | "ble back") ;;
    *) sed -n '2,7s/^# //p' "$0" >&2; exit 2 ;;
esac
[ -r "${3:-}" ] || { echo "No file: ${3:-}" >&2; exit 2; }
if pgrep -x watra >/dev/null; then
    echo "Stop the hub first" >&2
    exit 1
fi
file=$(cd "$(dirname "$3")" && pwd)/$(basename "$3")
cd "$(dirname "$0")/.."
WATRA_LINK=$1 WATRA_THEN=$2 WATRA_FILE=$file WATRA_BRIDGE=${WATRA_BRIDGE:-$PWD/bridge/macos/build/WatraBluetooth.app} \
    cargo test --release --quiet -p watra-hub updates_a_real_board -- --ignored --nocapture
