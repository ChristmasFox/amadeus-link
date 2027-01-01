import contextlib
import io
import runpy
import shlex
import unittest
from pathlib import Path
from unittest.mock import patch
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

    def test_upload_once_and_verify_both_names_before_publishing_signature(self):
        publish = runpy.run_path(str(ROOT / "scripts/publish-group.py"))
        files = [(publish["NAME"], b"MZfixture"), (publish["LEGACY_NAME"], b"MZfixture"),
                 ("release.bin", b"signed")]
        for mismatch in (None, 0, 1, 2):
            with self.subTest(mismatch=mismatch), patch("subprocess.run") as send, \
                    patch("urllib.request.urlopen") as get, contextlib.redirect_stdout(io.StringIO()):
                def download(url, timeout):
                    i = get.call_count - 1
                    name, data = files[i]
                    self.assertTrue(url.endswith("/" + quote(name)))
                    self.assertEqual(send.call_count, i + 1)
                    self.assertEqual(shlex.split(send.call_args.args[0][-1])[-1], name)
                    self.assertEqual(send.call_args.kwargs["input"], b"" if i == 1 else data)
                    stream = io.BytesIO(data + b"!" if i == mismatch else data)
                    stream.geturl = lambda: url
                    return stream

                get.side_effect = download
                with self.assertRaises(SystemExit) if mismatch is not None else contextlib.nullcontext():
                    publish["publish_files"]("fixture", b"MZfixture", b"signed")
                self.assertEqual(send.call_count, 3 if mismatch is None else mismatch + 1)
