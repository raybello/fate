#!/usr/bin/env bash
# Packages the native client as a playtest download (FATE-116), or as a
# release (FATE-65) when RELEASE_VERSION is set:
#
#   scripts/package-desktop.sh macos   <out-dir>   # Fate.app (universal) in a zip
#   scripts/package-desktop.sh windows <out-dir>   # zip: exe + "Play Fate.bat"
#   scripts/package-desktop.sh linux   <out-dir>   # tar.gz: binary + play.sh
#
#   RELEASE_VERSION=0.2.0 scripts/package-desktop.sh macos   <out-dir>  # fate-0.2.0-macos.dmg
#   RELEASE_VERSION=0.2.0 scripts/package-desktop.sh windows <out-dir>  # fate-0.2.0-windows-x86_64.zip
#   RELEASE_VERSION=0.2.0 scripts/package-desktop.sh linux   <out-dir>  # fate-0.2.0-linux-x86_64.AppImage
#
# Both kinds ad-hoc sign Fate.app (codesign -s -, no Apple account; not
# notarised, so Gatekeeper still asks on first open). A release's AppImage
# needs appimagetool on PATH or in APPIMAGETOOL (.github/workflows/release.yml
# downloads a pinned one). The launchers pass extra arguments through to the
# client, so a server address or join flag works without repackaging.
#
# Expects release builds already made (see .github/workflows/playtest.yml):
# macOS both target/{aarch64,x86_64}-apple-darwin/release/fate-client-native,
# the others target/release/fate-client-native[.exe]. Every package starts
# the client with --playtest (scene, play mode and title menu from
# data/playtest.ron; saves in the per-user data folder). The client embeds
# its data; the models and other streamed assets ship beside it in fate.pak
# (FATE-65), in Contents/Resources on macOS. CREDITS.md ships next to README.txt, so the
# CC-BY attribution travels with every download; since FATE-134 it is
# assembled here from assets/CREDITS.base.md and the *.credit.md row files,
# exactly as `fate-tools credits-gen` does.
set -euo pipefail
cd "$(dirname "$0")/.."

os=${1:?usage: package-desktop.sh macos|windows|linux <out-dir>}
out=${2:?usage: package-desktop.sh macos|windows|linux <out-dir>}
version=${RELEASE_VERSION:-}
if [ -n "$version" ]; then
  [[ $version =~ ^[0-9]+\.[0-9]+\.[0-9]+(-[0-9A-Za-z.]+)?$ ]] \
    || { echo "RELEASE_VERSION must look like 1.2.3 or 1.2.3-rc.1, got $version" >&2; exit 2; }
  name=${PACKAGE_NAME:-fate-$version}
else
  name=${PACKAGE_NAME:-fate-playtest}
fi
mkdir -p "$out"
out=$(cd "$out" && pwd)
stage=$(mktemp -d)
work=$(mktemp -d)
trap 'rm -rf "$stage" "$work"' EXIT

# assets/CREDITS.md: the base up to the marker line, the row files in byte
# order, then the rest of the base (fate_core::credits_files::assemble).
marker='credit rows: assembled from'
credits="$work/CREDITS.assembled.md"
{
  sed -n "/$marker/q;p" assets/CREDITS.base.md
  find assets -name '*.credit.md' | LC_ALL=C sort | while read -r f; do
    grep -v '^[[:space:]]*$' "$f"
  done
  sed "1,/$marker/d" assets/CREDITS.base.md
} > "$credits"

