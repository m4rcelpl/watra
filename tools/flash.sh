#!/bin/sh
# Builds the firmware and writes it to the board. Settings and keys on the board stay.
# Usage: tools/flash.sh [port]
set -eu
cd "$(dirname "$0")/../firmware"
port=${1:-$(ls /dev/cu.usbmodem* /dev/ttyACM* 2>/dev/null | head -n 1)}
[ -n "$port" ] || { echo "No board found. A sleeping one is found when it wakes up, or in boot mode: hold BOOT, press RESET" >&2; exit 1; }
if command -v lsof >/dev/null && lsof "$port" >/dev/null 2>&1; then
    echo "$port is in use. Stop the hub first." >&2
    exit 1
fi
cargo build --release
exec espflash flash --port "$port" --non-interactive --partition-table partitions.csv \
    --target-app-partition ota_0 --erase-parts otadata \
    target/riscv32imac-unknown-none-elf/release/watra-esp32c6
