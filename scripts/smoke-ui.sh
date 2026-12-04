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
command -v jt9 ft8sim xvfb-run xauth dbus-run-session python3 cc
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
import json, os, pathlib, shutil, signal, subprocess, sys, time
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
assert data["state"]["decodedRecords"] == len(data["records"]), data
assert data["state"]["counters"]["slotsDecoded"] == 1, data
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
