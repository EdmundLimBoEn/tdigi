#!/usr/bin/env bash
set -euo pipefail
. /etc/os-release
case "$ID" in
  ubuntu)
    packages=(
      xvfb xauth dbus-daemon dbus-x11 libgl1-mesa-dri libegl1 libgl1 fonts-dejavu-core
      python3 python3-numpy python3-scipy g++ imagemagick bubblewrap xdg-dbus-proxy
    )
    # A mirror in mid-sync can serve a mismatched index or a stale package URL.
    # Refresh once before installation so dpkg and the smoke tests only run once.
    if ! apt-get update -qq --error-on=any ||
       ! apt-get install -y --no-install-recommends --download-only "${packages[@]}"; then
      echo "APT fetch failed. Refreshing the Ubuntu package index once." >&2
      apt-get -o Acquire::http::No-Cache=true update -qq --error-on=any
    fi
    apt-get -o Acquire::http::No-Cache=true install -y --no-install-recommends "${packages[@]}"
    dpkg-query -W > /out/packages.txt
    ;;
  arch)
    pacman -Syu --noconfirm --needed xorg-server-xvfb xorg-xauth dbus mesa libglvnd ttf-dejavu python python-numpy python-scipy gcc imagemagick bubblewrap xdg-dbus-proxy
    pacman -Q > /out/packages.txt
    ;;
  *) exit 2 ;;
esac
if command -v jt9 || command -v ft8sim; then
  echo "Unexpected external WS decoder/simulator" >&2
  exit 1
fi
if { ldconfig -p 2>/dev/null || true; } | grep -E 'lib(webkit2gtk|javascriptcoregtk|gtk-3)'; then
  echo "Test environment has host GUI libraries" >&2
  exit 1
fi
(cd /build/product && sha256sum -c SHA256SUMS)
(cd /build/fixture && sha256sum -c SHA256SUMS)
useradd -m -s /bin/bash tdigi
su -s /bin/bash tdigi -c 'bwrap --ro-bind / / --proc /proc --dev /dev --unshare-all /bin/true'
echo "Nonroot nested bubblewrap user namespace verified" > /out/sandbox.txt
mkdir -p /out/positive /out/extracted /out/mutation /out/fallback /out/restored
chown tdigi:tdigi /out/{positive,extracted,mutation,fallback,restored}
su -s /bin/bash tdigi -c 'env -u TDIGI_JT9 -u TDIGI_FT8SIM -u TDIGI_FIXTURE_DIR -u LD_LIBRARY_PATH -u LD_PRELOAD -u WEBKIT_DISABLE_SANDBOX_THIS_IS_DANGEROUS -u WEBKIT_FORCE_SANDBOX bash /repo/packaging/appimage/smoke-user.sh'
