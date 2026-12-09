#!/usr/bin/env python3
"""Copy the decoder's exact non-glibc ELF closure into a private resource directory."""
import json
import re
import shutil
import subprocess
import sys
from pathlib import Path

HOST = {"libc.so.6", "libm.so.6", "libmvec.so.1", "libdl.so.2", "libpthread.so.0", "librt.so.1",
        "ld-linux-x86-64.so.2", "linux-vdso.so.1"}
jt9, stage = map(Path, sys.argv[1:])
private = stage / "lib"
private.mkdir(parents=True, exist_ok=True)
shutil.copy2(jt9, stage / "jt9")
output = subprocess.check_output(["ldd", jt9], text=True)
assert "not found" not in output, output
origins = {}
for soname, path in re.findall(r"^\s*(\S+) => (/\S+) ", output, re.M):
    if soname in HOST:
        continue
    assert "/" not in soname, soname
    dest = private / soname
    shutil.copyfile(path, dest)
    origins[f"lib/{soname}"] = str(Path(path).resolve())
    subprocess.run(["patchelf", "--set-rpath", "$ORIGIN", dest], check=True)
subprocess.run(["patchelf", "--set-rpath", "$ORIGIN/lib", stage / "jt9"], check=True)
(stage / "origins.json").write_text(json.dumps(origins, indent=2) + "\n")
print(output)
