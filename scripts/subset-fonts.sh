#!/usr/bin/env bash
# Subsets the UI fonts in assets/fonts (FATE-159, wasm size headroom): the
# web client embeds them, and Inter's Cyrillic, Vietnamese and extended Latin
# glyphs, and its optional OpenType features (stylistic sets, character
# variants), were about 230 KB of the gzip wasm that nothing used.
#
# Kept: Basic Latin, Latin-1, Latin Extended-A, Greek, combining marks,
# modifier letters, punctuation, super- and subscripts, currency, letterlike
# symbols, number forms, arrows, maths, technical symbols, enclosed
# alphanumerics (the gamepad glyphs), box drawing, blocks, shapes, symbols
# and dingbats, which covers every character in data/ and crates/. The
# outlines, the hinting, and the features a shaper applies by default (kern,
# liga, calt, ccmp, mark, ...; egui's harfrust requests no others) are
# unchanged, so text renders exactly as before.
#
# Needs fonttools (`pipx run --spec fonttools==4.60.1 pyftsubset`, the
# default). Run it on the unmodified Inter 4.1 static fonts:
#
#   scripts/subset-fonts.sh <Inter-Regular.ttf> <Inter-SemiBold.ttf>
set -euo pipefail
pyftsubset=${PYFTSUBSET:-pipx run --spec fonttools==4.60.1 pyftsubset}
ranges="U+0000-017F,U+02B0-03FF,U+1D00-1DBF,U+2000-20CF,U+2100-23FF,U+2460-24FF,U+2500-27BF,U+FFFD"
for f in "$@"; do
  $pyftsubset "$f" --unicodes="$ranges" --output-file="assets/fonts/$(basename "$f")"
done
