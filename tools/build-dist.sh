#!/bin/sh
# Collect local macOS builds without opening a serial port.
set -eu
cd "$(dirname "$0")/.."
tools/build-installer.sh
tools/build-bridge.sh
(cd flasher && cargo build --release --locked)
cargo build --locked --release -p watra-hub

mkdir -p dist/firmware
while read -r board _; do
    cp "firmware/target/$board/riscv32imac-unknown-none-elf/release/watra-esp32c6" "dist/firmware/$board.elf"
done <firmware/boards.txt
cp target/release/watra dist/watra
cp flasher/target/release/watra-flash "dist/Watra Flash"
ditto hub/bridge/macos/build/WatraBluetooth.app dist/WatraBluetooth.app
echo "Built local applications and firmware in dist/"
