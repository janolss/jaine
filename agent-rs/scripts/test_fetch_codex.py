import hashlib
import io
from pathlib import Path
import tarfile
import tempfile
import unittest
from unittest import mock

import fetch_codex


class FetchCodexTests(unittest.TestCase):
    def test_only_verified_archive_and_binary_are_published(self):
        data = io.BytesIO()
        with tarfile.open(fileobj=data, mode="w:gz") as archive:
            member = tarfile.TarInfo("codex-test")
            member.size = 3
            archive.addfile(member, io.BytesIO(b"cli"))
        blob = data.getvalue()
        target = ("test.tar.gz", hashlib.sha256(blob).hexdigest(), hashlib.sha256(b"cli").hexdigest(), "codex-test")
        licence = b"licence"
        with tempfile.TemporaryDirectory() as temp, \
                mock.patch.dict(fetch_codex.TARGETS, {"test": target}), \
                mock.patch.object(fetch_codex, "LICENSE_HASH", hashlib.sha256(licence).hexdigest()), \
                mock.patch("fetch_codex.urllib.request.urlopen", side_effect=[io.BytesIO(blob), io.BytesIO(licence)]):
            destination = Path(temp) / "codex"
            fetch_codex.fetch(destination, "test")
            self.assertEqual((destination / "bin/codex").read_bytes(), b"cli")
            self.assertEqual((destination / "LICENSE").read_bytes(), licence)

    def test_wrong_digest_does_not_publish(self):
        with tempfile.TemporaryDirectory() as temp, \
                mock.patch.dict(fetch_codex.TARGETS, {"test": ("x", "0" * 64, "0" * 64, None)}), \
                mock.patch("fetch_codex.urllib.request.urlopen", return_value=io.BytesIO(b"bad")):
            destination = Path(temp) / "codex"
            with self.assertRaisesRegex(ValueError, "SHA-256"):
                fetch_codex.fetch(destination, "test")
            self.assertFalse(destination.exists())

    def test_windows_package_contains_verified_sandbox_helper(self):
        cli, helper, licence = b"cli", b"sandbox helper", b"licence"
        digest = lambda value: hashlib.sha256(value).hexdigest()
        target = ("test.exe", digest(cli), digest(cli), None)
        helpers = {"runner.exe": ("runner.exe", digest(helper))}
        with tempfile.TemporaryDirectory() as temp, \
                mock.patch.dict(fetch_codex.TARGETS, {"windows-x64": target}), \
                mock.patch.dict(fetch_codex.WINDOWS_HELPERS, helpers, clear=True), \
                mock.patch.object(fetch_codex, "LICENSE_HASH", digest(licence)), \
                mock.patch("fetch_codex.urllib.request.urlopen", side_effect=[io.BytesIO(cli), io.BytesIO(helper), io.BytesIO(licence)]):
            destination = Path(temp) / "codex"
            fetch_codex.fetch(destination, "windows-x64")
            self.assertEqual((destination / "bin/codex.exe").read_bytes(), cli)
            self.assertEqual((destination / "codex-resources/runner.exe").read_bytes(), helper)
