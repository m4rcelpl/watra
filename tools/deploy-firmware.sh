#!/bin/sh
# Rebuild the stable download tree from published releases on every Pages deployment.
set -eu
cd "$(dirname "$0")/.."
: "${WATRA_PAGES_PROJECT:?Set WATRA_PAGES_PROJECT to your Cloudflare Pages project}"
number=${1:-}
case "$number" in ''|0*|*[!0-9]*) exit 2;; esac
[ "$(git rev-parse HEAD)" = "$(git rev-parse "release-$number^{commit}")" ]
[ -z "$(git status --porcelain)" ]
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
gh api --paginate 'repos/{owner}/{repo}/releases?per_page=100' --jq '.[] | select(.draft == false and .prerelease == false) | .tag_name' >"$work/tags"
sed -n 's/^release-\([1-9][0-9]*\)$/\1/p' "$work/tags" | sort -n >"$work/numbers"
[ "$(tail -1 "$work/numbers")" = "$number" ] || { echo "Deploy only the latest stable release" >&2; exit 1; }
mkdir "$work/site"
git archive HEAD:landing | tar -xf - -C "$work/site"
while read -r n <&3; do
    mkdir "$work/$n"
    gh release download "release-$n" -p '*.watra' -p '*.elf' -D "$work/$n"
    for file in "$work/$n"/*.watra; do
        board=$(basename "$file" "-$n.watra")
        model=$(awk -v b="$board" '$1==b {sub(/^[^ ]+ /,""); print}' firmware/boards.txt)
        [ -n "$model" ]
        espflash save-image --chip esp32c6 "$work/$n/$board-$n.elf" "$work/$n/$board.bin" >/dev/null
        cargo run --locked --quiet -p watra-node --example release -- "$model" "$n" "$work/$n/$board.bin" --verify "$file"
        dir=$work/site/firmware/$board
        mkdir -p "$dir"
        cp "$file" "$dir/$n.watra"
        head -c 128 "$file" >"$dir/latest"
    done
done 3<"$work/numbers"
wrangler pages deploy "$work/site" --project-name "$WATRA_PAGES_PROJECT" --branch main
for file in "$work/site"/firmware/*/*; do
    curl -fsS --http1.1 --retry 4 "https://watra.cc/${file#"$work/site/"}" -o "$work/fetched"
    cmp "$file" "$work/fetched"
done
