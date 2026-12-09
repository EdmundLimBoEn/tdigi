"""Offline regression test for SourceForge range mirror failover."""
import hashlib
from http.client import HTTPConnection
from http.server import BaseHTTPRequestHandler
import json
import os
from pathlib import Path
import socket
from socketserver import ThreadingUnixStreamServer
import subprocess
import tempfile
from threading import Thread
import time
import unittest
from unittest.mock import patch

import fetch


class RangeDownloadTest(unittest.TestCase):
    def test_trickling_range_fails_over(self):
        block = 2 * 1024 * 1024
        data = b"a" * block + b"b" * 16

        class Mirror(BaseHTTPRequestHandler):
            def do_HEAD(self):
                self.send_response(200)
                self.end_headers()

            def do_GET(self):
                start, end = map(int, self.headers["Range"].removeprefix("bytes=").split("-"))
                self.send_response(206)
                self.send_header("Content-Range", f"bytes {start}-{end}/{len(data)}")
                self.send_header("Content-Length", str(end - start + 1))
                self.end_headers()
                if self.path == "/fixture/download" and start == block:
                    try:
                        for byte in data[start:end + 1]:
                            self.wfile.write(bytes([byte]))
                            time.sleep(0.15)
                    except (BrokenPipeError, ConnectionResetError):
                        pass
                else:
                    self.wfile.write(data[start:end + 1])

            def log_message(self, *_args):
                pass

        with tempfile.TemporaryDirectory() as tmp:
            endpoint = str(Path(tmp) / "mirror.sock")
            popen = subprocess.Popen

            def curl(command, **kwargs):
                url = command[-1]
                suffix = "/download" if url.endswith("/download") else ""
                return popen(
                    [*command[:1], "--disable", "--noproxy", "*", "--unix-socket", endpoint,
                     *command[1:-1], "http://mirror.invalid/fixture" + suffix],
                    **kwargs,
                )

            def connect(connection):
                connection.sock = socket.socket(socket.AF_UNIX)
                connection.sock.settimeout(connection.timeout)
                connection.sock.connect(endpoint)

            item = {"file": "input", "path": "fixture", "bytes": len(data),
                    "sha256": hashlib.sha256(data).hexdigest()}
            with ThreadingUnixStreamServer(endpoint, Mirror) as server:
                worker = Thread(target=server.serve_forever)
                worker.start()
                try:
                    with (
                        patch.object(fetch, "LOCK", {"fixture": item}),
                        patch.object(fetch, "RANGE_TIMEOUT", 0.5, create=True),
                        patch.object(subprocess, "Popen", curl),
                        patch.object(HTTPConnection, "connect", connect),
                        patch.dict(os.environ, {"no_proxy": "*"}),
                    ):
                        dest = fetch.fetch(Path(tmp) / "cache", "fixture")
                finally:
                    server.shutdown()
                    worker.join()

            receipt = json.loads(dest.with_suffix(".receipt.json").read_text())
            self.assertTrue(receipt["origin"].startswith("https://downloads.sourceforge.net/"), receipt["origin"])
            self.assertEqual(dest.read_bytes(), data)


if __name__ == "__main__":
    unittest.main()
