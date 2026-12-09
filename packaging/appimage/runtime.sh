#!/usr/bin/env bash
set -euo pipefail
root="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
out="$(realpath "${1:?Output directory required}")"
export SOURCE_DATE_EPOCH="${SOURCE_DATE_EPOCH:-$(git -C "$root" log -1 --format=%ct)}"
image=alpine:3.21@sha256:bc21487101ae47172509130ee1092cc273a831968d64b617776d1f69c81e42ab
docker run --rm \
  -e SOURCE_DATE_EPOCH -e GITHUB_TOKEN -e TDIGI_UID="$(id -u)" -e TDIGI_GID="$(id -g)" \
  --mount "type=bind,src=$root,dst=/repo,readonly" \
  --mount "type=bind,src=$out,dst=/out" \
  "$image" sh -ec 'apk add --no-cache $(cat /repo/packaging/appimage/runtime-packages.lock); bash /repo/packaging/appimage/runtime-build.sh'
