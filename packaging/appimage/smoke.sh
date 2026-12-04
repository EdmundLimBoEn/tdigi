#!/usr/bin/env bash
set -euo pipefail
root="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
cd "$root"
image="${1:?Container image required}"
case "$image" in ubuntu:24.04|archlinux:latest) ;; *) exit 2;; esac
build="$(realpath "${2:?Build directory required}")"
out="$(realpath -m "${3:?Evidence directory required}")"
mkdir -p "$out"
docker pull "$image"
docker image inspect "$image" --format '{{json .RepoDigests}}' > "$out/container-image.txt"
# WebKit's sandbox stays enabled, including in the nested Docker user namespace.
docker run --rm --security-opt seccomp=unconfined --security-opt apparmor=unconfined --cap-add SYS_ADMIN \
  --mount "type=bind,src=$root,dst=/repo,readonly" \
  --mount "type=bind,src=$build,dst=/build,readonly" \
  --mount "type=bind,src=$out,dst=/out" \
  "$image" bash /repo/packaging/appimage/smoke-container.sh
