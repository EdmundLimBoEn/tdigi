#!/usr/bin/env python3
"""Seal generated resource files and verify their identity in the final image."""
import hashlib
import json
from pathlib import Path
import sys

mode, appdir, index_path = sys.argv[1:]
root, index_file = Path(appdir).resolve(), Path(index_path)
index = json.loads(index_file.read_text())
files = index["files"]
resource = "usr/lib/TDIGI/"
self_path = resource + "source-index.json"


def receipt(file):
    if file.is_symlink():
        return {"symlink": str(file.readlink())}
    digest = hashlib.sha256()
    with file.open("rb") as source:
        for block in iter(lambda: source.read(1024 * 1024), b""):
            digest.update(block)
    return {"sha256": digest.hexdigest(), "bytes": file.stat().st_size}


if mode == "seal":
    for file in sorted(root.rglob("*")):
        if not file.is_file() and not file.is_symlink():
            continue
        relative = file.relative_to(root).as_posix()
        if relative == self_path:
            continue
        if relative.startswith(resource + "licenses/") or relative == resource + "THIRD-PARTY-NOTICES.md":
            files[relative] = receipt(file) | {"generated": "Profile-specific native notices and licence texts"}
    index["self_excluded"] = self_path
    index_file.write_text(json.dumps(index, indent=2, sort_keys=True) + "\n")
    (root / self_path).write_bytes(index_file.read_bytes())
elif mode == "verify":
    assert (root / self_path).read_bytes() == index_file.read_bytes()
    sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
    from notices import ws_copyright
    attribution = ws_copyright((root / resource / "licenses/WS/license.adoc").read_bytes())
    assert attribution in (root / resource / "THIRD-PARTY-NOTICES.md").read_text()
    assert "libboost1.74-dev" in {item["package"].split(":")[0] for item in index["compiled_decoder_inputs"].values()}
    observed = {}
    for file in sorted(root.rglob("*")):
        if not file.is_file() and not file.is_symlink():
            continue
        relative = file.relative_to(root).as_posix()
        if relative == self_path:
            continue
        observed[relative] = receipt(file)
    assert set(observed) == set(files), (set(observed) - set(files), set(files) - set(observed))
    for relative, value in observed.items():
        assert all(files[relative][key] == field for key, field in value.items()), relative
    print(f"Verified {len(observed)} final AppDir entries")
else:
    raise ValueError(mode)
