#!/usr/bin/env bash
set -euo pipefail
workflow="${1:-.github/workflows/tester-draft.yml}"
test -f "$workflow"
if grep -Ein '(uses:[[:space:]]*[^[:space:]]*(release|upload-artifact)|gh[[:space:]]+release|/releases(["?[:space:]]|$|/tags/)|createRelease|git[[:space:]]+tag|git[[:space:]]+push.*--tags)' "$workflow"; then
  printf '%s\n' 'Tester workflow contains a release, upload or tag operation.' >&2
  exit 1
fi
