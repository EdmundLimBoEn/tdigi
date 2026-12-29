"""Offline regression test for SourceForge range mirror failover."""
from contextlib import contextmanager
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
from urllib.parse import parse_qs, urlsplit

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

        with self.mirrors(Mirror, data) as cache:
            dest = fetch.fetch(cache, "fixture")
            receipt = json.loads(dest.with_suffix(".receipt.json").read_text())
            self.assertTrue(receipt["origin"].startswith("https://downloads.sourceforge.net/"), receipt["origin"])
            self.assertEqual(dest.read_bytes(), data)

    @contextmanager
    def mirrors(self, Mirror, data):
        with tempfile.TemporaryDirectory() as tmp:
            endpoint = str(Path(tmp) / "mirror.sock")
            popen = subprocess.Popen

            def curl(command, **kwargs):
                url = urlsplit(command[-1])
                path = url.path[url.path.index("/fixture"):]
                if url.query:
                    path += "?" + url.query
                return popen(
                    [*command[:1], "--disable", "--noproxy", "*", "--unix-socket", endpoint,
                     *command[1:-1], "http://mirror.invalid" + path],
                    **kwargs,
                )

            def connect(connection):
                connection.sock = socket.socket(socket.AF_UNIX)
                connection.sock.settimeout(connection.timeout)
                connection.sock.connect(endpoint)

            item = {"file": "input", "path": "fixture", "bytes": len(data),
                    "sha256": hashlib.sha256(data).hexdigest()}
            with ThreadingUnixStreamServer(endpoint, Mirror) as server:
                worker = Thread(target=server.serve_forever, args=(0.05,))
                worker.start()
                try:
                    with (
                        patch.object(fetch, "LOCK", {"fixture": item}),
                        patch.object(fetch, "RANGE_TIMEOUT", 0.5, create=True),
                        patch.object(subprocess, "Popen", curl),
                        patch.object(HTTPConnection, "connect", connect),
                        patch.dict(os.environ, {"no_proxy": "*"}),
                    ):
                        yield Path(tmp) / "cache"
                finally:
                    server.shutdown()
                    worker.join()

    def test_failed_resume_switches_to_distinct_mirror(self):
        data = b"verified input"
        requests = []

        class Mirror(BaseHTTPRequestHandler):
            def do_HEAD(self):
                self.send_response(503)
                self.end_headers()

            def do_GET(self):
                url = urlsplit(self.path)
                if url.path in ("/fixture/download", "/fixture"):
                    # Every unpinned route (including bare mirror hosts) converges here.
                    name = parse_qs(url.query).get("use_mirror", ["assigned"])[0]
                    self.send_response(302)
                    self.send_header("Location", "/fixture/" + name)
                    self.end_headers()
                    return

                resume = self.headers.get("Range")
                requests.append((url.path, resume))
                if url.path == "/fixture/assigned" and len(requests) == 1:
                    self.send_response(200)
                    self.send_header("Content-Length", str(len(data)))
                    self.end_headers()
                    self.wfile.write(data[:5])
                elif url.path == "/fixture/ixpeering":
                    self.send_response(200)
                    self.end_headers()
                    self.wfile.write(data)
                else:
                    self.send_response(504 if resume else 503)
                    self.send_header("Retry-After", "3600")
                    self.end_headers()

            def log_message(self, *_args):
                pass

        with self.mirrors(Mirror, data) as cache:
            dest = fetch.fetch(cache, "fixture")
            self.assertEqual(dest.read_bytes(), data)
            self.assertEqual(requests, [
                ("/fixture/assigned", None), ("/fixture/assigned", "bytes=5-"),
                ("/fixture/gigenet", None), ("/fixture/ixpeering", None),
            ])
            receipt = json.loads(dest.with_suffix(".receipt.json").read_text())
            self.assertEqual(urlsplit(receipt["origin"]).query, "use_mirror=ixpeering")

    def test_slow_stream_reuses_only_unspent_mirror_time(self):
        data = bytes(range(256)) * 4096
        item = {"file": "input", "path": "fixture", "bytes": len(data),
                "sha256": hashlib.sha256(data).hexdigest()}

        def wait(seconds):
            nonlocal elapsed
            elapsed += seconds

        def transfer(command, **_kwargs):
            mirror = parse_qs(urlsplit(command[-1]).query).get("use_mirror", [None])[0]
            if mirror:
                if case == "unavailable":
                    headers = Path(command[command.index("--dump-header") + 1])
                    headers.write_bytes(b"HTTP/1.1 503 Service Unavailable\r\n\r\n")
                    return subprocess.CompletedProcess(command, 22)
                if case in ("steady", "reset"):
                    return subprocess.CompletedProcess(command, 7)
            path = Path(command[command.index("--output") + 1])
            start = path.stat().st_size if path.exists() and "--continue-at" in command else 0
            seconds = int(command[command.index("--max-time") + 1])
            # On CI the resumed body sometimes arrived more slowly than the first.
            rate = (2200 if start else 4300) if case == "unavailable" else 3072
            if case in ("slow mirrors", "fast last"):
                # A full WS source transfer at the observed 145 to 185 KiB/s
                # takes seven to nine minutes. Scale down both rate and size.
                rate = 2200 if mirror else 1850
            if case == "fast last" and mirror == "altushost-swe":
                rate = 8000
            if case == "too slow":
                rate = 1050
            if case == "fading":
                # The best mirror slips below the rate needed to finish.
                # A slower start elsewhere can still turn into a fast resume.
                rate = 2200
                if mirror in ("ixpeering", "altushost-swe"):
                    rate = 4200 if start else 1900
                elif start >= 2 * 90 * rate:
                    rate = 1400
            if case in ("late surge", "empty start"):
                if mirror == "altushost-swe":
                    return subprocess.CompletedProcess(command, 7)
                rate = 2200
                if mirror == "ixpeering":
                    if case == "empty start" and elapsed == 360:
                        wait(seconds)
                        return subprocess.CompletedProcess(command, 28)
                    rate = 4200 if start else 1900
                elif case == "late surge" and start >= 2 * 90 * rate:
                    # A redirect now leads to a mirror that rejects Range.
                    return subprocess.CompletedProcess(command, 33)
            if "--speed-limit" in command and rate < int(command[command.index("--speed-limit") + 1]):
                seconds = min(seconds, int(command[command.index("--speed-time") + 1]))
            block = data[start:start + seconds * rate]
            with path.open("ab" if start else "wb") as output:
                output.write(block)
            wait(len(block) / rate)
            if case == "reset" and not start:
                return subprocess.CompletedProcess(command, 56)
            return subprocess.CompletedProcess(command, 0 if start + len(block) == len(data) else 28)

        for case in ("steady", "reset", "unavailable", "all slow", "slow mirrors", "fast last",
                     "too slow", "late surge", "empty start", "fading"):
            elapsed = 0
            with (
                self.subTest(case=case),
                tempfile.TemporaryDirectory() as tmp,
                patch.object(fetch, "LOCK", {"fixture": item}),
                patch.object(fetch, "range_download", return_value=False),
                patch.object(fetch, "monotonic", lambda: elapsed),
                patch.object(fetch, "sleep", wait),
                patch.object(subprocess, "run", transfer),
            ):
                cache = Path(tmp)
                if case in ("all slow", "too slow", "empty start"):
                    with self.assertRaisesRegex(RuntimeError, "Unable to download verified"):
                        fetch.fetch(cache, "fixture")
                    self.assertFalse(any(p.is_file() for p in cache.rglob("*")))
                else:
                    self.assertEqual(fetch.fetch(cache, "fixture").read_bytes(), data)
                if case == "fast last":
                    self.assertLess(elapsed, 7 * 90)
                if case == "empty start":
                    self.assertLessEqual(elapsed, 6 * 90 + 120)
                self.assertLessEqual(elapsed, 4 * 2 * 90 + 120)

    def test_resume_the_largest_partial_after_trying_every_mirror(self):
        data = bytes(range(256)) * 4
        requests = []

        class Mirror(BaseHTTPRequestHandler):
            def do_HEAD(self):
                self.send_response(503)
                self.end_headers()

            def do_GET(self):
                start = int(self.headers.get("Range", "bytes=0-")[6:-1])
                requests.append((self.path, start))
                self.send_response(206 if start else 200)
                if start:
                    self.send_header("Content-Range", f"bytes {start}-{len(data)-1}/{len(data)}")
                self.send_header("Content-Length", str(len(data) - start))
                self.end_headers()
                # Real curl returns 18 on the first two interrupted responses.
                if start == 622:
                    self.wfile.write(tail)
                else:
                    count = 311 if self.path.endswith("/download") else 193
                    self.wfile.write(data[start:start + count])

            def log_message(self, *_args):
                pass

        first = "/fixture/download"
        others = [(f"/fixture?use_mirror={name}", start)
                  for name in ("gigenet", "ixpeering", "altushost-swe") for start in (0, 193)]
        for case, tail in [("complete", data[622:]), ("bad digest", b"x" * (len(data) - 622)),
                           ("still partial", data[622:-1])]:
            requests.clear()
            with self.subTest(case=case), self.mirrors(Mirror, data) as cache:
                if case == "complete":
                    dest = fetch.fetch(cache, "fixture")
                    self.assertEqual(dest.read_bytes(), data)
                    receipt = json.loads(dest.with_suffix(".receipt.json").read_text())
                    self.assertTrue(receipt["origin"].endswith("/fixture/download"))
                    self.assertEqual(fetch.fetch(cache, "fixture"), dest)
                else:
                    with self.assertRaisesRegex(RuntimeError, "Unable to download verified"):
                        fetch.fetch(cache, "fixture")
                    self.assertFalse(any(p.is_file() for p in cache.rglob("*")))
                self.assertEqual(requests, [(first, 0), (first, 311)] + others + [(first, 622)])

    def test_retry_can_resume_after_a_mirror_outage(self):
        data = bytes(range(100)) * 100
        item = {"file": "input", "path": "fixture", "bytes": len(data),
                "sha256": hashlib.sha256(data).hexdigest()}

        def wait(seconds):
            nonlocal elapsed
            elapsed += seconds

        def transfer(command, **_kwargs):
            if elapsed < 30:
                headers = Path(command[command.index("--dump-header") + 1])
                headers.write_bytes(b"HTTP/1.1 503 Service Unavailable\r\n\r\n")
                return subprocess.CompletedProcess(command, 22)
            path = Path(command[command.index("--output") + 1])
            budget = int(command[command.index("--max-time") + 1])
            if not path.exists():
                path.write_bytes(data[:prefix])
                wait(budget)
                return subprocess.CompletedProcess(command, 28)
            self.assertEqual(path.read_bytes(), data[:prefix])
            self.assertIn("--continue-at", command)
            self.assertLessEqual(elapsed + budget, 300)
            with path.open("ab") as out:
                out.write(tail[prefix:])
            return subprocess.CompletedProcess(command, 0)

        for prefix, tail in [(4150, data), (6900, data), (6900, bytes(len(data))), (1000, data)]:
            elapsed = 0
            with (
                self.subTest(prefix=prefix, corrupt=tail != data),
                tempfile.TemporaryDirectory() as tmp,
                patch.object(fetch, "LOCK", {"fixture": item}),
                patch.object(fetch, "range_download", return_value=False),
                patch.object(fetch, "monotonic", lambda: elapsed),
                patch.object(fetch, "sleep", wait),
                patch.object(subprocess, "run", transfer),
            ):
                cache = Path(tmp)
                if tail == data and prefix >= 4150:
                    self.assertEqual(fetch.fetch(cache, "fixture").read_bytes(), data)
                else:
                    with self.assertRaisesRegex(RuntimeError, "Unable to download verified"):
                        fetch.fetch(cache, "fixture")
                    self.assertFalse(any(p.is_file() for p in cache.rglob("*")))

    def test_single_stream_mirror_recovery(self):
        data = b"verified input"
        now = 0.0
        attempts = []

        def wait(seconds):
            nonlocal now
            now += seconds

        class Mirror(BaseHTTPRequestHandler):
            def do_HEAD(self):
                self.send_response(503)
                self.end_headers()

            def do_GET(self):
                nonlocal now
                index = len(attempts)
                attempts.append(now)
                if case == "slow and busy" and self.path.endswith("/download"):
                    start = int(self.headers.get("Range", "bytes=0-")[6:-1])
                    self.send_response(206 if start else 200)
                    if start:
                        self.send_header("Content-Range", f"bytes {start}-{len(data)-1}/{len(data)}")
                    self.send_header("Content-Length", str(len(data) - start))
                    self.end_headers()
                    self.wfile.write(data[start:start + 3])
                    return
                if case == "deadline" and index >= 4:
                    now += 45
                status, delay = replies[index] if index < len(replies) else (200, None)
                self.send_response(status)
                if delay is not None:
                    self.send_header("Retry-After", delay)
                self.end_headers()
                if status == 200:
                    self.wfile.write(body)

            def log_message(self, *_args):
                pass

        for case, replies, body, expected_requests in [
            ("outage", [(503, None)] * 4, data, 5),
            ("gateway timeout", [(504, None)] + [(404, None)] * 3, data, 5),
            ("wrong length", [(200, None)] * 4, data + b"!", 4),
            ("mixed", [(404, None), (503, "3600"), (429, "55"), (403, None)], data, 5),
            ("slow and busy", [(200, None), (206, None), (429, "55"), (404, None), (404, None)], data, 6),
            ("permanent", [(404, None)] * 4, data, 4),
            ("busy", [(503, "3600"), (503, "9" * 400), (503, "9" * 5000),
                      (503, "Sun, 06 Nov 2095 08:49:37 GMT")], data, 4),
            ("legacy dates", [(503, "Sun Nov  6 08:49:37 2095")] * 4, data, 4),
            ("deadline", [(503, None)] * 6, data, 6),
            ("bad digest", [(502, None)] * 4, data.upper(), 8),
            ("still down", [(503, None)] * 8, data, 8),
        ]:
            now = 0.0
            attempts.clear()
            with (
                self.subTest(case=case),
                self.mirrors(Mirror, data) as cache,
                patch.object(fetch, "sleep", wait, create=True),
                patch.object(fetch, "monotonic", lambda: now, create=True),
            ):
                if case in ("outage", "gateway timeout", "mixed", "slow and busy"):
                    dest = fetch.fetch(cache, "fixture")
                    self.assertEqual(dest.read_bytes(), data)
                    receipt = json.loads(dest.with_suffix(".receipt.json").read_text())
                    if case == "mixed":
                        self.assertEqual(urlsplit(receipt["origin"]).query, "use_mirror=ixpeering")
                        self.assertGreaterEqual(now, 55)
                    elif case == "slow and busy":
                        self.assertEqual(urlsplit(receipt["origin"]).query, "use_mirror=gigenet")
                        self.assertEqual(now, 55)
                    else:
                        self.assertGreater(now, 0)
                    self.assertEqual(fetch.fetch(cache, "fixture"), dest)
                else:
                    with self.assertRaisesRegex(RuntimeError, "Unable to download verified"):
                        fetch.fetch(cache, "fixture")
                    self.assertFalse(any(p.is_file() for p in cache.rglob("*")))
                self.assertEqual(len(attempts), expected_requests)
                self.assertTrue(all(when == 0 for when in attempts[:4]))


if __name__ == "__main__":
    unittest.main()
