#!/usr/bin/env python3
"""Fetch immutable Jammy binary/source files from ordinary or snapshot mirrors."""
from concurrent.futures import ThreadPoolExecutor
import hashlib
import json
import os
from pathlib import Path
import shutil
import subprocess
import tempfile

ROOT = Path(__file__).resolve().parent


def load(name):
    return json.loads((ROOT / name).read_text())


def digest(path):
    h = hashlib.sha256()
    with path.open("rb") as source:
        for block in iter(lambda: source.read(1024 * 1024), b""):
            h.update(block)
    return h.hexdigest()


def verified(path, entry):
    return path.is_file() and path.stat().st_size == entry["bytes"] and digest(path) == entry["sha256"]


def fetch(entry, cache, snapshot):
    file = entry["file"]
    destination = Path(cache) / entry["sha256"] / Path(file).name
    if verified(destination, entry):
        return destination
    destination.parent.mkdir(parents=True, exist_ok=True)
    mirrors = [
        "http://archive.ubuntu.com/ubuntu/",
        "http://security.ubuntu.com/ubuntu/",
        "https://mirrors.edge.kernel.org/ubuntu/",
        "https://snapshot.ubuntu.com/ubuntu/" + snapshot + "/",
    ]
    with tempfile.TemporaryDirectory(dir=destination.parent) as tmp:
        part = Path(tmp) / "download"
        for mirror in mirrors:
            part.unlink(missing_ok=True)
            result = subprocess.run([
                "curl", "--fail", "--location", "--silent", "--show-error", "--retry", "2",
                "--connect-timeout", "25", "--max-time", "600", "--output", str(part),
                mirror + file,
            ])
            if result.returncode == 0 and verified(part, entry):
                os.replace(part, destination)
                print(f"Verified {file}", flush=True)
                return destination
    raise RuntimeError(f"Missing immutable Ubuntu input {file} ({entry['sha256']})")


def fetch_all(entries, cache, snapshot, workers=8):
    with ThreadPoolExecutor(max_workers=workers) as pool:
        return list(pool.map(lambda entry: fetch(entry, cache, snapshot), entries))


def populate_build_context(cache, output):
    lock = load("ubuntu-packages.lock.json")
    output = Path(output)
    debs = output / "debs"
    debs.mkdir(parents=True)
    files = fetch_all(lock["packages"], cache, lock["snapshot_fallback"])
    for file in files:
        destination = debs / file.name
        try:
            os.link(file, destination)
        except OSError:
            shutil.copyfile(file, destination)
    (output / "installed.txt").write_text("\n".join(lock["expected_installed"]) + "\n")
    (output / "debs.sha256").write_text("".join(f"{item['sha256']}  {Path(item['file']).name}\n"
                                               for item in lock["packages"]))


if __name__ == "__main__":
    import sys
    populate_build_context(*sys.argv[1:])
