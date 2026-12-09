#!/usr/bin/env python3
"""Require the real jt9 loader init calls to use only its private runtime DSOs."""
from pathlib import Path
import re
import sys

jt9 = Path(sys.argv[1]).resolve()
trace = Path(sys.argv[2])
output = Path(sys.argv[3]) if len(sys.argv) == 4 else None
if trace.is_dir():
    # LD_DEBUG_OUTPUT traces every child of the packaged webview harness.
    # Select only the actual jt9 loader invocation, not a test-supplied path.
    selected = []
    for file in trace.glob("loader.*"):
        text = file.read_text(errors="replace")
        if f"initialize program: {jt9}" in text:
            selected.append(text)
    assert selected, f"Did not observe actual packaged jt9 in {trace}"
else:
    selected = [trace.read_text(errors="replace")]
host = {"libc.so.6", "libm.so.6", "libmvec.so.1", "libpthread.so.0", "libdl.so.2", "librt.so.1", "ld-linux-x86-64.so.2"}
for text in selected:
    paths = [Path(path.strip()) for path in re.findall(r"calling init: (/.+)", text)]
    private = [path for path in paths if path.name not in host]
    assert private and all(path.is_relative_to(jt9.parent / "lib") for path in private), private
    assert any("fftw" in path.name for path in private), private
    assert not any(re.search(r"webkit|gtk|Qt", path.name) for path in paths), paths
if output:
    output.write_text("\n".join(selected))
print(f"Verified {len(selected)} loader trace(s) for {jt9}")
