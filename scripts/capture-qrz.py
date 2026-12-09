#!/usr/bin/env python3
"""Capture the real QRZ settings drawer under an isolated Xvfb session."""
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import time

app, destination = sys.argv[1:]
with tempfile.TemporaryDirectory(prefix="tdigi-qrz-") as tmp:
    env = dict(os.environ, XDG_CONFIG_HOME=tmp, XDG_DATA_HOME=tmp,
               GDK_BACKEND="x11", LIBGL_ALWAYS_SOFTWARE="1", WEBKIT_DISABLE_DMABUF_RENDERER="1")
    with subprocess.Popen([app], cwd=tmp, env=env) as process:
        try:
            deadline = time.monotonic() + 30
            window = None
            while time.monotonic() < deadline and process.poll() is None:
                result = subprocess.run(["xdotool", "search", "--onlyvisible", "--name", "TDIGI"], capture_output=True, text=True)
                if result.returncode == 0 and result.stdout.strip():
                    window = result.stdout.splitlines()[0]
                    break
                time.sleep(.1)
            if not window:
                raise RuntimeError("TDIGI window did not appear")
            time.sleep(6)
            def click(x, y):
                subprocess.run(["xdotool", "mousemove", "--window", window, str(x), str(y), "click", "1"], check=True)
            click(1370, 20)
            time.sleep(2)
            click(990, 163)
            time.sleep(1)
            subprocess.run(["xdotool", "mousemove", "--window", window, "1200", "750", "click", "5", "click", "5", "click", "5"], check=True)
            time.sleep(1)
            subprocess.run(["import", "-window", "root", str(Path(destination))], check=True)
        finally:
            process.terminate()
            try:
                process.wait(timeout=10)
            except subprocess.TimeoutExpired:
                process.kill()
                process.wait()
