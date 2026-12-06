#!/usr/bin/env python3
"""Retrieve WS 3.2.0 build 260924 inputs using verified content-addressed paths."""
import argparse
from concurrent.futures import ThreadPoolExecutor, as_completed
from datetime import datetime, timezone
from email import message_from_bytes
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
RANGE_TIMEOUT = 15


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
    result = subprocess.run(["curl", "-q", "-fsSIL", "--max-time", "30", "-o", os.devnull,
                             "-w", "%{url_effective}", url], text=True, capture_output=True)
    if result.returncode != 0:
        return False
    resolved = result.stdout.strip()
    block = 2 * 1024 * 1024
    ranges = [(start, min(start + block, size) - 1) for start in range(0, size, block)]

    def chunk(bounds):
        start, end = bounds
        length = end - start + 1
        header_path = part.parent / f"range-{start}.headers"
        with subprocess.Popen(
            ["curl", "-q", "-fsL", "--max-time", str(RANGE_TIMEOUT),
             "--range", f"{start}-{end}", "--dump-header", str(header_path), resolved],
            stdout=subprocess.PIPE,
        ) as transfer:
            # Cap the read even if the server ignores Range and sends the full file.
            data = transfer.stdout.read(length + 1)
            if len(data) > length:
                transfer.kill()
                return None
            if transfer.wait() != 0 or len(data) != length:
                return None

        # Redirect and proxy responses may precede the final HTTP response.
        responses = header_path.read_bytes().split(b"\r\n\r\n")
        status, _, headers = next(
            (response.partition(b"\r\n") for response in reversed(responses)
             if response.startswith(b"HTTP/")), (b"", b"", b""),
        )
        expected = f"bytes {start}-{end}/{size}"
        if (status.split()[1:2] != [b"206"]
                or message_from_bytes(headers).get("Content-Range") != expected):
            return None
        path = part.parent / f"range-{start}"
        path.write_bytes(data)
        return start, path

    first = chunk(ranges[0])
    if first is None:
        return False
    pieces = {first[0]: first[1]}
    pool = ThreadPoolExecutor(max_workers=6)
    try:
        futures = [pool.submit(chunk, bounds) for bounds in ranges[1:]]
        for fut in as_completed(futures):
            piece = fut.result()
            if piece is None:
                return False
            pieces[piece[0]] = piece[1]
    finally:
        # Running transfers have their own deadline; drain them before reusing scratch paths.
        pool.shutdown(cancel_futures=True)
    with part.open("wb") as out:
        for start, _end in ranges:
            with pieces[start].open("rb") as data:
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
        def accept(origin, via):
            os.replace(part, dest)
            record(dest, item, origin)
            print(f"Verified {item['file']} {via} {origin}", file=sys.stderr)
            return dest.resolve()

        # Range fetches fail in seconds on a throttled mirror. A single-stream
        # curl used to sit on --max-time 600, three times, before the next mirror.
        for url in mirrors:
            part.unlink(missing_ok=True)
            if range_download(url, part, item["bytes"]) and verify(part, item):
                return accept(url, "via ranges from")
        for url in mirrors:
            part.unlink(missing_ok=True)
            for _attempt in range(2):
                result = subprocess.run(
                    ["curl", "--fail", "--location", "--connect-timeout", "15",
                     "--max-time", "90", "--continue-at", "-", "--output", str(part), url],
                    stdout=sys.stderr,
                )
                if verify(part, item):
                    return accept(url, "from")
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
