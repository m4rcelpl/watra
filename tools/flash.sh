#!/bin/sh
# Builds the firmware and writes it to the board. Settings and keys on the board stay.
# Usage: tools/flash.sh [port]
set -eu
cd "$(dirname "$0")/../firmware"
port=${1:-}
. ../tools/board.sh
cargo build --release
espflash flash --port "$port" --non-interactive --partition-table partitions.csv \
    --target-app-partition ota_0 --erase-parts otadata \
    target/riscv32imac-unknown-none-elf/release/watra-esp32c6
