import hashlib
import io
from pathlib import Path
import tarfile
import tempfile
import unittest
from unittest import mock

import fetch_copilot


def fixture_archive(name="copilot", payload=b"synthetic executable", kind=tarfile.REGTYPE):
    buffer = io.BytesIO()
    with tarfile.open(fileobj=buffer, mode="w:gz") as archive:
        entry = tarfile.TarInfo(name)
        entry.type = kind
        entry.size = len(payload) if kind == tarfile.REGTYPE else 0
        archive.addfile(entry, io.BytesIO(payload) if entry.size else None)
    return buffer.getvalue()


class FetchCopilotTests(unittest.TestCase):
    def test_verified_cli_and_license_are_published_together(self):
        data = fixture_archive()
        with tempfile.TemporaryDirectory() as temp, \
                mock.patch("fetch_copilot.ARCHIVE_SHA256", hashlib.sha256(data).hexdigest()), \
                mock.patch("fetch_copilot.CLI_SHA256", hashlib.sha256(b"synthetic executable").hexdigest()), \
                mock.patch("fetch_copilot.urllib.request.urlopen", return_value=io.BytesIO(data)):
            destination = Path(temp) / "copilot"
            fetch_copilot.fetch(destination)
            self.assertEqual((destination / "bin/copilot").read_bytes(), b"synthetic executable")
            self.assertEqual((destination / "bin/copilot").stat().st_mode & 0o777, 0o755)
            self.assertEqual((destination / "LICENSE.md").read_bytes(), fetch_copilot.LICENSE.read_bytes())

    def test_invalid_archive_or_cli_is_never_published(self):
        with tempfile.TemporaryDirectory() as temp:
            for name, kind, expected_cli in [
                ("../copilot", tarfile.REGTYPE, True),
                ("copilot", tarfile.SYMTYPE, True),
                ("copilot", tarfile.REGTYPE, False),
            ]:
                data = fixture_archive(name=name, kind=kind)
                destination = Path(temp) / "copilot"
                binary_hash = hashlib.sha256(b"synthetic executable").hexdigest() if expected_cli else "0" * 64
                with mock.patch("fetch_copilot.ARCHIVE_SHA256", hashlib.sha256(data).hexdigest()), \
                        mock.patch("fetch_copilot.CLI_SHA256", binary_hash), \
                        mock.patch("fetch_copilot.urllib.request.urlopen", return_value=io.BytesIO(data)):
                    with self.assertRaises(ValueError):
                        fetch_copilot.fetch(destination)
                self.assertFalse(destination.exists())
            data = fixture_archive()
            with mock.patch("fetch_copilot.urllib.request.urlopen", return_value=io.BytesIO(data)):
                with self.assertRaisesRegex(ValueError, "archive SHA-256"):
                    fetch_copilot.fetch(destination)
            self.assertFalse(destination.exists())
