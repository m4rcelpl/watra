#!/bin/sh
# Builds Watra Flash as a macOS application. A bare binary would open a Terminal window with it.
set -eu
cd "$(dirname "$0")/../flasher"
cargo build --release --locked
app="target/Watra Flash.app"
icons=target/icon.iconset
rm -rf "$app" "$icons"
mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources" "$icons"
for size in 16 32 128 256 512; do
    sips -z $size $size icon.png --out "$icons/icon_${size}x$size.png" >/dev/null
    sips -z $((2 * size)) $((2 * size)) icon.png --out "$icons/icon_${size}x$size@2x.png" >/dev/null
done
iconutil -c icns "$icons" -o "$app/Contents/Resources/icon.icns"
cp macos/Info.plist "$app/Contents/Info.plist"
cp target/release/watra-flash "$app/Contents/MacOS/watra-flash"
codesign --force --sign - "$app"
echo "Built flasher/$app"
