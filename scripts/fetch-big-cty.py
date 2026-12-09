#!/usr/bin/env python3
"""Fetch the pinned Big CTY distribution used by TDIGI."""

import hashlib
import io
import csv
from pathlib import Path
from urllib.request import urlopen
from zipfile import ZipFile

URL = "https://www.country-files.com/bigcty/download/2026/bigcty-20261130.zip"
SHA256 = "bb9276287c5882e8388ba72b7dc5337a5fdaad38e2f83dd6b7f773b52027c979"
DESTINATION = Path(__file__).resolve().parents[1] / "crates/tdigi-core/src/cty.dat"


def main():
    with urlopen(URL, timeout=30) as response:
        archive = response.read(2_000_000)
    if hashlib.sha256(archive).hexdigest() != SHA256:
        raise ValueError("Big CTY archive checksum mismatch")
    with ZipFile(io.BytesIO(archive)) as zipped:
        data = zipped.read("cty.dat")
        rows = list(csv.reader(io.StringIO(zipped.read("cty.csv").decode("utf-8"))))
    DESTINATION.write_bytes(data)
    codes = "".join(f"{row[0].upper()} {row[2]}\n" for row in rows)
    DESTINATION.with_name("cty-codes.txt").write_text(codes, encoding="utf-8")
    print(f"Wrote {DESTINATION}: {hashlib.sha256(data).hexdigest()}")


if __name__ == "__main__":
    main()
