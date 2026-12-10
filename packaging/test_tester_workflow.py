import json
import subprocess
import tempfile
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
GUARD = ROOT / "packaging/check-tester-workflow.sh"
CONFIG = ROOT / "packaging/tester-config.py"


class TesterPackagingTests(unittest.TestCase):
    def test_workflow_guard_rejects_release_operations(self):
        subprocess.run(["bash", GUARD], cwd=ROOT, check=True)
        with tempfile.TemporaryDirectory() as tmp:
            workflow = Path(tmp) / "workflow.yml"
            for line in (
                "- uses: softprops/action-gh-release@v2",
                "- uses: actions/create-release@v1",
                "- uses: actions/upload-artifact@v4",
                "- run: gh release create v1",
                "- run: curl -X POST https://api.github.com/repos/a/b/releases",
                "- run: git tag v1",
                "- run: git push origin --tags",
                "- run: gh api graphql -f query=createRelease",
            ):
                workflow.write_text(line, encoding="utf-8")
                result = subprocess.run(["bash", GUARD, workflow], capture_output=True)
                self.assertNotEqual(result.returncode, 0, line)

    def test_version_config_preserves_bundle_and_rejects_invalid_versions(self):
        with tempfile.TemporaryDirectory() as tmp:
            out = Path(tmp) / "config.json"
            source = ROOT / "packaging/tauri-appimage.json"
            subprocess.run(["python3", CONFIG, source, "0.1.0-a1b2c3d-tester", out], check=True)
            result = json.loads(out.read_text())
            self.assertEqual(result["version"], "0.1.0-a1b2c3d-tester")
            self.assertEqual(result["bundle"], json.loads(source.read_text())["bundle"])
            for version in ("0.1.0-tester", "0.1.0-abcdefg-tester", "0.1.0-abcdef0", "0.1.0-abcdef0-tester\n"):
                result = subprocess.run(["python3", CONFIG, source, version, out], capture_output=True)
                self.assertNotEqual(result.returncode, 0, version)


if __name__ == "__main__":
    unittest.main()
