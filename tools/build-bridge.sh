#!/bin/sh
# Builds the Bluetooth helper for macOS. Needs the Xcode command line tools.
set -eu
cd "$(dirname "$0")/../hub/bridge/macos"
app=build/WatraBluetooth.app/Contents
mkdir -p "$app/MacOS"
cp Info.plist "$app/Info.plist"
swiftc -O -swift-version 5 main.swift -o "$app/MacOS/WatraBluetooth"
codesign --force --sign - build/WatraBluetooth.app
echo "Built hub/bridge/macos/build/WatraBluetooth.app"
