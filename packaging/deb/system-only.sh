#!/usr/bin/env bash
set -euo pipefail
input="${1:?Tauri-produced .deb}"
output="${2:?output .deb}"
temp="$(mktemp -d)"
trap 'rm -rf "$temp"' EXIT
dpkg-deb -R "$input" "$temp"

# Tauri 2.13's bundler unconditionally downloads this asset:// media plugin,
# even when the app has no asset protocol or media playback. Do not distribute it.
plugin="$temp/usr/lib/TDIGI/gstreamer-1.0/libgsttauriasset.so"
if [[ -f "$plugin" ]]; then
  rm "$plugin"
  rmdir "$(dirname "$plugin")"
fi

# Fail closed if the bundler adds any other executable/shared object.
while IFS= read -r -d '' path; do
  [[ "$path" == "$temp/usr/bin/tdigi-desktop" ]] && continue
  if [[ "$(head -c 4 "$path" | od -An -tx1 | tr -d ' \n')" == 7f454c46 ]]; then
    echo "Unexpected bundled ELF: ${path#"$temp"/}" >&2
    exit 1
  fi
done < <(find "$temp/usr" -type f -print0)

(
  cd "$temp"
  find usr -type f -print0 | sort -z | xargs -0 md5sum > DEBIAN/md5sums
  size=$(du -sk --exclude=DEBIAN . | cut -f1)
  sed -i "s/^Installed-Size:.*/Installed-Size: $size/" DEBIAN/control
)
dpkg-deb --root-owner-group --build "$temp" "$output"