sha=$(git rev-parse --short HEAD 2>/dev/null || echo local)
readme() {
  if [ -n "$version" ]; then
    echo "Fate $version ($sha)"
  else
    echo "Fate playtest build ($sha)"
  fi
  cat <<EOF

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
  scripts/build-pak.sh desktop "$app/Contents/Resources"
  display="Fate (playtest)"
  [ -n "$version" ] && display=Fate
  cat > "$app/Contents/Info.plist" <<EOF
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>CFBundleName</key><string>Fate</string>
  <key>CFBundleDisplayName</key><string>$display</string>
  <key>CFBundleIdentifier</key><string>io.github.raybello.fate</string>
  <key>CFBundleExecutable</key><string>Fate</string>
  <key>CFBundlePackageType</key><string>APPL</string>
  <key>CFBundleShortVersionString</key><string>${version:-0.1.0}</string>
  <key>CFBundleVersion</key><string>${version:-$sha}</string>
  <key>LSMinimumSystemVersion</key><string>11.0</string>
  <key>NSHighResolutionCapable</key><true/>
</dict>
</plist>
EOF
  # Ad-hoc signature: free, no Apple account. Notarisation needs the Apple
  # Developer Program (paid; Phase 6), so Gatekeeper still asks once.
  codesign --force --deep --sign - "$app"
  codesign --verify --deep --strict "$app"
  readme > "$stage/README.txt"
  echo "Not notarised yet: the first time, right-click Fate.app and choose Open." >> "$stage/README.txt"
  cp "$credits" "$stage/CREDITS.md"
  if [ -n "$version" ]; then
    # A disk image: the app, a link to /Applications to drag it onto, and
    # the README and credits beside it.
    ln -s /Applications "$stage/Applications"
    hdiutil create -quiet -volname "Fate $version" -fs HFS+ -format UDZO -ov \
      -srcfolder "$stage" "$out/$name-macos.dmg"
    rm "$stage/Applications"
  else
    (cd "$stage" && ditto -c -k --keepParent Fate.app "$out/$name-macos.zip" \
      && zip -q "$out/$name-macos.zip" README.txt CREDITS.md)
  fi
  lipo -info "$app/Contents/MacOS/fate-client-native"
  ;;
windows)
  d="$stage/$name-windows${version:+-x86_64}"
  mkdir -p "$d"
  cp target/release/fate-client-native.exe "$d/"
  scripts/build-pak.sh desktop "$d"
  printf '@echo off\r\nstart "" "%%~dp0fate-client-native.exe" --playtest %%*\r\n' > "$d/Play Fate.bat"
  readme | sed 's/$/\r/' > "$d/README.txt"
  printf 'Double-click "Play Fate.bat". If SmartScreen warns, choose More info, then Run anyway.\r\n' >> "$d/README.txt"
  sed 's/\r*$/\r/' "$credits" > "$d/CREDITS.md"
  # Not Authenticode signed: that needs a code-signing certificate (paid).
  zipname=$(basename "$d")
  (cd "$stage" && 7z a -tzip -bso0 "$out/$zipname.zip" "$zipname" >/dev/null 2>&1 \
    || powershell -NoProfile -Command "Compress-Archive -Path '$zipname' -DestinationPath '$(cygpath -w "$out")\\$zipname.zip' -Force")
  ;;
linux)
  if [ -n "$version" ]; then
    # An AppImage: one file, chmod +x and run. AppRun starts the client the
    # way play.sh does.
    appdir="$stage/Fate.AppDir"
    mkdir -p "$appdir/usr/bin"
    cp target/release/fate-client-native "$appdir/usr/bin/"
    scripts/build-pak.sh desktop "$appdir/usr/bin"
    cat > "$appdir/AppRun" <<'EOF'
#!/bin/sh
here="$(dirname "$(readlink -f "$0")")"
exec "$here/usr/bin/fate-client-native" --playtest "$@"
EOF
    cat > "$appdir/fate.desktop" <<EOF
[Desktop Entry]
Type=Application
Name=Fate
Comment=Fate $version
Exec=fate-client-native
Icon=fate
Categories=Game;
EOF
    # The icon: the logo on a square canvas (ImageMagick, on GitHub's
    # runners), else the logo as it is. A proper app icon is a 2D-art item.
    convert assets/ui/logo_fate.png -background none -gravity center -extent 1024x1024 \
      -resize 256x256 "$appdir/fate.png" 2>/dev/null || cp assets/ui/logo_fate.png "$appdir/fate.png"
    readme > "$appdir/README.txt"
    cp "$credits" "$appdir/CREDITS.md"
    chmod +x "$appdir/AppRun" "$appdir/usr/bin/fate-client-native"
    ARCH=x86_64 "${APPIMAGETOOL:-appimagetool}" --no-appstream "$appdir" "$out/$name-linux-x86_64.AppImage"
    # README and credits beside the AppImage too (they are also inside it).
    readme > "$out/README.txt"
    echo "chmod +x the AppImage and run it. Needs Vulkan drivers and libudev (installed on most desktops)." >> "$out/README.txt"
    cp "$credits" "$out/CREDITS.md"
    ls -la "$out"
    exit 0
  fi
  d="$stage/$name-linux"
  mkdir -p "$d"
  cp target/release/fate-client-native "$d/"
  scripts/build-pak.sh desktop "$d"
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
