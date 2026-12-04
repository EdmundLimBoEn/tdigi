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
mkdir "$tmp/wav"
(
  cd "$tmp/wav"
  cp /build/fixture/261204_120000.wav .
  LD_LIBRARY_PATH="$(dirname "$jt9")/lib" LD_DEBUG=libs "$jt9" -8 -p 15 -m 1 -d 2 -w 0 -a . -t . 261204_120000.wav > /out/extracted/decoder.txt 2> /out/extracted/decoder-libraries.txt
)
python3 - "$jt9" /out/extracted/decoder.txt /out/extracted/decoder-libraries.txt <<'PYTHON'
import pathlib, re, sys
jt9 = pathlib.Path(sys.argv[1]).resolve()
rows = pathlib.Path(sys.argv[2]).read_text()
for message, frequency in [("CQ K1ABC FN42", 1200), ("K1ABC W9XYZ -12", 2200)]:
    match = re.search(r"\s(\d+)\s+~\s+" + re.escape(message), rows)
    assert match and abs(int(match.group(1)) - frequency) <= 4, rows
paths = [pathlib.Path(path) for path in re.findall(r"calling init: (/.+)", pathlib.Path(sys.argv[3]).read_text())]
host = {"libc.so.6", "libm.so.6", "libmvec.so.1", "libpthread.so.0", "libdl.so.2", "librt.so.1", "ld-linux-x86-64.so.2"}
private = [path for path in paths if path.name not in host]
assert private and all(path.is_relative_to(jt9.parent / "lib") for path in private), private
assert any("fftw" in path.name for path in private), private
assert not any(re.search(r"webkit|gtk|Qt", path.name) for path in paths), paths
PYTHON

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
