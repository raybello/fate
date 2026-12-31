#!/usr/bin/env bash
# Assembles the hosted playtest build (FATE-116) from a web build:
#   scripts/web-play-package.sh [dist/web] [site/play]
# copies the wasm and JS, the cross-origin isolation worker (coi-sw.js), the
# asset pack (fate.pak and its volumes, read on demand) and
# an index.html that starts the playtest scene (`?playtest=1`, from
# data/playtest.ron) when the URL has no options. The docs workflow runs it
# into site/play before deploying GitHub Pages; CI runs it on every PR.
#
# With FATE_OIDC_ISSUER and FATE_OIDC_WEB_CLIENT set (the docs workflow takes
# them from repository variables), the page names that identity provider for
# linking and recovering accounts (data-oidc-issuer, data-oidc-client;
# docs/guides/sign-in-provider.md). Without them it has none, as before.
set -euo pipefail
cd "$(dirname "$0")/.."

src=${1:-dist/web}
out=${2:-site/play}
[ -f "$src/fate_client_web_bg.wasm" ] || { echo "no web build in $src (run scripts/web-build.sh)" >&2; exit 2; }

# A file's content hash, for its name.
hash() { { sha256sum "$1" 2>/dev/null || shasum -a 256 "$1"; } | cut -c1-16; }

# Copies wasm module $1 and its JS into <out>/h/ under hashed names; prints
# the JS's.
module() {
  local wasm js
  wasm=$1_bg.$(hash "$src/$1_bg.wasm").wasm
  cp "$src/$1_bg.wasm" "$out/h/$wasm"
  # The JS loads the wasm by name from its own folder.
  sed "s/$1_bg\.wasm/$wasm/g" "$src/$1.js" > "$out/h/js"
  grep -q "$wasm" "$out/h/js" || { echo "$1.js does not name its wasm" >&2; return 1; }
  js=$1.$(hash "$out/h/js").js
  mv "$out/h/js" "$out/h/$js"
  echo "$js"
}

# <out>/h/ holds only files named by their content, which browsers may keep
# for a year (tools/deploy/web/_headers): the wasm modules and their JS, the asset pack's
# index and volumes (FATE-65). Rebuilt each time, so no old names pile up.
rm -rf "$out/h"
mkdir -p "$out/h"
js=$(module fate_client_web)
# Online play's lobby, which the page loads only when it needs it (FATE-60).
[ -f "$src/fate_lobby_web_bg.wasm" ] || { echo "no lobby module in $src (run scripts/lobby-build.sh)" >&2; exit 2; }
lobby=$(module fate_lobby_web)
[ -f "$src/fate.pak" ] || { echo "no $src/fate.pak (run scripts/build-pak.sh)" >&2; exit 2; }
pak=fate.$(hash "$src/fate.pak").pak
cp "$src/fate.pak" "$out/h/$pak"
cp "$src"/fate-vol.*.pak "$out/h/"

# These keep their names, and browsers check them on every visit. The plain
# fate.pak is how a page that was open during a deploy finds the new volumes.
cp "$src/fate.pak" crates/client-web/web/coi.js crates/client-web/web/coi-sw.js "$out"/
# The network worker for joining a server (FATE-55); the page names it.
cp crates/transport/web/ring.js crates/transport/web/net-worker.js "$out"/
# The sign-in imports the client's JS too: the same file as the page's, or the
# browser would start a second copy of the wasm.
sed "s|\./fate_client_web\.js|./h/$js|" crates/client-web/web/account.js > "$out/account.js"
grep -qF "./h/$js" "$out/account.js" || { echo "account.js: could not set ./h/$js" >&2; exit 1; }
sed -e "s|<html lang=\"en\">|<html lang=\"en\" data-default-query=\"?playtest=1\" data-pak=\"h/$pak\">|" \
  -e "s|\./fate_client_web\.js|./h/$js|" \
  -e "s|\./fate_lobby_web\.js|./h/$lobby|" \
  crates/client-web/web/index.html > "$out/index.html"
for want in 'data-default-query="?playtest=1"' "data-pak=\"h/$pak\"" "./h/$js" "./h/$lobby"; do
  grep -qF "$want" "$out/index.html" || { echo "index.html: could not set $want" >&2; exit 1; }
done
issuer=${FATE_OIDC_ISSUER:-}
client=${FATE_OIDC_WEB_CLIENT:-}
if [ -n "$issuer" ] || [ -n "$client" ]; then
  [ -n "$issuer" ] && [ -n "$client" ] ||
    { echo "FATE_OIDC_ISSUER and FATE_OIDC_WEB_CLIENT go together" >&2; exit 1; }
  case "$issuer$client" in
    *[\"\<\>\|\ ]*) echo "FATE_OIDC_ISSUER or FATE_OIDC_WEB_CLIENT has a character a URL or id cannot" >&2; exit 1 ;;
  esac
  sed -i.bak "s|<html lang=\"en\" |<html lang=\"en\" data-oidc-issuer=\"$issuer\" data-oidc-client=\"$client\" |" "$out/index.html"
  rm -f "$out/index.html.bak"
  grep -qF "data-oidc-client=\"$client\"" "$out/index.html" || { echo "index.html: could not set the provider" >&2; exit 1; }
  echo "identity provider: $issuer (client $client)"
fi
echo "playtest build in $out ($(du -sh "$out" | cut -f1))"
