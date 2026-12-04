#!/usr/bin/env python3
"""Prime Tauri's cache from immutable checksums; reject changed moving release assets."""
import hashlib
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile

lock = json.loads(Path(__file__).with_name("tools.lock.json").read_text())
cache, tauri = map(Path, sys.argv[1:])
for name, entry in lock.items():
    if name == "runtime-x86_64":
        continue  # The shipping runtime is rebuilt with corresponding static source.
    path = cache / entry["sha256"] / name
    path.parent.mkdir(parents=True, exist_ok=True)
    if not path.exists():
        fd, scratch = tempfile.mkstemp(dir=path.parent)
        os.close(fd)
        try:
            command = ["curl", "--fail", "--location", "--retry", "3", "--connect-timeout", "30",
                       "--max-time", "600", "-o", scratch]
            if entry["url"].startswith("https://api.github.com"):
                command += ["-H", "Accept: application/octet-stream"]
                if os.environ.get("GITHUB_TOKEN"):
                    command += ["-H", f"Authorization: Bearer {os.environ['GITHUB_TOKEN']}"]
            subprocess.run(command + [entry["url"]], check=True)
            assert hashlib.sha256(Path(scratch).read_bytes()).hexdigest() == entry["sha256"], name
            os.replace(scratch, path)
        finally:
            Path(scratch).unlink(missing_ok=True)
    assert hashlib.sha256(path.read_bytes()).hexdigest() == entry["sha256"], path
    dest = tauri / entry["cache"]
    dest.parent.mkdir(parents=True, exist_ok=True)
    shutil.copyfile(path, dest)
    dest.chmod(0o755)
