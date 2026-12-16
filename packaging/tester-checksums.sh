#!/usr/bin/env bash
set -euo pipefail
cd "${1:?package directory required}"
find . -type f ! -path './SHA256SUMS' -print0 | sort -z | xargs -0 -r sha256sum > SHA256SUMS
test -s SHA256SUMS
sha256sum -c SHA256SUMS
