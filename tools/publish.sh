#!/bin/sh
# Retry publication from the original signed images, without touching the key or a board.
set -eu
cd "$(dirname "$0")/.."
number=${1:-}
case "$number" in ''|0*|*[!0-9]*) echo "Usage: tools/publish.sh NUMBER" >&2; exit 2;; esac
tag=release-$number
archive=$HOME/.watra-release/$tag
commit=$(git rev-parse "$tag^{commit}")
[ "$commit" = "$(git rev-parse HEAD)" ] && [ -z "$(git status --porcelain)" ] ||
    { echo "Use a clean checkout of $tag" >&2; exit 1; }
[ -s "$archive/boards" ] || { echo "Missing board manifest" >&2; exit 1; }
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
out=$work/files
mkdir "$out"
source_dir=$HOME/.watra-release
if [ -e "$archive/preview" ]; then
    source_dir=$archive
    set -- --prerelease --latest=false
    echo "Wydanie testowe bez prób na sprzęcie. / Preview, not tested on hardware." >"$work/notes"
else
    set -- --latest
    echo "Wydanie stabilne / Stable release" >"$work/notes"
fi
cat >>"$work/notes" <<'NOTES'

Wybierz model zgodny z nadrukiem płytki. Plik .watra służy do aktualizacji, a .elf do pełnej instalacji przez USB.
Choose the model printed on your board. Use .watra for updates and .elf for a full USB installation.

NOTES
while read -r board model <&3; do
    grep -Fxq "$board $model" firmware/boards.txt || exit 1
    base=$board-$number
    cp "$archive/$base.elf" "$out/"
    cp "$source_dir/$model-$number.watra" "$out/$base.watra"
    espflash save-image --chip esp32c6 "$out/$base.elf" "$work/$board.bin" >/dev/null
    cargo run --locked --quiet -p watra-node --example release -- "$model" "$number" "$work/$board.bin" --verify "$out/$base.watra"
    echo "- $model ($base)" >>"$work/notes"
done 3<"$archive/boards"
if [ -f "docs/releases/$number.md" ]; then
    echo >>"$work/notes"
    cat "docs/releases/$number.md" >>"$work/notes"
fi
mkdir -p "dist/$tag"
cp "$out"/* "dist/$tag/"
git push origin "refs/tags/$tag"
# Only accept the build of this exact tag and commit.
run=
for delay in 1 2 4 8 16 32; do
    run=$(gh run list --workflow flash.yml --commit "$commit" --json headBranch,databaseId --jq "map(select(.headBranch == \"$tag\"))[0].databaseId // empty")
    [ -z "$run" ] || break
    sleep "$delay"
done
[ -n "$run" ] || { echo "No build for $tag. Dispatch flash.yml on that tag and retry." >&2; exit 1; }
gh run watch "$run" --exit-status --interval 15
gh run download "$run" --pattern 'flash-*' --dir "$work/apps"
for name in macOS.zip Windows.exe Linux; do
    cp "$work/apps/flash-${name%%.*}/Watra-Flash-$name" "$out/"
done
(cd "$out" && shasum -a 256 ./* >SHA256SUMS && shasum -a 256 -c SHA256SUMS)
cp "$out"/* "dist/$tag/"
gh release create "$tag" --verify-tag --title "Watra $number" --notes-file "$work/notes" "$@" "$out"/*
if [ ! -e "$archive/preview" ]; then
    tools/deploy-firmware.sh "$number"
fi
