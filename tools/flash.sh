#!/bin/sh
# Builds the firmware and writes it to the board. Settings and keys on the board stay.
# Usage: tools/flash.sh BOARD [port]
#        BOARD is the first word of a line in firmware/boards.txt. There is no default, because the
#        firmware of another board drives the wrong pins
set -eu
cd "$(dirname "$0")/../firmware"
board=${1:-}
if [ -z "$board" ] || ! cut -d ' ' -f 1 boards.txt | grep -qxF -- "$board"; then
    echo "Usage: tools/flash.sh BOARD [port], with one of these boards:" >&2
    cat boards.txt >&2
    exit 2
fi
port=${2:-}
. ../tools/board.sh
cargo build --release --features "$board" --target-dir "target/$board"
espflash flash --port "$port" --non-interactive --partition-table partitions.csv \
    --target-app-partition ota_0 --erase-parts otadata \
    "target/$board/riscv32imac-unknown-none-elf/release/watra-esp32c6"
