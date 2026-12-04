#!/usr/bin/env python3
"""Retrieve matching Alpine static-runtime source recipes by installed commit."""
import json
import os
from pathlib import Path
import subprocess
import sys
import urllib.request

out = Path(sys.argv[1]).resolve()
out.mkdir(parents=True)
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
    if dest.exists():
        continue
    dest.mkdir()
    headers = {"Accept": "application/vnd.github+json"}
    if os.environ.get("GITHUB_TOKEN"):
        headers["Authorization"] = "Bearer " + os.environ["GITHUB_TOKEN"]
    url = f"https://api.github.com/repos/alpinelinux/aports/contents/main/{origin}?ref={commit}"
    with urllib.request.urlopen(urllib.request.Request(url, headers=headers), timeout=60) as response:
        files = json.load(response)
    for file in files:
        if file["type"] != "file":
            raise RuntimeError(f"Unexpected recipe entry: {file}")
        with urllib.request.urlopen(file["download_url"], timeout=60) as response:
            (dest / file["name"]).write_bytes(response.read())
    distfiles = dest / "distfiles"
    distfiles.mkdir()
    env = dict(os.environ, SRCDEST=str(distfiles),
               DISTFILES_MIRROR="https://distfiles.alpinelinux.org/distfiles/v3.21")
    subprocess.run(["abuild", "-F", "fetch"], cwd=dest, env=env, check=True, timeout=1200)
    subprocess.run(["abuild", "-F", "verify"], cwd=dest, env=env, check=True, timeout=1200)
    index[package] = {"origin": origin, "version": record["V"], "aports_commit": commit}
(out / "package-index.json").write_text(json.dumps(index, indent=2) + "\n")
