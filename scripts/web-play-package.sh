#!/usr/bin/env bash
# Assembles the hosted playtest build (FATE-116) from a web build:
#   scripts/web-play-package.sh [dist/web] [site/play]
# copies the wasm and JS, the cross-origin isolation worker (coi-sw.js), the
# vehicle models (assets/vehicles, fetched on demand) and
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
# The vehicle models, fetched by the client on demand (FATE-119).
scripts/copy-streamed-assets.sh "$out"
# The sim's geometry-only models (FATE-132), from the web build.
[ -d "$src/assets/sim" ] || { echo "no $src/assets/sim (run scripts/copy-sim-models.sh)" >&2; exit 2; }
mkdir -p "$out/assets/sim"
cp -R "$src/assets/sim/." "$out/assets/sim/"
sed 's|<html lang="en">|<html lang="en" data-default-query="?playtest=1">|' \
  crates/client-web/web/index.html > "$out/index.html"
grep -q 'data-default-query="?playtest=1"' "$out/index.html" \
  || { echo "index.html: could not set the playtest default" >&2; exit 1; }
echo "playtest build in $out ($(du -sh "$out" | cut -f1))"
