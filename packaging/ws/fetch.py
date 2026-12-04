#!/usr/bin/env python3
"""Retrieve WS 3.2.0 build 260924 inputs using verified content-addressed paths."""
import argparse
from concurrent.futures import ThreadPoolExecutor
from datetime import datetime, timezone
import hashlib
from http.client import HTTPException
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
from urllib.request import Request, urlopen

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


def range_download(url, part, size):
    # SourceForge's assigned mirrors sometimes throttle a single stream. The
    # complete pinned digest still governs acceptance, never the range headers.
    result = subprocess.run(["curl", "-fsSIL", "--max-time", "30", "-o", os.devnull,
                             "-w", "%{url_effective}", url], text=True, capture_output=True)
    if result.returncode != 0:
        return False
    resolved = result.stdout.strip()
    block = 2 * 1024 * 1024
    ranges = [(start, min(start + block, size) - 1) for start in range(0, size, block)]

    def chunk(bounds):
        start, end = bounds
        expected = f"bytes {start}-{end}/{size}"
        for attempt in range(2):
            try:
                request = Request(resolved, headers={"Range": f"bytes={start}-{end}", "User-Agent": "curl/8"})
                with urlopen(request, timeout=45) as response:
                    if response.status != 206 or response.headers.get("Content-Range") != expected:
                        return None
                    data = response.read(end - start + 2)
                if len(data) == end - start + 1:
                    path = part.parent / f"range-{start}"
                    path.write_bytes(data)
                    return path
            except (OSError, ValueError, HTTPException):
                if attempt == 1:
                    return None
        return None

    first = chunk(ranges[0])
    if first is None:
        return False
    with ThreadPoolExecutor(max_workers=6) as pool:
        pieces = [first, *pool.map(chunk, ranges[1:])]
    if any(piece is None for piece in pieces):
        return False
    with part.open("wb") as out:
        for piece in pieces:
            with piece.open("rb") as data:
                shutil.copyfileobj(data, out)
    return True


def record(dest, item, origin):
    receipt = {"file": item["file"], "sha256": item["sha256"], "bytes": item["bytes"],
               "release": BASE + item["path"] + "/download", "origin": origin,
               "verified_at": datetime.now(timezone.utc).isoformat()}
    with tempfile.NamedTemporaryFile(mode="w", dir=dest.parent, delete=False, encoding="utf-8") as out:
        json.dump(receipt, out, indent=2)
        scratch = out.name
    os.replace(scratch, dest.with_suffix(dest.suffix + ".receipt.json"))


def fetch(cache, key, local=None):
    item = LOCK[key]
    dest = cache / item["sha256"] / item["file"]
    dest.parent.mkdir(parents=True, exist_ok=True)
    if verify(dest, item):
        if not dest.with_suffix(dest.suffix + ".receipt.json").is_file():
            record(dest, item, "verified immutable cache")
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
            record(dest, item, "verified local input")
            return dest.resolve()
        mirrors = [
            BASE + item["path"] + "/download",
            "https://downloads.sourceforge.net/project/wsjt-x-improved/WS_v3.2.0/" + item["path"],
            "https://netix.dl.sourceforge.net/project/wsjt-x-improved/WS_v3.2.0/" + item["path"],
            "https://pilotfiber.dl.sourceforge.net/project/wsjt-x-improved/WS_v3.2.0/" + item["path"],
        ]
        for url in mirrors:
            part.unlink(missing_ok=True)
            if range_download(url, part, item["bytes"]) and verify(part, item):
                os.replace(part, dest)
                record(dest, item, url)
                print(f"Verified {item['file']} via ranges from {url}", file=sys.stderr)
                return dest.resolve()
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
                    record(dest, item, url)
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
