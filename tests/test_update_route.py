import runpy
import unittest
from pathlib import Path
from urllib.parse import quote

ROOT = Path(__file__).resolve().parents[1]


class UpdateRoute(unittest.TestCase):
    def test_download_names(self):
        publish = runpy.run_path(str(ROOT / "scripts/publish-group.py"))
        client = (ROOT / "collector/src/update.rs").read_text()
        self.assertEqual(publish["LEGACY_NAME"], "AmadeusCollector.exe")
        self.assertEqual(publish["NAME"], "Amadeus Link.exe")
        self.assertIn("{root}/" + quote(publish["NAME"]), client)
        self.assertNotIn("{root}/" + publish["LEGACY_NAME"], client)
