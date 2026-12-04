#!/usr/bin/env bash
set -euo pipefail
tmp="$(mktemp -d)"
trap 'rm -rf "$tmp"' EXIT
cd "$tmp"
cp /build/product/TDIGI-x86_64.AppImage "$tmp/TDIGI.AppImage"
chmod +x "$tmp/TDIGI.AppImage"
"$tmp/TDIGI.AppImage" --appimage-extract >/dev/null
appdir="$tmp/squashfs-root"
jt9="$appdir/usr/lib/TDIGI/decoders/ws/jt9"
test -x "$jt9"
smoke() {
  bash /repo/scripts/smoke-ui.sh --fixture-dir /build/fixture "$@"
}
smoke --app "$tmp/TDIGI.AppImage" --extract-and-run --bundled-replay "$jt9" --out /out/positive
smoke --app "$appdir/AppRun" --bundled-replay "$jt9" --out /out/extracted
# Missing-decoder mutation: the same live UI must report discovery failure, and
# the golden test MUST reject that mutation rather than a mere launch failure.
mv "$jt9" "$tmp/held-jt9"
smoke --app "$appdir/AppRun" --missing-decoder --out /out/mutation
if smoke --app "$appdir/AppRun" --out "$tmp/positive-mutation" > /out/mutation/positive-assertion.txt 2>&1; then
  echo "Positive replay accepted a missing bundled decoder" >&2
  exit 1
fi
test -s "$tmp/positive-mutation/replay.json"
python3 - "$tmp/positive-mutation/replay.json" <<'PY'
import json, sys
data = json.load(open(sys.argv[1]))
assert data["phase"] == "failed" and not data["rows"], data
PY
mv "$tmp/held-jt9" "$jt9"
smoke --app "$appdir/AppRun" --bundled-replay "$jt9" --out /out/restored
