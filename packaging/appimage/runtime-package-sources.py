#!/usr/bin/env python3
"""Retrieve matching Alpine static-runtime source recipes by installed commit."""
from http.client import IncompleteRead
import json
import os
from pathlib import Path
import socket
import subprocess
import sys
import tempfile
import time
from urllib.error import HTTPError, URLError
import urllib.request

RETRIES = 3


def transient(error):
    if isinstance(error, HTTPError):
        error.close()
        return error.code in (408, 429, 500, 502, 503, 504)
    if isinstance(error, URLError):
        error = error.reason
    if isinstance(error, socket.gaierror):
        return error.errno == socket.EAI_AGAIN
    return isinstance(error, (ConnectionError, TimeoutError, IncompleteRead))


def download(request, size=None):
    for attempt in range(RETRIES + 1):
        try:
            with urllib.request.urlopen(request, timeout=60) as response:
                data = response.read()
                if response.status == 206 or (size is not None and len(data) < size):
                    raise IncompleteRead(data)
                if response.status != 200 or (size is not None and len(data) != size):
                    raise ValueError("Unexpected Alpine recipe response")
                return data
        except (OSError, IncompleteRead) as error:
            if not transient(error) or attempt == RETRIES:
                raise
            time.sleep(2 ** attempt)


def collect(out):
    out.mkdir()
    db = Path("/lib/apk/db/installed").read_text()
    fields = {}
    for block in db.split("\n\n"):
        record = dict(line.split(":", 1) for line in block.splitlines() if ":" in line)
        if "P" in record:
            fields[record["P"]] = record
    index = {}
    for package in ["musl-dev", "zstd-static", "zlib-static", "gcc"]:
        record = fields[package]
        origin, commit = record["o"], record["c"]
        dest = out / origin
        dest.mkdir()
        url = f"https://api.github.com/repos/alpinelinux/aports/contents/main/{origin}?ref={commit}"
        request = urllib.request.Request(url, headers={"Accept": "application/vnd.github+json"})
        if os.environ.get("GITHUB_TOKEN"):
            request.add_unredirected_header("Authorization", "Bearer " + os.environ["GITHUB_TOKEN"])
        for file in json.loads(download(request)):
            if file["type"] != "file":
                raise RuntimeError(f"Unexpected recipe entry: {file}")
            (dest / file["name"]).write_bytes(download(file["download_url"], file["size"]))
        distfiles = dest / "distfiles"
        distfiles.mkdir()
        env = dict(os.environ, SRCDEST=str(distfiles),
                   DISTFILES_MIRROR="https://distfiles.alpinelinux.org/distfiles/v3.21")
        env.pop("GITHUB_TOKEN", None)
        # abuild links inputs by absolute path in srcdir. Keep the temporary
        # links out of the archive, where they'd break on rename and vary per build.
        with tempfile.TemporaryDirectory(dir=out.parent) as work:
            env["srcdir"] = work
            for step in ("fetch", "verify"):
                subprocess.run(["abuild", "-F", step], cwd=dest, env=env, check=True, timeout=1200)
        index[package] = {"origin": origin, "version": record["V"], "aports_commit": commit}
    (out / "package-index.json").write_text(json.dumps(index, indent=2) + "\n")


if __name__ == "__main__":
    target = Path(sys.argv[1]).resolve()
    if target.exists():
        raise FileExistsError(target)
    target.parent.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory(dir=target.parent) as tmp:
        staged = Path(tmp) / target.name
        collect(staged)
        staged.rename(target)
