import shutil
import subprocess
import tempfile
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]


class ProductVersion(unittest.TestCase):
    def test_release_notes(self):
        subprocess.run(["bash", ROOT / "scripts/amadeus-version.sh", "check"], check=True)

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
            (base / "RELEASE_NOTES.md").write_text("# Amadeus Collector 1.9.0\n错误版本")
            self.assertNotEqual(subprocess.run(["bash", script, "check"], capture_output=True).returncode, 0)
