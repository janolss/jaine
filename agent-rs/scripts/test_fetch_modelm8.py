import hashlib
import io
import json
from pathlib import Path
import tarfile
import tempfile
import unittest
from unittest import mock

import fetch_modelm8


class FetchModelM8Tests(unittest.TestCase):
    def setUp(self):
        self.lock = fetch_modelm8.load_lock(fetch_modelm8.LOCK_PATH)
        self.temp = tempfile.TemporaryDirectory()
        self.addCleanup(self.temp.cleanup)
        self.destination = Path(self.temp.name) / "modelm8"

    def archive(self):
        data = io.BytesIO()
        with tarfile.open(fileobj=data, mode="w:gz") as archive:
            content = b"#!/bin/sh\nexit 0\n"
            entry = tarfile.TarInfo("modelm8/bin/modelm8")
            entry.mode = 0o755
            entry.size = len(content)
            archive.addfile(entry, io.BytesIO(content))
        return data.getvalue()

    def test_fetch_verifies_and_extracts_package(self):
        data = self.archive()
        self.lock["sha256"] = hashlib.sha256(data).hexdigest()
        with mock.patch("fetch_modelm8.urllib.request.urlopen", return_value=io.BytesIO(data)) as download:
            launcher = fetch_modelm8.fetch(self.lock, self.destination)
        self.assertTrue(launcher.is_file())
        self.assertTrue(download.call_args.args[0].endswith(
            "/{}/{}".format(self.lock["releaseTag"], self.lock["asset"])
        ))

    def test_checksum_mismatch_never_extracts(self):
        with mock.patch("fetch_modelm8.urllib.request.urlopen", return_value=io.BytesIO(self.archive())):
            with mock.patch("fetch_modelm8.subprocess.run") as extract:
                with self.assertRaisesRegex(ValueError, "SHA-256"):
                    fetch_modelm8.fetch(self.lock, self.destination)
                extract.assert_not_called()
        self.assertFalse(self.destination.exists())

    def test_rejects_inconsistent_release_metadata(self):
        self.lock["asset"] = "../other.tar.gz"
        path = Path(self.temp.name) / "lock.json"
        path.write_text(json.dumps(self.lock), encoding="utf-8")
        with self.assertRaisesRegex(ValueError, "release metadata"):
            fetch_modelm8.load_lock(path)

    def test_does_not_replace_existing_destination(self):
        self.destination.mkdir()
        with mock.patch("fetch_modelm8.urllib.request.urlopen") as download:
            with self.assertRaises(FileExistsError):
                fetch_modelm8.fetch(self.lock, self.destination)
            download.assert_not_called()


if __name__ == "__main__":
    unittest.main()
