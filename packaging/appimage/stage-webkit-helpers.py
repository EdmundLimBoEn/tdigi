#!/usr/bin/env python3
"""Complete Tauri's WebKit sandbox helper paths after GTK relocation."""
import mmap
from pathlib import Path
import re
import shutil
import subprocess
import sys

appdir = Path(sys.argv[1])
gui = appdir / "usr"
webkit = gui / "lib/libwebkit2gtk-4.1.so.0"
host = {"libc.so.6", "libm.so.6", "libmvec.so.1", "libdl.so.2", "libpthread.so.0", "librt.so.1",
        "ld-linux-x86-64.so.2", "linux-vdso.so.1"}
for helper in ("bwrap", "xdg-dbus-proxy"):
    # The pinned GTK plugin replaces '/usr' with '././' in WebKit's library.
    # Its compiled absolute helper paths then resolve inside AppRun's usr cwd.
    with webkit.open("rb") as source, mmap.mmap(source.fileno(), 0, access=mmap.ACCESS_READ) as library:
        assert library.find(f"././/bin/{helper}".encode()) >= 0, helper
    source = Path("/usr/bin") / helper
    destination = gui / "bin" / ("bwrap.real" if helper == "bwrap" else helper)
    shutil.copyfile(source, destination)
    destination.chmod(0o755)  # The shipped helper uses ordinary user namespaces, never setuid.
    output = subprocess.check_output(["ldd", source], text=True)
    assert "not found" not in output, output
    print(helper, output)
    for soname, path in re.findall(r"^\s*(\S+) => (/\S+) ", output, re.M):
        if soname in host:
            continue
        if any((directory / soname).is_file() for directory in (gui / "lib", gui / "lib/x86_64-linux-gnu")):
            continue
        shutil.copyfile(path, gui / "lib" / soname)

# Keep WebKit's sandbox arguments intact while converting its relocated bind paths.
wrapper = gui / "bin/bwrap"
shutil.copyfile(Path(__file__).with_name("bwrap-wrapper.sh"), wrapper)
wrapper.chmod(0o755)

# WebKit's bubblewrap launcher binds LD_LIBRARY_PATH roots into each child
# sandbox. Include the executable-only directory so the relocated DBus proxy
# is visible at AppRun's cwd after /tmp becomes a private tmpfs.
hook = appdir / "apprun-hooks/linuxdeploy-plugin-gtk.sh"
with hook.open("a") as script:
    script.write('\nunset WEBKIT_DISABLE_SANDBOX_THIS_IS_DANGEROUS\nexport WEBKIT_FORCE_SANDBOX=1\n')
    script.write('\nexport LD_LIBRARY_PATH="$APPDIR/usr/bin${LD_LIBRARY_PATH:+:$LD_LIBRARY_PATH}"\n')
