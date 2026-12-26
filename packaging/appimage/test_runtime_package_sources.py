"""Offline tests for the Alpine runtime source pack."""
from http.client import IncompleteRead
import io
import json
import os
from pathlib import Path
import runpy
import subprocess
import sys
import tempfile
import unittest
from unittest.mock import call, patch
from urllib.error import HTTPError, URLError

SCRIPT = Path(__file__).with_name("runtime-package-sources.py")
PACKAGES = {"musl-dev": "musl", "zstd-static": "zstd", "zlib-static": "zlib", "gcc": "gcc"}
INSTALLED = "\n\n".join(f"P:{pkg}\no:{origin}\nc:abc123\nV:1" for pkg, origin in PACKAGES.items())
RAW = "https://raw.githubusercontent.com/alpinelinux/aports/abc123/main/musl/APKBUILD"
BODY = b"pkgname=musl\n"


def response(data, status=200):
    reply = io.BytesIO(data)
    reply.status = status
    return reply


def metadata():
    return response(json.dumps([{"type": "file", "name": "APKBUILD",
                                 "download_url": RAW, "size": len(BODY)}]).encode())


def unavailable():
    return HTTPError(RAW, 503, "Backend.max_conn reached", {}, None)


class RuntimeSourcesTest(unittest.TestCase):
    def setUp(self):
        self.out = Path(self.enterContext(tempfile.TemporaryDirectory())) / "source"
        self.urlopen = self.enterContext(patch("urllib.request.urlopen"))
        self.sleep = self.enterContext(patch("time.sleep"))
        self.abuild = self.enterContext(patch("subprocess.run"))

    def fetch(self, *responses):
        self.urlopen.side_effect = responses
        with (
            patch.object(Path, "read_text", return_value=INSTALLED),
            patch.dict(os.environ, {"GITHUB_TOKEN": "fixture"}),
            patch.object(sys, "argv", [str(SCRIPT), str(self.out)]),
        ):
            runpy.run_path(str(SCRIPT), run_name="__main__")

    def test_raw_503_retries_only_that_file(self):
        rest = [reply for _ in range(3) for reply in (metadata(), response(BODY))]
        self.fetch(metadata(), unavailable(), response(BODY), *rest)
        self.sleep.assert_called_once_with(1)
        self.assertEqual(self.urlopen.call_args_list[1:3], [call(RAW, timeout=60)] * 2)
        self.assertEqual((self.out / "musl/APKBUILD").read_bytes(), BODY)
        index = json.loads((self.out / "package-index.json").read_text())
        self.assertEqual({pkg: entry["aports_commit"] for pkg, entry in index.items()},
                         dict.fromkeys(PACKAGES, "abc123"))
        self.assertEqual([c.args[0] for c in self.abuild.call_args_list],
                         [["abuild", "-F", "fetch"], ["abuild", "-F", "verify"]] * 4)
        for invocation in self.abuild.call_args_list:
            self.assertTrue(invocation.kwargs["check"])
            self.assertNotIn("GITHUB_TOKEN", invocation.kwargs["env"])

    def test_metadata_retries_keep_pin_and_api_only_auth(self):
        self.fetch_failure(HTTPError, URLError(TimeoutError()), IncompleteRead(b"["),
                           metadata(), HTTPError(RAW, 404, "missing", {}, None))
        self.assertEqual(self.sleep.call_args_list, [call(1), call(2)])
        for invocation in self.urlopen.call_args_list[:3]:
            request = invocation.args[0]
            self.assertEqual(request.full_url,
                             "https://api.github.com/repos/alpinelinux/aports/contents/main/musl?ref=abc123")
            self.assertEqual(request.get_header("Authorization"), "Bearer fixture")
            self.assertNotIn("Authorization", request.headers)
        self.assertEqual(self.urlopen.call_args, call(RAW, timeout=60))
        self.abuild.assert_not_called()

    def fetch_failure(self, error, *responses):
        with self.assertRaises(error):
            self.fetch(*responses)
        self.assertEqual(list(self.out.parent.iterdir()), [])

    def test_api_throttling_retries_but_invalid_json_is_fatal(self):
        self.fetch_failure(json.JSONDecodeError, HTTPError("api", 429, "throttled", {}, None),
                           response(b"invalid"))
        self.sleep.assert_called_once_with(1)
        self.abuild.assert_not_called()

    def test_retry_limit_discards_even_previously_verified_recipes(self):
        self.fetch_failure(HTTPError, metadata(), response(BODY), metadata(),
                           *(unavailable() for _ in range(4)))
        self.assertEqual(self.sleep.call_args_list, [call(1), call(2), call(4)])
        self.assertEqual(self.abuild.call_count, 2)

    def test_partial_recipes_never_reach_abuild(self):
        self.fetch_failure(IncompleteRead, metadata(), response(BODY, 206),
                           response(BODY[:3]), ConnectionResetError(), IncompleteRead(b"x"))
        self.assertEqual(self.sleep.call_count, 3)
        self.abuild.assert_not_called()

    def test_rebuilt_archives_exclude_abuild_working_links(self):
        archive_tree = runpy.run_path(str(SCRIPT.parents[1] / "reproducible_tar.py"))["archive_tree"]

        def link_sources(command, *, cwd, env, **kwargs):
            # abuild fetch links both local patches and downloaded sources by absolute path.
            work = Path(env.get("srcdir", cwd / "src"))
            source = Path(env["SRCDEST"]) / "source.tar.gz"
            if command[-1] == "fetch":
                source.write_bytes(b"upstream")
                work.mkdir(exist_ok=True)
                (work / source.name).symlink_to(source)
                (work / "APKBUILD").symlink_to(cwd / "APKBUILD")
            else:
                self.assertEqual((work / source.name).read_bytes(), b"upstream")
                self.assertEqual((work / "APKBUILD").read_bytes(), BODY)

        self.abuild.side_effect = link_sources
        archives = []
        for build in ("first", "second"):
            self.out = self.out.parent / build
            self.fetch(*(r for _ in PACKAGES for r in (metadata(), response(BODY))))
            for origin in PACKAGES.values():
                recipe = self.out / origin
                self.assertEqual((recipe / "APKBUILD").read_bytes(), BODY)
                self.assertEqual((recipe / "distfiles/source.tar.gz").read_bytes(), b"upstream")
            archive = self.out.with_suffix(".tar.gz")
            with patch.dict(os.environ, {"SOURCE_DATE_EPOCH": "1700000000"}):
                archive_tree(archive, self.out, "source")
            archives.append(archive.read_bytes())
        self.assertEqual(archives[0], archives[1])
        self.assertFalse(any(path.is_symlink() for path in self.out.rglob("*")))

    def test_verification_failure_is_fatal(self):
        self.abuild.side_effect = [None, subprocess.CalledProcessError(1, "abuild")]
        self.fetch_failure(subprocess.CalledProcessError, metadata(), response(BODY))
        self.sleep.assert_not_called()

    def test_stale_output_is_left_untouched(self):
        stale = self.out / "musl"
        stale.mkdir(parents=True)
        with self.assertRaises(FileExistsError):
            self.fetch()
        self.assertTrue(stale.is_dir())
        self.urlopen.assert_not_called()


if __name__ == "__main__":
    unittest.main()
