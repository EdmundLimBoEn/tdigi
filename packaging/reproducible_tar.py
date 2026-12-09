#!/usr/bin/env python3
"""Archive a tree with stable ordering, timestamps, ownership and gzip headers."""
import gzip
import os
from pathlib import Path
import sys
import tarfile


def archive_tree(destination, root, name=None):
    epoch = int(os.environ["SOURCE_DATE_EPOCH"])
    root = Path(root)

    def normalize(info):
        info.uid = info.gid = 0
        info.uname = info.gname = ""
        info.mtime = epoch
        info.mode = 0o755 if info.isdir() or info.mode & 0o111 else 0o644
        return info

    with open(destination, "wb") as output:
        compressed = str(destination).endswith(".gz")
        stream = gzip.GzipFile(filename="", mode="wb", fileobj=output, mtime=0) if compressed else output
        with stream, tarfile.open(fileobj=stream, mode="w", format=tarfile.PAX_FORMAT) as archive:
            if name:
                archive.add(root, arcname=name, filter=normalize)
            else:
                for path in sorted(root.iterdir()):
                    archive.add(path, arcname=path.name, filter=normalize)


if __name__ == "__main__":
    archive_tree(*sys.argv[1:])
