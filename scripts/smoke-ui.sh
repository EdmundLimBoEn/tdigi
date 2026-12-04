#!/usr/bin/env bash
# Debian 12/13 and Ubuntu 24.04 build/run dependencies:
# sudo apt-get install -y --no-install-recommends build-essential pkg-config ca-certificates curl wget file libgtk-3-dev libwebkit2gtk-4.1-dev libxdo-dev libssl-dev libdbus-1-dev libayatana-appindicator3-dev librsvg2-dev libsoapysdr-dev wsjtx python3 xvfb xauth dbus-daemon imagemagick fonts-dejavu-core libgl1-mesa-dri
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
command -v jt9 ft8sim xvfb-run xauth dbus-run-session python3 cc import identify
tmp="$(mktemp -d)"
trap 'rm -rf "$tmp"' EXIT
out="${out:-$root/target/desktop-smoke}"
mkdir -p "$out" "$tmp/examples" "$tmp/runtime"
chmod 700 "$tmp/runtime"
out="$(realpath "$out")"
cp examples/m1-file.yaml "$tmp/examples/"
TDIGI_FIXTURE_DIR="$tmp/demo-iq" cargo +1.100.1 test --locked -p tdigi-cli --release --test replay replay_expected_messages -- --exact
sed 's/offset_hz: 24000/offset_hz: 60000/' "$tmp/examples/m1-file.yaml" > "$tmp/examples/wrong-offset.yaml"
printf 'swl: false\n' > "$tmp/examples/invalid.yaml"
export GDK_BACKEND=x11 LIBGL_ALWAYS_SOFTWARE=1 WEBKIT_DISABLE_DMABUF_RENDERER=1 XDG_RUNTIME_DIR="$tmp/runtime"
xvfb-run -a -s '-screen 0 1280x800x24' dbus-run-session -- python3 - "$app" "$tmp" "$out" "$root/crates/tdigi-cli/tests/data/expected.tsv" <<'PY'
import json, os, pathlib, shutil, signal, subprocess, sys, time
app, tmp, out, expected_path = sys.argv[1:]
tmp, out = pathlib.Path(tmp), pathlib.Path(out)

def run(config, filename, capture=False):
    report = out / filename
    report.unlink(missing_ok=True)
    args = [app, "--smoke-report", str(report)]
    if config:
        args.extend(["--replay", str(tmp/"examples"/config)])
    if capture:
        ready = tmp / "capture-ready"
        args.extend(["--smoke-capture-ready", str(ready)])
        png = out / "tdigi-replay.png"
        png.unlink(missing_ok=True)
        with subprocess.Popen(args, cwd=tmp) as process:
            try:
                deadline = time.monotonic() + 90
                while not report.is_file() and process.poll() is None and time.monotonic() < deadline:
                    time.sleep(0.05)
                # Capture while the actual observed window is still alive, even for a failed assertion.
                subprocess.run(["import", "-window", "root", str(png)], check=True, timeout=15)
                assert report.is_file() and process.poll() is None, "No live DOM observation"
                dimensions, colors = subprocess.check_output(
                    ["identify", "-format", "%wx%h %k", str(png)], text=True).split()
                assert dimensions == "1280x800" and int(colors) > 10, (dimensions, colors)
                print("Replay screenshot:", png.resolve())
                ready.touch()
                assert process.wait(timeout=10) == 0
            finally:
                if process.poll() is None:
                    process.kill()
                    process.wait()
    else:
        subprocess.run(args, cwd=tmp, check=True, timeout=90)
    data = json.loads(report.read_text())
    assert len(data["heartbeats"]) == 2 and data["heartbeats"][0] < data["heartbeats"][1], data
    assert data["banner"] == "SWL MODE — RX ONLY, TX DISABLED", data
    print("Webview observation:", report)
    return data

idle = run(None, "idle.json")
assert idle["phase"] == "idle" and not idle["rows"], idle
data = run("m1-file.yaml", "replay.json", capture=True)
assert data["phase"] == "finished" and data["error"] is None, data
assert data["state"]["decodedRecords"] == len(data["rows"]), data
assert data["state"]["counters"]["slotsDecoded"] == 1, data
expected = [line.split("\t")[-1] for line in pathlib.Path(expected_path).read_text().splitlines()
            if line.startswith("usb\t")]
assert sorted(row["cells"][-1] for row in data["rows"]) == sorted(expected), data
for line in pathlib.Path(expected_path).read_text().splitlines():
    if line.startswith("usb\t"):
        _, utc, mode, df, message = line.split("\t")
        row, = [r for r in data["rows"] if r["cells"][-1] == message]
        cells = row["cells"]
        assert row["sessionId"] == data["state"]["sessionId"], row
        assert "04/12/2026" in cells[0] and "12:00:00" in cells[0], row
        assert "04/12/2026" in cells[1] and "20:00:00" in cells[1], row
        assert cells[2] == mode and abs(int(cells[4]) - int(df)) <= 4, row
        assert abs(float(cells[3]) * 1e6 - (14074000 + int(cells[4]))) < 0.01, row
