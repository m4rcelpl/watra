#!/bin/sh
# Build the two USB installer images without opening a serial port.
set -eu
cd "$(dirname "$0")/../firmware"
cargo build --release
cargo build --release --features nanoc6 --target-dir target/nanoc6
