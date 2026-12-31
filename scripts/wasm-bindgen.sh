#!/usr/bin/env bash
# Runs wasm-bindgen for the web client (FATE-132, the wasm diet), or for its
# lobby module (fate_lobby_web, FATE-60) with that module's name in the files:
#
# - <out>/fate_client_web.js and <out>/fate_client_web_bg.wasm, the served
#   build, without the function-name section (3.15 MB raw, about 0.43 MB gzip);
# - <out>/fate_client_web_bg.names.wasm, the same module with its names, for
#   reading browser panic stacks (`wasm-function[N]`). It is not served: CI
#   and the docs deploy upload it as a build artefact. Both files have the
#   same function indices; see docs/guides/ci.md, "Reading a web panic".
#
#   scripts/wasm-bindgen.sh <in.wasm> <out-dir>
#   env WASM_BINDGEN=path  wasm-bindgen CLI to use (default: the one on PATH)
set -euo pipefail

in=${1:?usage: wasm-bindgen.sh <in.wasm> <out-dir>}
out=${2:?usage: wasm-bindgen.sh <in.wasm> <out-dir>}
wb=${WASM_BINDGEN:-wasm-bindgen}

name=$(basename "$in" .wasm)
names=$(mktemp -d)
trap 'rm -rf "$names"' EXIT
"$wb" --target web --no-typescript --out-dir "$names" "$in"
"$wb" --target web --no-typescript --remove-name-section --out-dir "$out" "$in"
cp "$names/${name}_bg.wasm" "$out/${name}_bg.names.wasm"
