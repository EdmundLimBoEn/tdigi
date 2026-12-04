"""Verify and stage only the reviewed Windows decoder import closure."""
import argparse
import hashlib
import json
import os
from pathlib import Path
import re
import shutil
import subprocess
import tarfile

HERE = Path(__file__).resolve().parent


def digest(path):
    with path.open("rb") as stream:
        return hashlib.file_digest(stream, "sha256").hexdigest()


def verify_hash(path, expected):
    actual = digest(path)
    if actual != expected:
        raise RuntimeError(f"{path}: SHA-256 {actual}, expected {expected}")


def imports(path, dumpbin):
    if dumpbin:
        output = subprocess.check_output(
            [dumpbin, "/DEPENDENTS", str(path)], text=True, errors="replace"
        )
        pattern = r"(?im)^\s*([\w.+-]+\.dll)\s*$"
    else:
        output = subprocess.check_output(["objdump", "-p", str(path)], text=True)
        pattern = r"(?im)^\s*DLL Name:\s*([\w.+-]+\.dll)\s*$"
    return {name.lower() for name in re.findall(pattern, output)}


def stage(args):
    manifest_path = HERE / "decoder-manifest.json"
    manifest = json.loads(manifest_path.read_text(encoding="utf-8"))
    verify_hash(args.installer, manifest["installerSha256"])
    verify_hash(args.source, manifest["sourceSha256"])
    files = {item["name"].lower(): item for item in manifest["files"]}
    system = set(manifest["systemImports"])
    # Inspect import tables recursively instead of redistributing the full bin directory.
    pending = ["jt9.exe"]
    visited = set()
    system_seen = set()
    while pending:
        name = pending.pop()
        if name in visited:
            continue
        item = files[name]
        path = args.extracted / "bin" / item["name"]
        verify_hash(path, item["sha256"])
        visited.add(name)
        dependencies = imports(path, args.dumpbin)
        for dependency in dependencies:
            if dependency in files:
                pending.append(dependency)
            elif dependency in system:
                system_seen.add(dependency)
                if os.name == "nt" and not dependency.startswith(("api-ms-", "ext-ms-")):
                    if not (Path(os.environ["SystemRoot"]) / "System32" / dependency).is_file():
                        raise RuntimeError(f"Missing expected system DLL: {dependency}")
            else:
                raise RuntimeError(f"{name}: unreviewed import {dependency}")
    if visited != files.keys() or system_seen != system:
        raise RuntimeError(f"PE closure changed: {visited}, {system_seen}")

    args.stage.mkdir(parents=True, exist_ok=False)
    for item in manifest["files"]:
        shutil.copy2(args.extracted / "bin" / item["name"], args.stage / item["name"])
    shutil.copy2(manifest_path, args.stage)
    shutil.copy2(HERE / "DECODER-NOTICES.md", args.stage)
    # Read the upstream notices by name, not by unpacking arbitrary source paths.
    with tarfile.open(args.source, "r:gz") as archive:
        for name in ("COPYING", "AUTHORS"):
            matches = [
                member for member in archive.getmembers()
                if member.isfile() and Path(member.name).name == name
            ]
            if not matches:
                raise RuntimeError(f"WSJT-X source missing {name}")
            member = min(matches, key=lambda m: len(Path(m.name).parts))
            with archive.extractfile(member) as source:
                (args.stage / name).write_bytes(source.read())
    print(f"Verified {len(visited)} decoder PE files and {len(system_seen)} system imports")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--installer", required=True, type=Path)
    parser.add_argument("--extracted", required=True, type=Path)
    parser.add_argument("--source", required=True, type=Path)
    parser.add_argument("--stage", required=True, type=Path)
    parser.add_argument("--dumpbin", help="MSVC dumpbin path; defaults to objdump on Linux")
    stage(parser.parse_args())
