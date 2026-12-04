#!/usr/bin/env bash
set -euo pipefail
root="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$root"
app=""
out=""
while (( $# )); do
  case "$1" in
    --app) app="$(realpath "$2")"; shift 2;;
    --out) out="$2"; shift 2;;
    *) echo "Unknown argument: $1" >&2; exit 2;;
  esac
done
if [[ -z "$app" ]]; then
  cargo +1.100.1 build --locked --release -p tdigi-app --features custom-protocol
  app="$root/target/release/tdigi-desktop"
fi
[[ -x "$app" ]]
command -v jt9 ft8sim xvfb-run xauth dbus-run-session python3
tmp="$(mktemp -d)"
trap 'rm -rf "$tmp"' EXIT
out="${out:-$root/target/desktop-smoke}"
mkdir -p "$out" "$tmp/examples" "$tmp/runtime"
chmod 700 "$tmp/runtime"
out="$(realpath "$out")"
cp examples/m1-file.yaml "$tmp/examples/"
TDIGI_FIXTURE_DIR="$tmp/demo-iq" cargo +1.100.1 test --locked -p tdigi-cli --release --test replay replay_expected_messages -- --exact
printf 'swl: false\n' > "$tmp/examples/invalid.yaml"
export GDK_BACKEND=x11 LIBGL_ALWAYS_SOFTWARE=1 WEBKIT_DISABLE_DMABUF_RENDERER=1 XDG_RUNTIME_DIR="$tmp/runtime"
xvfb-run -a -s '-screen 0 1280x800x24' dbus-run-session -- python3 - "$app" "$tmp" "$out" "$root/crates/tdigi-cli/tests/data/expected.tsv" <<'PY'
import json, pathlib, subprocess, sys
app, tmp, out, expected_path = sys.argv[1:]
tmp, out = pathlib.Path(tmp), pathlib.Path(out)

def run(config, filename):
    report = out / filename
    report.unlink(missing_ok=True)
    args = [app, "--smoke-report", str(report)]
    if config:
        args.extend(["--replay", str(tmp/"examples"/config)])
    subprocess.run(args, cwd=tmp, check=True, timeout=90)
    data = json.loads(report.read_text())
    assert len(data["heartbeats"]) == 2 and data["heartbeats"][0] < data["heartbeats"][1], data
    assert data["banner"] == "SWL MODE — RX ONLY, TX DISABLED", data
    print("Webview observation:", report)
    return data

idle = run(None, "idle.json")
assert idle["phase"] == "idle" and not idle["records"], idle
data = run("m1-file.yaml", "replay.json")
assert data["phase"] == "finished", data
expected = [line.split("\t")[-1] for line in pathlib.Path(expected_path).read_text().splitlines()
            if line.startswith("usb\t")]
assert sorted(record["message"] for record in data["records"]) == sorted(expected), data
for row in pathlib.Path(expected_path).read_text().splitlines():
    if row.startswith("usb\t"):
        _, utc, mode, df, message = row.split("\t")
        record, = [r for r in data["records"] if r["message"] == message]
        assert record["slotUtc"] == utc and record["mode"] == mode and abs(record["dfHz"] - int(df)) <= 4, record
failed = run("invalid.yaml", "invalid.json")
assert failed["phase"] == "failed" and "SWL must be true" in failed["error"], failed
PY
