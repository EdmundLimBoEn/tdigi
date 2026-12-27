"""Windows packaging invariants, also runnable without a Windows SDK."""
import json
from pathlib import Path
import runpy
import tempfile
from unittest.mock import patch
import unittest

import soapy

ROOT = soapy.HERE.parents[1]


def validate(workflow, resources):
    job = workflow.split("\n  windows:\n", 1)[1].split("\n  appimage-build:", 1)[0]
    steps = ["python -B packaging/windows/soapy.py",
             "cargo build --locked -p tdigi-cli --release --features soapy",
             "Copy-Item target/release/tdigi.exe packaging/generated/windows/tdigi.exe",
             "cargo tauri build --ci --features soapy --bundles nsis --config ../../packaging/tauri-bundled-windows.json",
             "./packaging/windows/check-installed.ps1"]
    for step in steps:
        _, found, job = job.partition(step)
        if not found:
            raise ValueError(f"missing or out of order: {step}")
    for name, target in (("tdigi.exe", "tdigi.exe"), ("SoapySDR.dll", "soapy/bin/SoapySDR.dll"),
                         ("CLI-NOTICES.html", "CLI-NOTICES.html")):
        if resources.get("../../packaging/generated/windows/" + name) != target:
            raise ValueError(f"wrong install path for {name}")


class Packaging(unittest.TestCase):
    def test_smoke_removes_build_sdk_and_inherited_plugins(self):
        check = runpy.run_path(str(soapy.HERE / "check-soapy.py"))
        original = {"SYSTEMROOT": "Windows", "PATH": "build-sdk",
                    "SOAPY_SDR_ROOT": "sdk", "SOAPY_SDR_PLUGIN_PATH": "plugins"}
        with patch.dict("os.environ", original, clear=True):
            env = check["isolated_env"]()
        self.assertEqual(env, {"SYSTEMROOT": "Windows", "PATH": str(Path("Windows/System32"))})

    def test_unverified_archive_never_extracted(self):
        with tempfile.TemporaryDirectory() as tmp:
            archive = Path(tmp) / "source.tar.gz"
            archive.write_bytes(b"corrupted archive")
            with self.assertRaisesRegex(ValueError, "SHA-256"):
                soapy.unpack(archive, Path(tmp))

    def test_only_runtime_and_notice_are_staged(self):
        with tempfile.TemporaryDirectory() as tmp:
            sdk = Path(tmp)
            dest = sdk / "stage"
            (dest / "licenses").mkdir(parents=True)
            (sdk / "bin").mkdir()
            for name in ["SoapySDR.dll", "fixtureSupport.dll", "sdrplay_api.dll", "Icom.dll"]:
                (sdk / "bin" / name).write_bytes(name.encode())
            (sdk / "LICENSE_1_0.txt").write_text("test licence")
            soapy.stage(sdk, sdk, dest)
            self.assertEqual(list(dest.rglob("*.dll")), [dest / "SoapySDR.dll"])
            self.assertEqual((dest / "SoapySDR.dll").read_bytes(), b"SoapySDR.dll")
            self.assertEqual((dest / "licenses/SoapySDR.txt").read_text(), "test licence")
            self.assertIn(soapy.DIGEST, (dest / "THIRD-PARTY-NOTICES.md").read_text())

    def test_workflow_and_installer_agree_with_loader(self):
        workflow = (ROOT / ".github/workflows/desktop.yml").read_text()
        resources = json.loads((ROOT / "packaging/tauri-bundled-windows.json").read_text())["bundle"]["resources"]
        validate(workflow, resources)
        with self.assertRaisesRegex(ValueError, "cargo tauri"):
            validate(workflow.replace("--features soapy --bundles nsis", "--bundles nsis"), resources)
        with self.assertRaisesRegex(ValueError, "SoapySDR.dll"):
            validate(workflow, {**resources, "../../packaging/generated/windows/SoapySDR.dll": "bin/SoapySDR.dll"})


if __name__ == "__main__":
    unittest.main()
