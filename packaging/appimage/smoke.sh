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
# Ubuntu hosts with AppArmor's unprivileged-userns restrictions need a profile
# for this disposable container; don't change the host's global security sysctl.
profile=unconfined
if [[ -r /proc/sys/kernel/apparmor_restrict_unprivileged_userns ]] &&
   [[ "$(cat /proc/sys/kernel/apparmor_restrict_unprivileged_userns)" == 1 ]]; then
  profile="tdigi-appimage-smoke-$$"
  policy="$(mktemp)"
  printf 'profile %s flags=(unconfined) {\n  userns,\n}\n' "$profile" > "$policy"
  sudo -n apparmor_parser -r "$policy"
  trap 'sudo -n apparmor_parser -R "$policy"; rm -f "$policy"' EXIT
fi
# A nested sandbox cannot mount its own proc filesystem when Docker's outer
# container has masked proc paths. Allow those only in this test container.
docker run --rm --security-opt seccomp=unconfined --security-opt apparmor="$profile" \
  --security-opt systempaths=unconfined --cap-add SYS_ADMIN \
  --mount "type=bind,src=$root,dst=/repo,readonly" \
  --mount "type=bind,src=$build,dst=/build,readonly" \
  --mount "type=bind,src=$out,dst=/out" \
  "$image" bash /repo/packaging/appimage/smoke-container.sh
