#!/bin/sh
# Collect local macOS builds without opening a serial port.
set -eu
cd "$(dirname "$0")/.."
tools/build-installer.sh
tools/build-bridge.sh
tools/build-flasher-app.sh
cargo build --locked --release -p watra-hub

mkdir -p dist/firmware
while read -r board _; do
    cp "firmware/target/$board/riscv32imac-unknown-none-elf/release/watra-esp32c6" "dist/firmware/$board.elf"
done <firmware/boards.txt
cp target/release/watra dist/watra
ditto "flasher/target/Watra Flash.app" "dist/Watra Flash.app"
ditto hub/bridge/macos/build/WatraBluetooth.app dist/WatraBluetooth.app
echo "Built local applications and firmware in dist/"
