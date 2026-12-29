#!/bin/sh
# Makes a signed release of the firmware for every board in firmware/boards.txt, for updates without
# the cable. It first has to run on each of them: firmware that fails in its first moments cannot be
# taken back over the network. A board that is not at hand can follow later, from the same commit.
# Usage: tools/release.sh [port]
#        tools/release.sh key    makes the key, once
#
# The key and the releases are in ~/.watra-release. The key opens with a password from the keychain of
# macOS, which asks before it hands it out. Keep a copy of both: without them the next update of every
# device needs the cable.
set -eu
cd "$(dirname "$0")/../firmware"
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
wanted_port=${1:-}

file() { echo "$home/$1-$number.watra"; } # model
missing() {
    while read -r _ model; do [ -e "$(file "$model")" ] || echo "$model"; done <boards.txt
}
commit=$(git rev-parse HEAD)
last=$(git tag --list 'release-*' | sed 's/^release-//' | sort -n | tail -n 1)
number=${last:-0}
if [ "$number" -gt 0 ] && [ "$(git rev-parse "release-$number^{commit}")" = "$commit" ] && [ -n "$(missing)" ]; then
    new=
    echo "Release $number goes on with the boards that it lacks"
else
    new=yes
    number=$((number + 1))
    # As in a clone without the tags. Two different images must never have the same number.
    [ "$(missing)" = "$(cut -d ' ' -f 2- boards.txt)" ] || { echo "Release $number is there already, but its tag is not" >&2; exit 1; }
    echo "Release $number"
fi
../tools/check.sh

work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
# Not from here, where cargo builds for the board.
release() { (cd .. && cargo run --quiet -p watra-node --example release "$@"); }
# All of them before the first board is touched: one that cannot be built stops the release.
while read -r board model <&3; do
    [ ! -e "$(file "$model")" ] || continue
    echo "Building for $model"
    WATRA_RELEASE=$number cargo build --release --features "$board" --target-dir "target/$board"
    espflash save-image --chip esp32c6 "target/$board/riscv32imac-unknown-none-elf/release/watra-esp32c6" "$work/$board" >/dev/null
    # As in partitions.csv.
    [ "$(wc -c <"$work/$board")" -le $((0x1F0000)) ] || { echo "The image for $model is too big" >&2; exit 1; }
    release "$model" "$number" "$work/$board" >"$work/$board.head"
done 3<boards.txt

# Runs the very bytes that get signed, not another build of them.
try() ( # board, model
    set -e
    port=$wanted_port
    . ../tools/board.sh
    # The model in the image that is there now, see release.rs. Older ones do not tell theirs.
    espflash read-flash --port "$port" --non-interactive --after no-reset 0x10050 32 "$tmp/model" >/dev/null
    found=$(LC_ALL=C tr -d '\000' <"$tmp/model")
    if [ "$found" != "$2" ] && cut -d ' ' -f 2- boards.txt | LC_ALL=C grep -qxF -- "$found"; then
        echo "This board is a $found, not a $2" >&2
        exit 1
    fi
    espflash erase-parts --port "$port" --non-interactive --after no-reset --partition-table partitions.csv otadata
    espflash write-bin --port "$port" --non-interactive 0x10000 "$work/$1"
    echo "It runs. Listening for 20 seconds"
    listen
    sleep 20
    stop_listening
    starts=$(LC_ALL=C grep -ao "watra $number start" "$tmp/log" | wc -l)
    if [ "$starts" -ne 1 ] || ! LC_ALL=C grep -aq 'heap free' "$tmp/log" || LC_ALL=C grep -aq 'panic: ' "$tmp/log"; then
        echo "It does not run well. tools/flash.sh $1 repairs the board" >&2
        exit 1
    fi
)
while read -r board model <&3; do
    [ -e "$work/$board" ] || continue
    printf 'Connect the %s alone and press Enter, or type s to leave it for later: ' "$model"
    # Without anybody to answer, nothing is known about what is on the cable.
    read -r answer || answer=s
    if [ "$answer" = s ]; then
        echo
        continue
    fi
    # Not in an "if": there the shell would go on after an error inside.
    set +e
    try "$board" "$model"
    status=$?
    set -e
    [ "$status" -eq 0 ] || { echo "FAILED on $model, so nothing is signed for any board" >&2; exit 1; }
    touch "$work/$board.runs"
done 3<boards.txt
if [ -z "$(find "$work" -name '*.runs')" ]; then
    echo "It ran on no board, so there is nothing to sign" >&2
    exit 1
fi

echo "macOS now asks for the password of the key"
password=$(security find-generic-password -s "$item" -w)
while read -r board model <&3; do
    [ -e "$work/$board.runs" ] || continue
    printf '%s\n' "$password" | openssl dgst -sha256 -sign "$key" -passin stdin -out "$work/signature" "$work/$board.head"
    release "$model" "$number" "$work/$board" "$work/signature" >"$work/$board.watra"
done 3<boards.txt
# Fails if somebody else took the number meanwhile.
[ -z "$new" ] || git tag "release-$number" "$commit"
while read -r board model <&3; do
    [ -e "$work/$board.watra" ] || continue
    mv "$work/$board.watra" "$(file "$model")"
    echo "OK: $(file "$model")"
done 3<boards.txt
if [ -n "$(missing)" ]; then
    echo "Release $number is NOT COMPLETE. These boards get no update yet:" >&2
    missing >&2
    echo "Run tools/release.sh again before the next commit, with such a board on the cable" >&2
    exit 1
fi
echo "Release $number is complete, for every board"
