#!/usr/bin/env python3
"""Regenerate the immutable Jammy builder lock from signed APT metadata.

Run only when intentionally refreshing the builder, against the digest-pinned
Ubuntu container named on the command line after apt-get update (deb + deb-src).
This script reads APT's exact solver result, never selects unpinned CI packages.
"""
import json
from pathlib import Path
import re
import shlex
import subprocess
import sys
from urllib.parse import unquote, urlparse

root = Path(__file__).resolve().parent
container = sys.argv[1]
docker = shlex.split(" ".join(sys.argv[2:]) or "docker")
base_digest = "sha256:b8b6ee6aa931ecd9d0d952abc34dc0e5f7c6a30c6bb71b079fe399fde0329c02"


def run(*cmd):
    return subprocess.check_output([*docker, "exec", container, *cmd], text=True)


def records(kind):
    command = [*docker, "exec", container, "bash", "-c",
               f'for f in /var/lib/apt/lists/*_{kind}*; do /usr/lib/apt/apt-helper cat-file "$f"; printf "\\n"; done']
    with subprocess.Popen(command, stdout=subprocess.PIPE, text=True) as process:
        item = {}
        previous = ""
        for raw in process.stdout:
            line = raw.rstrip("\n")
            if not line:
                if item:
                    yield item
                item = {}
                previous = ""
            elif line.startswith((" ", "\t")):
                item[previous] += "\n" + line.strip()
            else:
                previous, value = line.split(":", 1)
                item[previous] = value.strip()
        if item:
            yield item
        assert process.wait() == 0


def identity(record):
    source = record.get("Source", record["Package"])
    match = re.fullmatch(r"([^ ]+) \(([^)]+)\)", source)
    return match.groups() if match else (source, record["Version"])


base = {}
final_sources = {}
for line in run("dpkg-query", "-W", "-f=${Package}\t${Architecture}\t${Version}\t${source:Package}\t${source:Version}\n").splitlines():
    package, arch, version, source, source_version = line.split("\t")
    base[(package, arch)] = version
    final_sources[(package, arch)] = (source, source_version)
requested = (root / "ubuntu-build-packages.txt").read_text().split()
output = run("apt-get", "-qq", "--yes", "--print-uris", "--no-install-recommends", "install", *requested)
selected = {}
for line in output.splitlines():
    if line.startswith("'http"):
        uri, _, size, _ = shlex.split(line)
        filename = unquote(urlparse(uri).path).split("/ubuntu/", 1)[1]
        selected[filename] = int(size)
assert len(selected) > 100, len(selected)
packages = {}
final = dict(base)
for item in records("Packages"):
    filename = item.get("Filename")
    if filename not in selected:
        continue
    assert selected[filename] == int(item["Size"])
    source, source_version = identity(item)
    row = {
        "package": item["Package"],
        "version": item["Version"],
        "arch": item["Architecture"],
        "file": filename,
        "bytes": int(item["Size"]),
        "sha256": item["SHA256"],
        "source": source,
        "source_version": source_version,
    }
    assert filename not in packages or packages[filename] == row, filename
    packages[filename] = row
    final[(row["package"], row["arch"])] = row["version"]
    final_sources[(row["package"], row["arch"])] = (source, source_version)
assert packages.keys() == selected.keys(), sorted(selected.keys()-packages.keys())
sources_needed = set(final_sources.values())
source_records = {}
for item in records("Sources"):
    key = (item.get("Package"), item.get("Version"))
    if key not in sources_needed:
        continue
    files = []
    for line in item["Checksums-Sha256"].splitlines():
        if not line.strip():
            continue
        digest, size, filename = line.split()
        files.append(dict(file=item["Directory"]+"/"+filename, bytes=int(size), sha256=digest))
    assert any(file["file"].endswith(".dsc") for file in files), key
    row = {"source": key[0], "version": key[1], "files": sorted(files, key=lambda x:x["file"])}
    encoded = "=".join(key)
    assert encoded not in source_records or source_records[encoded] == row, key
    source_records[encoded] = row
missing = sources_needed - {tuple(key.split("=", 1)) for key in source_records}
release_digests = run("bash", "-c", "sha256sum /var/lib/apt/lists/*_InRelease").splitlines()
metadata = {
    "base_image": base_digest,
    "snapshot_fallback": "20261204T100000Z",
    "signed_release_indexes": dict((line.split()[1].split("/")[-1],line.split()[0]) for line in release_digests),
    "packages": [packages[key] for key in sorted(packages)],
    "expected_installed": ["\t".join((package, arch, version)) for (package, arch), version in sorted(final.items())],
}
assert not missing, f"Builder package source missing from signed metadata: {sorted(missing)}"
(root/"ubuntu-packages.lock.json").write_text(json.dumps(metadata, indent=2)+"\n")
(root/"ubuntu-sources.lock.json").write_text(json.dumps(source_records, indent=2, sort_keys=True)+"\n")
print(f"Locked {len(packages)} binary packages and {len(source_records)} source versions")
