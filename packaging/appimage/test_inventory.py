"""Offline regression for interrupted AppImage corresponding-source downloads."""
import hashlib
import json
import os
from pathlib import Path
import subprocess
import tarfile
import tempfile
import unittest
from unittest.mock import patch

import inventory


class ReleaseSourcesTest(unittest.TestCase):
    def test_cancelled_http2_stream(self):
        with tempfile.TemporaryDirectory() as tmp:
            out = Path(tmp)
            notice = out / "LICENSE"
            notice.write_bytes(b"Example license\n")
            source = out / "tauri.tar.gz"
            with tarfile.open(source, "w:gz") as archive:
                archive.add(notice, "tauri/LICENSE")
            data = source.read_bytes()
            entry = dict(url=source.as_uri(), sha256=hashlib.sha256(data).hexdigest(),
                         license_files=["LICENSE"])
            (out / "source-tools.lock.json").write_text(json.dumps({source.name: entry}))
            run = subprocess.run

            def curl(command, **kwargs):
                dest = Path(command[command.index("-o") + 1])
                self.assertFalse(dest.exists())
                if "--http1.1" in command:
                    return run(["curl", "-q", "-sS", "--proto", "=file", *command[1:]], **kwargs)
                dest.write_bytes(data[:20])
                return run(["sh", "-c", "exit 92"], **kwargs)

            with (patch.object(inventory, "__file__", out / "inventory.py"),
                  patch.dict(os.environ, SOURCE_DATE_EPOCH="1"),
                  patch.object(subprocess, "run", side_effect=curl) as download):
                inventory.copy_release_sources(out, out / "licenses")

            self.assertEqual(download.call_count, 2)
            with tarfile.open(out / "appimage-tools-source.tar") as pack:
                self.assertEqual(pack.extractfile(source.name).read(), data)
            self.assertEqual((out / "licenses/tauri.tar/LICENSE").read_bytes(), notice.read_bytes())


if __name__ == "__main__":
    unittest.main()