spectrum = data["spectrum"]
assert spectrum["rows"] > 0 and spectrum["nonempty"] and spectrum["sequence"] > 0, spectrum
assert spectrum["width"] > 100 and spectrum["height"] > 40, spectrum
assert spectrum["sequence"] == data["state"]["spectrum"]["sequence"] and len(data["state"]["spectrum"]["bins"]) == 2048, spectrum
assert "14.074000 MHz" == spectrum["dial"] and "13.930" in spectrum["axis"] and "14.170" in spectrum["axis"], spectrum
negative = run("wrong-offset.yaml", "wrong-offset.json")
assert negative["phase"] == "finished" and negative["error"] is None, negative
assert not set(expected).intersection(row["cells"][-1] for row in negative["rows"]), negative
failed = run("invalid.yaml", "invalid.json")
assert failed["phase"] == "failed" and "SWL must be true" in failed["error"], failed
# Keep the actual jt9 executable alive with a test-only preload constructor.
# Normal golden replay above uses unmodified jt9; this removes the race between
# a fast decoder completing and a real window-close request reaching the worker.
close_tmp = tmp / "close-active"
close_tmp.mkdir()
bin_dir = close_tmp / "bin"
bin_dir.mkdir()
pidfile = close_tmp / "pid"
ready = close_tmp / "ready"
report = out / "close-active.json"
report.unlink(missing_ok=True)
real_jt9 = pathlib.Path(shutil.which("jt9")).resolve()
preload = close_tmp / "hold-jt9.so"
subprocess.run(["cc", "-shared", "-fPIC", "-x", "c", "-o", str(preload), "-"],
               input=r"""
#include <stdio.h>
#include <stdlib.h>
#include <unistd.h>
__attribute__((constructor)) static void hold_jt9(void) {
    FILE *f = fopen(getenv("TDIGI_CLOSE_PID"), "w");
    if (!f) _exit(1);
    fprintf(f, "%ld\n", (long)getpid());
    fclose(f);
    for (;;) pause();
}
""", text=True, check=True)
wrapper = bin_dir / "jt9"
wrapper.write_text('#!/bin/sh\n' 'export LD_PRELOAD="$TDIGI_CLOSE_PRELOAD"\n' 'exec "$TDIGI_REAL_JT9" "$@"\n')
wrapper.chmod(0o755)
env = dict(os.environ, PATH=f"{bin_dir}:{os.environ['PATH']}", TMPDIR=str(close_tmp),
           TDIGI_CLOSE_PID=str(pidfile), TDIGI_REAL_JT9=str(real_jt9), TDIGI_CLOSE_PRELOAD=str(preload))
args = [app, "--replay", str(tmp/"examples/m1-file.yaml"), "--smoke-report", str(report),
        "--smoke-close-ready", str(ready)]
with subprocess.Popen(args, cwd=tmp, env=env) as process:
    decoder_pid = None
    try:
        deadline = time.monotonic() + 60
        while time.monotonic() < deadline and process.poll() is None:
            if pidfile.exists():
                try:
                    decoder_pid = int(pidfile.read_text())
                    cmdline = pathlib.Path(f"/proc/{decoder_pid}/cmdline").read_bytes().split(b"\0")
                    decoder_env = pathlib.Path(f"/proc/{decoder_pid}/environ").read_bytes().split(b"\0")
                    if os.fsencode(real_jt9) in cmdline and os.fsencode(f"TDIGI_CLOSE_PRELOAD={preload}") in decoder_env:
                        workdirs = list(close_tmp.glob("tdigi-jt9-*"))
                        assert len(workdirs) == 1 and list(workdirs[0].glob("*.wav")), workdirs
                        break
                except (FileNotFoundError, ProcessLookupError, ValueError):
                    pass
            time.sleep(0.005)
        else:
            raise AssertionError("Did not observe a running real jt9 child")
        ready.touch()
        assert process.wait(timeout=10) == 0, "Window close failed"
        observed = json.loads(report.read_text())
        assert observed["phase"] == "running" and observed["state"]["phase"] == "running", observed
        assert observed["state"]["counters"]["capturedSamples"] > 0, observed
        assert observed["state"]["counters"]["slotsDecoded"] == 0, observed
        assert not pathlib.Path(f"/proc/{decoder_pid}").exists(), "jt9 leaked after close"
        assert not list(close_tmp.glob("tdigi-jt9-*")), "decoder temp directory leaked"
        print("Active close observation:", report)
    finally:
        if process.poll() is None:
            process.kill()
            process.wait()
        if decoder_pid is not None:
            # Only clean up our exact scratch decoder, never a system receiver.
            try:
                decoder_env = pathlib.Path(f"/proc/{decoder_pid}/environ").read_bytes().split(b"\0")
                if os.fsencode(f"TDIGI_CLOSE_PRELOAD={preload}") in decoder_env:
                    os.kill(decoder_pid, signal.SIGKILL)
            except (FileNotFoundError, ProcessLookupError):
                pass
PY
