#!/usr/bin/env bash
# Packages the native client as a playtest download (FATE-116):
#
#   scripts/package-desktop.sh macos   <out-dir>   # Fate.app (universal) in a zip
#   scripts/package-desktop.sh windows <out-dir>   # zip: exe + "Play Fate.bat"
#   scripts/package-desktop.sh linux   <out-dir>   # tar.gz: binary + play.sh
#
# Expects release builds already made (see .github/workflows/playtest.yml):
# macOS both target/{aarch64,x86_64}-apple-darwin/release/fate-client-native,
# the others target/release/fate-client-native[.exe]. Every package starts
# the client with --playtest (scene, play mode and title menu from
# data/playtest.ron; saves in the per-user data folder). The client embeds
# its data; the vehicle models ship beside it in assets/ (FATE-119), in
# Contents/Resources on macOS. CREDITS.md ships next to README.txt, so the
# CC-BY attribution travels with every download; since FATE-134 it is
# assembled here from assets/CREDITS.base.md and the *.credit.md row files,
# exactly as `fate-tools credits-gen` does.
set -euo pipefail
cd "$(dirname "$0")/.."

os=${1:?usage: package-desktop.sh macos|windows|linux <out-dir>}
out=${2:?usage: package-desktop.sh macos|windows|linux <out-dir>}
name=${PACKAGE_NAME:-fate-playtest}
mkdir -p "$out"
out=$(cd "$out" && pwd)
stage=$(mktemp -d)
trap 'rm -rf "$stage"' EXIT

# assets/CREDITS.md: the base up to the marker line, the row files in byte
# order, then the rest of the base (fate_core::credits_files::assemble).
marker='credit rows: assembled from'
credits="$stage/CREDITS.assembled.md"
{
  sed -n "/$marker/q;p" assets/CREDITS.base.md
  find assets -name '*.credit.md' | LC_ALL=C sort | while read -r f; do
    grep -v '^[[:space:]]*$' "$f"
  done
  sed "1,/$marker/d" assets/CREDITS.base.md
} > "$credits"

readme() {
  cat <<EOF
Fate playtest build ($(git rev-parse --short HEAD 2>/dev/null || echo local))

How to start, the controls, what to try and how to send feedback:
https://raybello.github.io/fate/guides/playtest/

F8 writes a feedback note with a screenshot and a replay of your session.
EOF
}

case "$os" in
macos)
  arm=target/aarch64-apple-darwin/release/fate-client-native
  x86=target/x86_64-apple-darwin/release/fate-client-native
  app="$stage/Fate.app"
  mkdir -p "$app/Contents/MacOS"
  if [ -f "$arm" ] && [ -f "$x86" ]; then
    lipo -create "$arm" "$x86" -output "$app/Contents/MacOS/fate-client-native"
  else
    # A local, single-architecture package.
    cp target/release/fate-client-native "$app/Contents/MacOS/fate-client-native"
  fi
  cat > "$app/Contents/MacOS/Fate" <<'EOF'
#!/bin/sh
exec "$(dirname "$0")/fate-client-native" --playtest "$@"
EOF
  chmod +x "$app/Contents/MacOS/Fate" "$app/Contents/MacOS/fate-client-native"
  scripts/copy-streamed-assets.sh "$app/Contents/Resources"
  cat > "$app/Contents/Info.plist" <<EOF
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>CFBundleName</key><string>Fate</string>
  <key>CFBundleDisplayName</key><string>Fate (playtest)</string>
  <key>CFBundleIdentifier</key><string>io.github.raybello.fate</string>
  <key>CFBundleExecutable</key><string>Fate</string>
  <key>CFBundlePackageType</key><string>APPL</string>
  <key>CFBundleShortVersionString</key><string>0.1.0</string>
  <key>CFBundleVersion</key><string>$(git rev-parse --short HEAD 2>/dev/null || echo 0)</string>
  <key>LSMinimumSystemVersion</key><string>11.0</string>
  <key>NSHighResolutionCapable</key><true/>
</dict>
</plist>
EOF
  readme > "$stage/README.txt"
  echo "Unsigned for now: the first time, right-click Fate.app and choose Open." >> "$stage/README.txt"
  cp "$credits" "$stage/CREDITS.md"
  (cd "$stage" && ditto -c -k --keepParent Fate.app "$out/$name-macos.zip" \
    && zip -q "$out/$name-macos.zip" README.txt CREDITS.md)
  lipo -info "$app/Contents/MacOS/fate-client-native"
  ;;
windows)
  d="$stage/$name-windows"
  mkdir -p "$d"
  cp target/release/fate-client-native.exe "$d/"
  scripts/copy-streamed-assets.sh "$d"
  printf '@echo off\r\nstart "" "%%~dp0fate-client-native.exe" --playtest %%*\r\n' > "$d/Play Fate.bat"
  readme | sed 's/$/\r/' > "$d/README.txt"
  printf 'Double-click "Play Fate.bat". If SmartScreen warns, choose More info, then Run anyway.\r\n' >> "$d/README.txt"
  sed 's/\r*$/\r/' "$credits" > "$d/CREDITS.md"
  (cd "$stage" && 7z a -tzip -bso0 "$out/$name-windows.zip" "$name-windows" >/dev/null 2>&1 \
    || powershell -NoProfile -Command "Compress-Archive -Path '$name-windows' -DestinationPath '$(cygpath -w "$out")\\$name-windows.zip' -Force")
  ;;
linux)
  d="$stage/$name-linux"
  mkdir -p "$d"
  cp target/release/fate-client-native "$d/"
  scripts/copy-streamed-assets.sh "$d"
  cat > "$d/play.sh" <<'EOF'
#!/bin/sh
exec "$(dirname "$0")/fate-client-native" --playtest "$@"
EOF
  chmod +x "$d/play.sh" "$d/fate-client-native"
  readme > "$d/README.txt"
  echo "Run ./play.sh. Needs Vulkan drivers and libudev (installed on most desktops)." >> "$d/README.txt"
  cp "$credits" "$d/CREDITS.md"
  tar -C "$stage" -czf "$out/$name-linux.tar.gz" "$name-linux"
  ;;
*)
  echo "unknown OS $os" >&2
  exit 2
  ;;
esac
ls -la "$out"
