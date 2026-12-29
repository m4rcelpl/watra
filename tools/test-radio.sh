#!/bin/sh
# Shows on a real board that a radio which crashes the start does not take the other links with it.
# The settings stay. Run tools/flash.sh afterwards, because this firmware breaks on purpose.
# Usage: tools/test-radio.sh wifi|wifi-hang|bluetooth [port]
#   The board must be paired, or Bluetooth stays off. Takes about 2 minutes
set -eu
cd "$(dirname "$0")/../firmware"
case "${1:-}" in
    wifi | wifi-hang) other=Bluetooth ;;
    bluetooth) other=Wi-Fi ;;
    *) sed -n '2,5s/^# //p' "../tools/$(basename "$0")" >&2; exit 2 ;;
esac
port=${2:-}
# The wrong one drives the wrong pins.
board=${WATRA_BOARD:?Set WATRA_BOARD to a board from firmware/boards.txt}
. ../tools/board.sh

# Not where the hub looks for firmware, so that nobody installs this one by mistake.
WATRA_BROKEN=$1 cargo build --release --features "$board" --target-dir target/broken
espflash flash --port "$port" --non-interactive --partition-table partitions.csv \
    --target-app-partition ota_0 --erase-parts otadata \
    target/broken/riscv32imac-unknown-none-elf/release/watra-esp32c6
listen
echo "Waiting for the first failure, and for the next attempt a minute later"
sleep 100
stop_listening
LC_ALL=C grep -aoE 'watra [0-9.]+ start, reset: [A-Za-z0-9()]+|broken on purpose|(Wi-Fi|Bluetooth) runs, heap free: [0-9]+' "$tmp/log" || true
# The first failure, the second one after a minute, and nothing in between: that is no endless loop.
# Counted one by one, because packets without a line end lie between the messages.
starts=$(LC_ALL=C grep -aoE 'start, reset: Some\((CoreSw|SysRtcWdt|CoreRtcWdt)\)' "$tmp/log" | wc -l)
if [ "$starts" -eq 2 ] && LC_ALL=C grep -aq "$other runs" "$tmp/log"; then
    echo "OK: $other runs without the broken radio, which got a second chance. Now run tools/flash.sh"
else
    echo "FAILED: $starts restarts instead of 2, or $other does not run. tools/flash.sh repairs the board" >&2
    exit 1
fi
