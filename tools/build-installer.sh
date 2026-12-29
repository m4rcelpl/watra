#!/bin/sh
# Builds the firmware for every board, for the hub to write to new ones. Does not touch any port.
set -eu
cd "$(dirname "$0")/../firmware"
while read -r board _; do
    cargo build --release --features "$board" --target-dir "target/$board"
done <boards.txt
