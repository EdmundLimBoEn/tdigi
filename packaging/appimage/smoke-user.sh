#!/usr/bin/env bash
set -euo pipefail
source /repo/scripts/smoke-cleanup.sh
tmp="$(mktemp -d)"
trap 'cleanup_desktop_smoke "$tmp" "$tmp/fallback-runtime"' EXIT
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
PYTHON
python3 /repo/packaging/appimage/check-decoder-libraries.py "$jt9" /out/extracted/decoder-libraries.txt

smoke() {
  bash /repo/scripts/smoke-ui.sh --fixture-dir /build/fixture "$@"
}
smoke --app "$tmp/TDIGI.AppImage" --extract-and-run --bundled-replay "$jt9" --out /out/positive
mkdir "$tmp/loader-traces"
LD_DEBUG=libs LD_DEBUG_OUTPUT="$tmp/loader-traces/loader" smoke --app "$appdir/AppRun" --bundled-replay "$jt9" --out /out/extracted
python3 /repo/packaging/appimage/check-decoder-libraries.py "$jt9" "$tmp/loader-traces" /out/extracted/app-child-libraries.txt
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
# Discover a host Python wrapper on PATH through the shipped AppRun. The
# wrapped launcher injects Python/Perl/GStreamer paths before TDIGI starts.
# Keep the real decoder and its libraries outside AppDir for the fallback.
mkdir -p "$tmp/host/modules" "$tmp/fallback-runtime"
chmod 700 "$tmp/fallback-runtime"
cp "$tmp/held-jt9" "$tmp/host/jt9-real"
cp -a "$(dirname "$jt9")/lib" "$tmp/host/lib"
cat > "$tmp/host/jt9" <<'PYTHON'
#!/usr/bin/python3
import json
import os
from pathlib import Path
import sys
import tdigi_host_probe

host = Path(__file__).resolve().parent
root = Path(os.environ["APPDIR"]).resolve()
assert tdigi_host_probe.HOST == host / "modules"
assert "PYTHONHOME" not in os.environ, os.environ.get("PYTHONHOME")
keys = ("PYTHONPATH", "PERLLIB", "PERL5LIB", "GST_PLUGIN_PATH", "GST_PLUGIN_PATH_1_0")
for key in keys:
    assert os.environ.get(key) == str(host / "modules"), (key, os.environ.get(key))
# AppRun.wrapped replaces these system paths; unlike the lists above, they
# contain no host entries by the time TDIGI starts.
system_keys = ("GST_PLUGIN_SYSTEM_PATH", "GST_PLUGIN_SYSTEM_PATH_1_0")
for key in system_keys:
    assert key not in os.environ, (key, os.environ.get(key))
for key in ("PATH", "LD_LIBRARY_PATH", "QT_PLUGIN_PATH", "GI_TYPELIB_PATH",
            "GTK_PATH", "XDG_DATA_DIRS", *keys):
    assert all(not Path(entry).resolve().is_relative_to(root)
               for entry in os.environ.get(key, "").split(":") if entry), key
Path("/out/fallback/decoder-env.json").write_text(json.dumps(
    {key: os.environ.get(key) for key in ("PYTHONHOME", *keys, *system_keys)}, indent=2) + "\n")
real = host / "jt9-real"
os.execv(real, [str(real), *sys.argv[1:]])
PYTHON
chmod +x "$tmp/host/jt9"
printf 'from pathlib import Path\nHOST = Path(__file__).resolve().parent\n' > "$tmp/host/modules/tdigi_host_probe.py"
mixed="$appdir/usr/lib:$tmp/host/modules"
(
  export PATH="$tmp/host:$PATH"
  export PYTHONPATH="$mixed" PERLLIB="$mixed" PERL5LIB="$mixed"
  export GST_PLUGIN_PATH="$mixed" GST_PLUGIN_PATH_1_0="$mixed"
  export GDK_BACKEND=x11 LIBGL_ALWAYS_SOFTWARE=1 WEBKIT_DISABLE_DMABUF_RENDERER=1 XDG_RUNTIME_DIR="$tmp/fallback-runtime"
  timeout 90s xvfb-run -a -s '-screen 0 1280x800x24' dbus-run-session -- \
    "$appdir/AppRun" --replay /build/fixture/examples/m1-file.yaml --smoke-report /out/fallback/replay.json
)
python3 - "$tmp/host/jt9" <<'PYTHON'
import json
from pathlib import Path
import sys
data = json.loads(Path("/out/fallback/replay.json").read_text())
assert data["phase"] == "finished" and data["error"] is None, data
assert data["banner"] == "SWL MODE — RX ONLY, TX DISABLED", data
assert Path(data["state"]["effective"]["decoderPath"]).samefile(sys.argv[1]), data
assert data["state"]["counters"]["slotsDecoded"] == 1, data
expected = [line.split("\t") for line in Path("/build/fixture/expected.tsv").read_text().splitlines()
            if line.startswith("usb\t")]
assert sorted(row["cells"][-1] for row in data["rows"]) == sorted(line[-1] for line in expected), data
for _, _, mode, frequency, message in expected:
    row, = [row["cells"] for row in data["rows"] if row["cells"][-1] == message]
    assert row[2] == mode and abs(int(row[4]) - int(frequency)) <= 4, row
assert Path("/out/fallback/decoder-env.json").is_file()
PYTHON
mv "$tmp/held-jt9" "$jt9"
smoke --app "$appdir/AppRun" --bundled-replay "$jt9" --out /out/restored
