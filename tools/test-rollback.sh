#!/bin/sh
# Shows on a real board that firmware which breaks gives its place back. Run tools/flash.sh first:
# this writes only the second place for firmware, so the first one and the settings stay.
# Usage: tools/test-rollback.sh panic|hang|settings|wifi|bluetooth|silent [port]
#   panic, hang: breaks 5 seconds after the start. settings: cannot read the settings
#   wifi, bluetooth: that radio does not start. Bluetooth only does on a paired board
#   silent: works, but nobody confirms it (10 minutes)
set -eu
cd "$(dirname "$0")/../firmware"
case "${1:-}" in
    panic | hang | settings) wait=60 radio= ;;
    wifi) wait=60 radio=Wi-Fi ;;
    bluetooth) wait=60 radio=Bluetooth ;;
    silent) wait=630 radio= ;;
    *) sed -n '2,7s/^# //p' "../tools/$(basename "$0")" >&2; exit 2 ;;
esac
port=${2:-}
# The wrong one drives the wrong pins.
board=${WATRA_BOARD:?Set WATRA_BOARD to a board from firmware/boards.txt}
. ../tools/board.sh

entry() { # number of the entry
    espflash read-flash --port "$port" --non-interactive "$1" 32 "$tmp/read" >/dev/null 2>&1
    od -An -v -tx1 "$tmp/read" | tr -d ' \n'
}
# Only the sum, because the settings hold keys.
settings() {
    espflash read-flash --port "$port" --non-interactive 0x9000 0x2000 "$tmp/settings" >/dev/null 2>&1
    shasum -a 256 <"$tmp/settings"
    rm "$tmp/settings"
}
ones() { printf 'ff%.0s' $(seq "$1"); }
first=01000000$(ones 20)020000009a984347
empty=$(ones 32)
if [ "$(entry 0xd000)" != "$first" ] || [ "$(entry 0xe000)" != "$empty" ]; then
    echo "The board does not run from its first place. Run tools/flash.sh first." >&2
    exit 1
fi
before=$(settings)

# Not where flash.sh and the hub look for firmware, so that nobody installs this one by mistake.
WATRA_BROKEN=$1 cargo build --release --features "$board" --target-dir target/broken
espflash save-image --chip esp32c6 target/broken/riscv32imac-unknown-none-elf/release/watra-esp32c6 "$tmp/image" >/dev/null
# Selects the second place, on trial: number 2, empty state, CRC.
{
    printf '\002\000\000\000'
    head -c 24 /dev/zero | LC_ALL=C tr '\000' '\377'
    printf '\164\067\366\125'
} >"$tmp/entry"
espflash write-bin --port "$port" --non-interactive --after no-reset 0x200000 "$tmp/image"
espflash write-bin --port "$port" --non-interactive 0xe000 "$tmp/entry"
echo "The new firmware runs. Waiting at most $wait seconds for the old one"
listen
end=$(($(date +%s) + wait))
# The old firmware starts after a restart by software, the new one after that of espflash.
until LC_ALL=C grep -aq 'start, reset: Some(CoreSw)' "$tmp/log" 2>/dev/null || [ "$(date +%s)" -ge "$end" ]; do sleep 1; done
[ -z "$radio" ] || sleep 4
stop_listening
LC_ALL=C grep -aoE 'watra [0-9.]+ start, reset: [A-Za-z0-9()]+|new firmware on trial|broken on purpose|(Wi-Fi|Bluetooth) runs|no settings that this new firmware can read' "$tmp/log" || true
# The new firmware never says this. The old one has to start the radio at once, without the wait after a failure.
if [ -n "$radio" ] && ! LC_ALL=C grep -aq "$radio runs" "$tmp/log"; then
    echo "FAILED: $radio does not run in the old firmware" >&2
    exit 1
fi
# Only the new firmware itself erases its entry, and only at its second start.
if [ "$(entry 0xe000)" = "$empty" ] && [ "$(entry 0xd000)" = "$first" ]; then
    [ "$(settings)" = "$before" ] || { echo "FAILED: the board went back, but its settings changed" >&2; exit 1; }
    echo "OK: the board went back, with the same settings"
else
    echo "FAILED: the new firmware is still selected. tools/flash.sh repairs the board" >&2
    exit 1
fi
