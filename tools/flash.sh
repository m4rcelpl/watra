#!/bin/sh
# Builds the firmware and writes it to the board. Settings and keys on the board stay.
# Usage: tools/flash.sh [nanoc6] [port]
#        nanoc6 is for the M5Stack NanoC6, which has its LED and pins elsewhere
set -eu
cd "$(dirname "$0")/../firmware"
target=target
features=
if [ "${1:-}" = nanoc6 ]; then
    # As in tools/build-installer.sh.
    target=target/nanoc6
    features="--features nanoc6"
    shift
fi
port=${1:-}
. ../tools/board.sh
# shellcheck disable=SC2086 # two words, or none
cargo build --release $features --target-dir "$target"
espflash flash --port "$port" --non-interactive --partition-table partitions.csv \
    --target-app-partition ota_0 --erase-parts otadata \
    "$target"/riscv32imac-unknown-none-elf/release/watra-esp32c6
