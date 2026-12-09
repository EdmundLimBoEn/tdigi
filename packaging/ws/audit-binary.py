#!/usr/bin/env python3
"""Verify the linked file-decoder closure and reject the restricted SuperFox object."""
import argparse
import hashlib
import io
import json
from pathlib import Path
import re
import struct
import tarfile

from fetch import LOCK, ROOT, verify


def restricted_table(source, manifest):
    with tarfile.open(source) as outer:
        inner = outer.extractfile("ws-3.2.0/src/ws.tgz").read()
    assert hashlib.sha256(inner).hexdigest() == manifest["inner_archive_sha256"]
    with tarfile.open(fileobj=io.BytesIO(inner)) as tar:
        file = tar.extractfile("ws/lib/superfox/qpc/qpc_n127k50q128.c").read()
    assert hashlib.sha256(file).hexdigest() == manifest["excluded_originals"]["lib/superfox/qpc/qpc_n127k50q128.c"]
    text = re.sub(r"//[^\n]*|/\*.*?\*/", "", file.decode("ascii"), flags=re.S)
    initializer = text.split("qpccode_ds qpccode = {", 1)[1]
    numbers = list(map(int, re.findall(r"-?\d+", initializer)))
    fingerprint = struct.pack("<132i256B", *numbers)
    assert hashlib.sha256(fingerprint).hexdigest() == manifest["restricted_table_sha256"]
    return fingerprint


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--source", type=Path, required=True)
    parser.add_argument("--binary", type=Path, required=True)
    parser.add_argument("--map", type=Path, required=True)
    parser.add_argument("--reference", type=Path, required=True)
    args = parser.parse_args()
    manifest = json.loads((ROOT / "source-inventory.json").read_text())
    assert verify(args.source, LOCK["source"])
    fingerprint = restricted_table(args.source, manifest)
    old = args.reference.read_bytes()
    known_offsets = {2_522_688, 2_566_272}
    assert old.count(fingerprint) == 1 and old.index(fingerprint) in known_offsets
    assert fingerprint not in args.binary.read_bytes()
    link_map = args.map.read_text(errors="replace").lower()
    for excluded in ("sfrx_sub", "superfox", "qpc_n127", "bessi0_", "shmem_lock", "shmem.cpp", "shell.f90.o"):
        assert excluded not in link_map, excluded
    # Both ordinary mode entry points and the independent sort symbols must
    # appear in the actual linked program, not merely in the source inventory.
    for required in ("__ft8_decode_mod_decode", "__ft4_decode_mod_decode", "indexx_", "shell_"):
        assert required in link_map, required
    print("Link map and reference-positive restricted-table exclusion verified.")
    print(f"jt9 SHA-256 {hashlib.sha256(args.binary.read_bytes()).hexdigest()}")


if __name__ == "__main__":
    main()
