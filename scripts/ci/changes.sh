#!/usr/bin/env bash
# FATE-144: reads a pull request's changed paths, one a line, on stdin, and
# prints "true" when CI must run everything, "false" when the PR changed only
# documentation:
#
#   - docs/**, mkdocs.yml, and Markdown files outside assets/ and data/ are
#     documentation;
#   - anything else (code, data, assets including their .md credit and prompt
#     files, Cargo files, scripts, .github) is code.
#
# An empty list counts as code, so a failed lookup never skips anything.
#
#   printf 'docs/index.md\nREADME.md\n' | scripts/ci/changes.sh   # false
#   printf 'docs/index.md\ncrates/world/src/lib.rs\n' | scripts/ci/changes.sh   # true
set -euo pipefail

seen=0
code=false
while IFS= read -r f || [ -n "$f" ]; do
  [ -z "$f" ] && continue
  seen=1
  case "$f" in
    assets/* | data/*) code=true ;;
    docs/* | mkdocs.yml | *.md) ;;
    *) code=true ;;
  esac
done
[ "$seen" = 1 ] || code=true
echo "$code"
