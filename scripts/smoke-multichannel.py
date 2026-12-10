#!/usr/bin/env python3
"""Capture a real desktop window after concurrent replay sessions finish."""

import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import time


app = Path(sys.argv[1]).resolve()
output = Path(sys.argv[2]).resolve()
root = Path(__file__).resolve().parent.parent

with tempfile.TemporaryDirectory(prefix="tdigi-multichannel-") as scratch:
    scratch = Path(scratch)
    (scratch / "examples").mkdir()
    (scratch / "runtime").mkdir(mode=0o700)
    subprocess.run([sys.executable, str(root / "scripts/cw-smoke-fixture.py"), str(scratch)], check=True)
    original = (scratch / "examples/cw.yaml").read_text()
    (scratch / "examples/cw-20.yaml").write_text(original)
    (scratch / "examples/cw-40.yaml").write_text(original.replace("freq_hz: 14052300", "freq_hz: 7052300"))
    (scratch / "examples/cw-30.yaml").write_text(original.replace("freq_hz: 14052300", "freq_hz: 10093000"))
    report = scratch / "report.json"
    ready = scratch / "capture-ready"
    env = dict(os.environ, GDK_BACKEND="x11", LIBGL_ALWAYS_SOFTWARE="1",
               WEBKIT_DISABLE_DMABUF_RENDERER="1", XDG_RUNTIME_DIR=str(scratch / "runtime"),
               XDG_CONFIG_HOME=str(scratch / "config"), XDG_DATA_HOME=str(scratch / "data"))
    args = [str(app), "--replay", str(scratch / "examples/cw-30.yaml"),
            "--smoke-report", str(report), "--smoke-capture-ready", str(ready),
            "--smoke-channels-dir", str(scratch)]
    with subprocess.Popen(args, cwd=scratch, env=env) as process:
        try:
            deadline = time.monotonic() + 120
            while not report.exists() and process.poll() is None and time.monotonic() < deadline:
                time.sleep(.1)
            assert report.is_file() and process.poll() is None, "desktop observation missing"
            data = json.loads(report.read_text())
            channels = data["channels"]
            assert {item["id"]: item["phase"] for item in channels["channels"]} == {"20m": "finished", "40m": "finished"}
            for channel, dial in [("20m", 14_059_300), ("40m", 7_059_300), ("primary", 10_100_000)]:
                records = [record for record in channels["records"] if record["channelId"] == channel]
                assert "".join(record["message"] for record in records) == "CQ TEST", records
                assert all(record["dialHz"] == dial for record in records), records
            assert all(a["sequence"] < b["sequence"] for a, b in zip(channels["records"], channels["records"][1:]))
            layout = data["layout"]["channelLayout"]
            assert len(layout["all"]) == 3 and all(row[-1] == "CQ TEST" for row in layout["all"]), layout
            assert len(layout["filtered"]) == 1 and layout["filtered"][0][1] == "40m · 40 m", layout
            subprocess.run(["import", "-window", "root", str(output)], check=True, timeout=15)
            dimensions, colors = subprocess.check_output(["identify", "-format", "%wx%h %k", str(output)], text=True).split()
            assert dimensions == "1440x900" and int(colors) > 10, (dimensions, colors)
            x, y = layout["filterCenter"]
            subprocess.run(["xdotool", "mousemove", str(x), str(y), "click", "1", "key", "Home", "Down", "Down", "Return"], check=True)
            time.sleep(.4)
            filtered = output.with_name("filtered-40m.png")
            subprocess.run(["import", "-window", "root", str(filtered)], check=True, timeout=15)
            ready.touch()
            assert process.wait(timeout=20) == 0
        finally:
            if process.poll() is None:
                process.kill()
                process.wait()

print("Multi-channel desktop screenshot:", output)
