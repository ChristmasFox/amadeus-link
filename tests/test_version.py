import shutil
import subprocess
import tempfile
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]


class ProductVersion(unittest.TestCase):
    def test_release_notes(self):
        subprocess.run(["bash", ROOT / "scripts/amadeus-version.sh", "check"], check=True)

    def test_release_body_starts_with_features(self):
        body = subprocess.check_output(["bash", ROOT / "scripts/amadeus-version.sh", "notes"], text=True)
        self.assertEqual(body.splitlines()[0], "✨ **新功能**")
        self.assertNotIn("# Amadeus", body)
        self.assertNotIn("<!--", body)

    def test_lab_carry_and_version_mismatch(self):
        with tempfile.TemporaryDirectory() as tmp:
            base = Path(tmp)
            script = base / "scripts/amadeus-version.sh"
            script.parent.mkdir()
            shutil.copyfile(ROOT / "scripts/amadeus-version.sh", script)
            for old, bump, expected in [
                ("0.1.8", "patch", "0.1.9"), ("0.1.9", "patch", "0.2.0"),
                ("1.9.12", "patch", "1.10.0"), ("1.9.2", "minor", "1.10.0"),
                ("1.10.1", "major", "2.0.0"),
            ]:
                (base / "VERSION").write_text(old)
                subprocess.run(["bash", script, "bump", bump], check=True, capture_output=True)
                self.assertEqual((base / "VERSION").read_text().strip(), expected)
            (base / "RELEASE_NOTES.md").write_text("<!-- Amadeus Link 1.9.0 -->\n错误版本")
            self.assertNotEqual(subprocess.run(["bash", script, "check"], capture_output=True).returncode, 0)

    def test_manifest_uses_installer_digest_and_rejects_source_revision(self):
        import hashlib
        import runpy
        validate = runpy.run_path(str(ROOT / "scripts/publish-group.py"))["validate_manifest"]
        data = b"MZfixture"
        header = bytes(64) + b"AmadeusCollector/windows-x64/group/v1\n0.2.0\n9"
        validate(header + hashlib.sha256(data).digest(), "0.2.0", data)
        for invalid in (bytes(20), bytes(32), hashlib.sha256(data + b"x").digest()):
            with self.assertRaises(ValueError):
                validate(header + invalid, "0.2.0", data)
