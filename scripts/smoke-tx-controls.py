#!/usr/bin/env python3
"""Capture the real desktop's transmit stop controls inside an X11 session."""
import os
import ctypes
import json
from pathlib import Path
import subprocess
import sys
import tempfile
import time


def main():
    app, output = Path(sys.argv[1]).resolve(), Path(sys.argv[2]).resolve()
    output.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory(prefix="tdigi-tx-controls-") as tmp:
        root = Path(tmp)
        runtime = root / "runtime"
        runtime.mkdir(mode=0o700)
        env = os.environ | {
            "XDG_CONFIG_HOME": str(root / "config"),
            "XDG_DATA_HOME": str(root / "data"),
            "XDG_RUNTIME_DIR": str(runtime),
            "GDK_BACKEND": "x11",
            "LIBGL_ALWAYS_SOFTWARE": "1",
            "WEBKIT_DISABLE_DMABUF_RENDERER": "1",
        }
        env.pop("WAYLAND_DISPLAY", None)
        env["XDG_SESSION_TYPE"] = "x11"
        with subprocess.Popen([str(app)], cwd=root, env=env) as process:
            try:
                deadline = time.monotonic() + 30
                window = None
                while time.monotonic() < deadline and process.poll() is None:
                    result = subprocess.run(["xdotool", "search", "--onlyvisible", "--name", "^TDIGI$"], capture_output=True, text=True)
                    if result.returncode == 0 and result.stdout.strip():
                        window = result.stdout.splitlines()[-1]
                        break
                    time.sleep(0.1)
                assert window, "TDIGI window did not appear"
                idle = output / "stop-idle.png"
                deadline = time.monotonic() + 60
                while time.monotonic() < deadline:
                    subprocess.run(["import", "-window", "root", str(idle)], check=True, timeout=15)
                    colors = int(subprocess.check_output(["identify", "-format", "%k", str(idle)], text=True))
                    if colors > 100:
                        break
                    time.sleep(0.5)
                else:
                    raise AssertionError("TDIGI webview did not render")
                time.sleep(3)
                subprocess.run(["import", "-window", "root", str(idle)], check=True, timeout=15)
                geometry = subprocess.check_output(["xdotool", "getwindowgeometry", "--shell", window], text=True)
                values = dict(line.split("=", 1) for line in geometry.splitlines() if "=" in line)
                subprocess.run(["xdotool", "mousemove", "--window", window, str(int(values["WIDTH"]) - 40), "18", "click", "1"], check=True)
                time.sleep(3)
                subprocess.run(["import", "-window", "root", str(output / "stop-settings.png")], check=True, timeout=15)
                subprocess.run(["xdotool", "windowsize", "--sync", window, "1024", "680"], check=True, timeout=5)
                time.sleep(0.5)
                subprocess.run(["xdotool", "mousemove", "--window", window, "824", "500",
                                "click", "--repeat", "8", "--delay", "50", "5"], check=True)
                time.sleep(0.5)
                subprocess.run(["import", "-window", window, str(output / "stop-settings-scroll.png")], check=True, timeout=15)
            finally:
                process.terminate()
                try:
                    process.wait(timeout=10)
                except subprocess.TimeoutExpired:
                    process.kill()
                    process.wait()

        report = root / "hotkey-report.json"
        with subprocess.Popen([str(app), "--smoke-report", str(report)], cwd=root, env=env) as process:
            display = None
            try:
                deadline = time.monotonic() + 30
                while time.monotonic() < deadline and process.poll() is None:
                    result = subprocess.run(["xdotool", "search", "--onlyvisible", "--name", "^TDIGI$"], capture_output=True, text=True)
                    if result.returncode == 0 and result.stdout.strip():
                        break
                    time.sleep(0.1)
                else:
                    raise AssertionError("TDIGI smoke window did not appear")
                x11 = ctypes.CDLL("libX11.so.6")
                x11.XOpenDisplay.argtypes = [ctypes.c_char_p]
                x11.XOpenDisplay.restype = ctypes.c_void_p
                x11.XDefaultRootWindow.argtypes = [ctypes.c_void_p]
                x11.XDefaultRootWindow.restype = ctypes.c_ulong
                x11.XCreateSimpleWindow.argtypes = [ctypes.c_void_p, ctypes.c_ulong, ctypes.c_int, ctypes.c_int,
                    ctypes.c_uint, ctypes.c_uint, ctypes.c_uint, ctypes.c_ulong, ctypes.c_ulong]
                x11.XCreateSimpleWindow.restype = ctypes.c_ulong
                for name in ("XMapWindow", "XDestroyWindow"):
                    getattr(x11, name).argtypes = [ctypes.c_void_p, ctypes.c_ulong]
                x11.XFlush.argtypes = [ctypes.c_void_p]
                x11.XCloseDisplay.argtypes = [ctypes.c_void_p]
                display = x11.XOpenDisplay(None)
                assert display, "could not open X11 display"
                other = x11.XCreateSimpleWindow(display, x11.XDefaultRootWindow(display), 0, 0, 2, 2, 0, 0, 0)
                x11.XMapWindow(display, other)
                x11.XFlush(display)
                subprocess.run(["xdotool", "windowfocus", "--sync", str(other)], check=True, timeout=5)
                focused = int(subprocess.check_output(["xdotool", "getwindowfocus"], text=True).strip())
                assert focused == other, "test window did not receive focus"
                for _ in range(5):
                    subprocess.run(["xdotool", "key", "--clearmodifiers", "ctrl+alt+shift+t"], check=True, timeout=5)
                    time.sleep(0.1)
                x11.XDestroyWindow(display, other)
                x11.XFlush(display)
                deadline = time.monotonic() + 20
                while not report.is_file() and process.poll() is None and time.monotonic() < deadline:
                    time.sleep(0.1)
                assert report.is_file(), "TDIGI did not write its smoke report"
                observation = json.loads(report.read_text())
                assert observation["layout"]["txState"] == "pending:tx.stopped", observation["layout"]
                assert process.wait(timeout=10) == 0
            finally:
                if display:
                    x11.XCloseDisplay(display)
                if process.poll() is None:
                    process.kill()
                    process.wait()


if __name__ == "__main__":
    main()
