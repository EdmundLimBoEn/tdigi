#!/usr/bin/env python3
"""Select the independently audited disk-decoder source from a pinned WS archive."""
import argparse
import hashlib
import io
import json
from pathlib import Path
import shutil
import tarfile

from fetch import LOCK, ROOT, verify


def sha256(data):
    return hashlib.sha256(data).hexdigest()


def checked_member(archive, name, digest):
    member = archive.getmember(name)
    if not member.isfile():
        raise ValueError(f"Not a regular file: {name}")
    data = archive.extractfile(member).read()
    if sha256(data) != digest:
        raise ValueError(f"Incorrect archive member: {name}")
    return data


def prepare(archive, dest):
    manifest = json.loads((ROOT / "source-inventory.json").read_text())
    if not verify(archive, LOCK["source"]):
        raise ValueError("WS source input failed locked size/hash verification")
    dest.mkdir(parents=True)
    with tarfile.open(archive) as outer:
        inner_data = checked_member(
            outer, "ws-3.2.0/src/ws.tgz", manifest["inner_archive_sha256"]
        )
        outer_copying = outer.extractfile("ws-3.2.0/COPYING").read()
    transforms = json.loads((ROOT / "patches/transformations.json").read_text())
    expected = manifest["files"] | manifest["excluded_originals"]
    seen = set()
    with tarfile.open(fileobj=io.BytesIO(inner_data), mode="r|gz") as inner:
        for member in inner:
            if not member.name.startswith("ws/"):
                continue
            filename = member.name[3:]
            if filename not in expected:
                continue
            if filename in seen or not member.isfile():
                raise ValueError(f"Unexpected archive member: {filename}")
            seen.add(filename)
            data = inner.extractfile(member).read()
            if sha256(data) != expected[filename]:
                raise ValueError(f"Incorrect archive member: {filename}")
            if filename in manifest["excluded_originals"]:
                continue
            if filename in transforms:
                data = apply_transform(data, transforms[filename])
            output = dest / filename
            output.parent.mkdir(parents=True, exist_ok=True)
            output.write_bytes(data)
    if seen != set(expected):
        raise ValueError(f"Missing archive members: {set(expected)-seen}")
    (dest / "COPYING.outer").write_bytes(outer_copying)
    for name in ("CMakeLists.txt", "sources.cmake", "source-inventory.json", "inputs.lock.json", "README.md", "fetch.py", "prepare-source.py", "compare.py", "test_tx_wave.py", "audit-binary.py", "relative-compile.py"):
        shutil.copyfile(ROOT / name, dest / name)
    shutil.copytree(ROOT / "patches", dest / "patches")
    shutil.copyfile(ROOT / "patches" / "jt9.f90", dest / "lib/jt9.f90")
    shutil.copyfile(ROOT / "patches" / "indexx.f90", dest / "lib/indexx.f90")
    shutil.copyfile(ROOT / "patches" / "sort-test.f90", dest / "sort-test.f90")
    (dest / "source-sha256.json").write_text(json.dumps({
        str(p.relative_to(dest)).replace("\\", "/"): sha256(p.read_bytes())
        for p in sorted(dest.rglob("*")) if p.is_file()
    }, indent=2) + "\n")


def apply_transform(data, rule):
    if isinstance(rule, list):
        for change in rule:
            data = apply_transform(data, change)
        return data
    if "replace" in rule:
        needle = rule["replace"].encode("ascii")
        if data.count(needle) != 1:
            raise ValueError("Unexpected replacement boundary")
        return data.replace(needle, rule["with"].encode("ascii"))
    # Delete by a pinned function boundary, without reproducing the excluded
    # Numerical Recipes implementation in this patch set.
    start = data.index(rule["remove_from"].encode("ascii"))
    end_token = rule["through"].encode("ascii")
    end = data.index(end_token, start) + len(end_token)
    return data[:start] + data[end:]


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("archive", type=Path)
    parser.add_argument("destination", type=Path)
    args = parser.parse_args()
    if args.destination.exists():
        parser.error("Destination must not exist")
    prepare(args.archive, args.destination)
