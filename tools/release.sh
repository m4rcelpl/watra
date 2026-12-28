#!/bin/sh
# Makes a signed release of the firmware, for updates without the cable. It first has to run on the
# board on the cable: firmware that fails in its first moments cannot be taken back over the network.
# Usage: tools/release.sh [port]
#        tools/release.sh key    makes the key, once
#
# The key and the releases are in ~/.watra-release. The key opens with a password from the keychain of
# macOS, which asks before it hands it out. Keep a copy of both: without them the next update of every
# device needs the cable.
set -eu
cd "$(dirname "$0")/../firmware"
model=ESP32-C6
home=~/.watra-release
key=$home/key.pem
item=watra-release
umask 077

if [ "${1:-}" = key ]; then
    if [ -e "$key" ] || security find-generic-password -s "$item" >/dev/null 2>&1; then
        echo "There is a key already. Devices take updates only from that one." >&2
        exit 1
    fi
    mkdir -p "$home"
    password=$(openssl rand -hex 32)
    # Through the input, because everybody can see the arguments of a program. -T "": no program gets
    # the password without a question, not even this one.
    echo "add-generic-password -a watra -s $item -T \"\" -w $password" | security -i
    security find-generic-password -s "$item" >/dev/null || { echo "The keychain did not take the password" >&2; exit 1; }
    echo "$password" | openssl genpkey -algorithm EC -pkeyopt ec_paramgen_curve:P-256 -aes-256-cbc -pass stdin -out "$key"
    # The point is at the end of the DER form, 65 bytes.
    echo "$password" | openssl pkey -in "$key" -passin stdin -pubout -outform DER | tail -c 65 >../crates/watra-node/src/release.pub
    [ "$(wc -c <../crates/watra-node/src/release.pub)" -eq 65 ] || { echo "openssl did not make a key" >&2; exit 1; }
    echo "Made $key. Commit crates/watra-node/src/release.pub"
    exit
fi

[ -e "$key" ] || { echo "No key. Make it with: tools/release.sh key" >&2; exit 1; }
[ -z "$(git status --porcelain)" ] || { echo "Commit first: a release has to be found again" >&2; exit 1; }
port=${1:-}
. ../tools/board.sh
last=$(git tag --list 'release-*' | sed 's/^release-//' | sort -n | tail -n 1)
number=$((${last:-0} + 1))
commit=$(git rev-parse HEAD)
# As in a clone without the tags. Two different images must never have the same number.
[ ! -e "$home/$model-$number.watra" ] || { echo "Release $number is there already, but its tag is not" >&2; exit 1; }
echo "Release $number"
../tools/check.sh
WATRA_RELEASE=$number cargo build --release
espflash save-image --chip esp32c6 target/riscv32imac-unknown-none-elf/release/watra-esp32c6 "$tmp/image" >/dev/null
# As in partitions.csv.
[ "$(wc -c <"$tmp/image")" -le $((0x1F0000)) ] || { echo "The image is too big" >&2; exit 1; }
# Not from here, where cargo builds for the board.
release() { (cd .. && cargo run --quiet -p watra-node --example release "$model" "$number" "$tmp/image" "$@"); }
release >"$tmp/head"

# The very bytes that get signed, not another build of them.
espflash erase-parts --port "$port" --non-interactive --after no-reset --partition-table partitions.csv otadata
espflash write-bin --port "$port" --non-interactive 0x10000 "$tmp/image"
echo "It runs. Listening for 20 seconds"
listen
sleep 20
stop_listening
starts=$(LC_ALL=C grep -ao "watra $number start" "$tmp/log" | wc -l)
if [ "$starts" -ne 1 ] || ! LC_ALL=C grep -aq 'heap free' "$tmp/log" || LC_ALL=C grep -aq 'panic: ' "$tmp/log"; then
    echo "FAILED: it does not run well, so it is not signed. tools/flash.sh repairs the board" >&2
    exit 1
fi

echo "macOS now asks for the password of the key"
security find-generic-password -s "$item" -w | openssl dgst -sha256 -sign "$key" -passin stdin -out "$tmp/signature" "$tmp/head"
release "$tmp/signature" >"$tmp/file"
# Fails if somebody else took the number meanwhile.
git tag "release-$number" "$commit"
mv "$tmp/file" "$home/$model-$number.watra"
echo "OK: $home/$model-$number.watra"
