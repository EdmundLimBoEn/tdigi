#!/usr/bin/env python3
"""Retrieve WS 3.2.0 build 260924 inputs using verified content-addressed paths."""
import argparse
import hashlib
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile

ROOT = Path(__file__).resolve().parent
LOCK = json.loads((ROOT / "inputs.lock.json").read_text())
BASE = "https://sourceforge.net/projects/wsjt-x-improved/files/WS_v3.2.0/"


def digest(path):
    with path.open("rb") as data:
        h = hashlib.sha256()
        for block in iter(lambda: data.read(1024 * 1024), b""):
            h.update(block)
        return h.hexdigest()


def verify(path, item):
    return (
        path.is_file()
        and path.stat().st_size == item["bytes"]
        and digest(path) == item["sha256"]
    )


def fetch(cache, key, local=None):
    item = LOCK[key]
    dest = cache / item["sha256"] / item["file"]
    dest.parent.mkdir(parents=True, exist_ok=True)
    if verify(dest, item):
        return dest.resolve()
    # Per-process temporary names prevent concurrent partial downloads from
    # becoming cache hits. Replacement is atomic, and only verified bytes win.
    with tempfile.TemporaryDirectory(dir=dest.parent) as scratch:
        part = Path(scratch) / "download.part"
        if local:
            shutil.copyfile(local / item["file"], part)
            if not verify(part, item):
                raise ValueError(f"Incorrect local input: {local / item['file']}")
            os.replace(part, dest)
            return dest.resolve()
        mirrors = [
            BASE + item["path"] + "/download",
            "https://downloads.sourceforge.net/project/wsjt-x-improved/WS_v3.2.0/" + item["path"],
            "https://netix.dl.sourceforge.net/project/wsjt-x-improved/WS_v3.2.0/" + item["path"],
            "https://pilotfiber.dl.sourceforge.net/project/wsjt-x-improved/WS_v3.2.0/" + item["path"],
        ]
        for url in mirrors:
            part.unlink(missing_ok=True)
            for attempt in range(3):
                result = subprocess.run(
                    ["curl", "--fail", "--location", "--connect-timeout", "20",
                     "--max-time", "600", "--continue-at", "-", "--output", str(part), url],
                    stdout=sys.stderr,
                )
                if verify(part, item):
                    print(f"Verified {item['file']} from {url}", file=sys.stderr)
                    os.replace(part, dest)
                    return dest.resolve()
                if result.returncode not in (18, 28, 56):
                    break
        raise RuntimeError(f"Unable to download verified WS input {key}")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--cache", type=Path, required=True)
    parser.add_argument("--local", type=Path, help="Directory containing previously verified inputs")
    parser.add_argument("key", choices=LOCK)
    args = parser.parse_args()
    print(fetch(args.cache, args.key, args.local))
