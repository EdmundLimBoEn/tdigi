#!/usr/bin/env python3
"""Close GUI/helper DT_NEEDED after linuxdeploy, leaving the host graphics ABI."""
from pathlib import Path
import re
import shutil
import subprocess
import sys

appdir = Path(sys.argv[1])
lib = appdir / "usr/lib"
# The host owns glibc, GL/EGL and its graphics-driver-facing X11/Wayland and
# compiler runtimes. Do not inject a Jammy libstdc++ into a newer Mesa driver.
HOST = {
    "ld-linux-x86-64.so.2", "libc.so.6", "libm.so.6", "libmvec.so.1",
    "libdl.so.2", "libpthread.so.0", "librt.so.1", "libresolv.so.2",
    "libgcc_s.so.1", "libstdc++.so.6",
    "libGL.so.1", "libEGL.so.1", "libGLX.so.0", "libGLdispatch.so.0",
    "libGLESv2.so.2", "libdrm.so.2", "libgbm.so.1",
    "libX11.so.6", "libX11-xcb.so.1", "libxcb.so.1",
    "libwayland-client.so.0", "libexpat.so.1",
    "libfontconfig.so.1", "libfreetype.so.6",
}

system = {}
for soname, path in re.findall(r"^\s*(\S+) \(libc6,x86-64[^)]*\) => (/\S+)", subprocess.check_output(["ldconfig", "-p"], text=True), re.M):
    system.setdefault(soname, Path(path))


def elf(path):
    if not path.is_file() or path.is_symlink() or path.is_relative_to(lib / "TDIGI/decoders"):
        return False
    with path.open("rb") as file:
        return file.read(4) == b"\x7fELF"


def needed(path):
    return set(re.findall(r"Shared library: \[([^]]+)\]", subprocess.check_output(["readelf", "-d", path], text=True)))


seen = set()
host_deps = set()
while True:
    new = [file for file in appdir.rglob("*") if file not in seen and elf(file)]
    if not new:
        break
    for file in new:
        seen.add(file)
        for dep in needed(file):
            if dep in HOST:
                host_deps.add(dep)
                continue
            if (lib / dep).is_file() or (lib / "x86_64-linux-gnu" / dep).is_file():
                continue
            assert dep in system, (file, dep)
            original = system[dep]
            shutil.copyfile(original, lib / dep)
            print(f"Completed GUI dependency {dep}: {original}")
print("Host ABI dependencies:", ", ".join(sorted(host_deps)))
