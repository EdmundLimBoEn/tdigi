#!/usr/bin/env python3
"""Retain host sandbox paths while relocating the WebKit helper executables."""
from pathlib import Path
import subprocess
import sys

appdir = Path(sys.argv[1])
destination = appdir / "usr/lib/libwebkit2gtk-4.1.so.0"
original = Path("/usr/lib/x86_64-linux-gnu/libwebkit2gtk-4.1.so.0")
# Tauri's GTK plugin performs a blanket in-place /usr -> ././ substitution,
# which also rewrites WebKit's host sandbox bind roots. Reconstruct the DSO
# from the exact builder package and relocate only its shipped helper paths.
rpath = subprocess.check_output(["patchelf", "--print-rpath", destination], text=True).strip()
data = original.read_bytes()
for prefix in (
    b"/usr/lib/x86_64-linux-gnu/webkit2gtk-4.1",
    b"/usr/bin/bwrap",
    b"/usr/bin/xdg-dbus-proxy",
):
    count = data.count(prefix)
    assert count > 0, prefix
    replacement = b"././" + prefix[4:]
    assert len(replacement) == len(prefix)
    data = data.replace(prefix, replacement)
    print(f"Relocated {prefix.decode()}: {count} occurrence(s)")
# Exact host bind root for bwrap remains an absolute system path.
assert b"/usr/lib\0" in data and b"/usr/share\0" in data
destination.write_bytes(data)
if rpath:
    subprocess.run(["patchelf", "--set-rpath", rpath, destination], check=True)
