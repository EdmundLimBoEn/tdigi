#!/usr/bin/env bash
set -euo pipefail
appdir="${1:?AppDir required}"
root="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
install -m 0755 "$root/apprun-gst.sh" "$appdir/usr/bin/tdigi-gst-env"
patched=0
while IFS= read -r -d '' file; do
  if grep -q '^Exec=tdigi-desktop\([[:space:]]\|$\)' "$file"; then
    sed -i 's/^Exec=tdigi-desktop/Exec=tdigi-gst-env/' "$file"
    patched=1
  fi
done < <(find "$appdir" -name '*.desktop' -print0)
[[ "$patched" == 1 ]]
grep -R -q '^Exec=tdigi-gst-env' --include='*.desktop' "$appdir"
