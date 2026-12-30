#!/usr/bin/env bash
# Assembles the hosted playtest build (FATE-116) from a web build:
#   scripts/web-play-package.sh [dist/web] [site/play]
# copies the wasm and JS, the cross-origin isolation worker (coi-sw.js), the
# asset pack (fate.pak and its volumes, read on demand) and
# an index.html that starts the playtest scene (`?playtest=1`, from
# data/playtest.ron) when the URL has no options. The docs workflow runs it
# into site/play before deploying GitHub Pages; CI runs it on every PR.
set -euo pipefail
cd "$(dirname "$0")/.."

src=${1:-dist/web}
out=${2:-site/play}
[ -f "$src/fate_client_web_bg.wasm" ] || { echo "no web build in $src (run scripts/web-build.sh)" >&2; exit 2; }

mkdir -p "$out"
cp "$src"/fate_client_web.js "$src"/fate_client_web_bg.wasm "$out"/
cp crates/client-web/web/coi.js crates/client-web/web/coi-sw.js crates/client-web/web/account.js "$out"/
# The streamed assets: the index and its volumes (FATE-65). Volumes of an
# earlier package have other names.
[ -f "$src/fate.pak" ] || { echo "no $src/fate.pak (run scripts/build-pak.sh)" >&2; exit 2; }
rm -f "$out"/fate-vol.*.pak
cp "$src"/fate.pak "$src"/fate-vol.*.pak "$out"/
sed 's|<html lang="en">|<html lang="en" data-default-query="?playtest=1">|' \
  crates/client-web/web/index.html > "$out/index.html"
grep -q 'data-default-query="?playtest=1"' "$out/index.html" \
  || { echo "index.html: could not set the playtest default" >&2; exit 1; }
echo "playtest build in $out ($(du -sh "$out" | cut -f1))"
