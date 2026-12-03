import copy
import hashlib
import io
from pathlib import Path
import tarfile
import tempfile
import os
import unittest
from unittest import mock
import zipfile

import fetch_copilot
import platforms


def fixture_archive(name="copilot", payload=b"synthetic executable", kind=tarfile.REGTYPE):
    buffer = io.BytesIO()
    with tarfile.open(fileobj=buffer, mode="w:gz") as archive:
        entry = tarfile.TarInfo(name)
        entry.type = kind
        entry.size = len(payload) if kind == tarfile.REGTYPE else 0
        archive.addfile(entry, io.BytesIO(payload) if entry.size else None)
    return buffer.getvalue()


def fixture_zip(members=(("copilot.exe", b"synthetic executable"),)):
    buffer = io.BytesIO()
    with zipfile.ZipFile(buffer, "w") as archive:
        for name, payload in members:
            archive.writestr(name, payload)
    return buffer.getvalue()


def patched_targets(target, data, cli_hash):
    table = copy.deepcopy(platforms.TARGETS)
    table[target]["copilot_archive_sha256"] = hashlib.sha256(data).hexdigest()
    table[target]["copilot_cli_sha256"] = cli_hash
    return mock.patch.dict("fetch_copilot.platforms.TARGETS", table, clear=True)


def serve(data):
    return mock.patch("fetch_copilot.urllib.request.urlopen", return_value=io.BytesIO(data))


GOOD = hashlib.sha256(b"synthetic executable").hexdigest()


class FetchCopilotTests(unittest.TestCase):
    def test_verified_cli_and_license_are_published_together(self):
        data = fixture_archive()
        with tempfile.TemporaryDirectory() as temp, \
                patched_targets("macos-arm64", data, GOOD), serve(data):
            destination = Path(temp) / "copilot"
            fetch_copilot.fetch(destination)
            self.assertEqual((destination / "bin/copilot").read_bytes(), b"synthetic executable")
            if os.name != "nt":
                self.assertEqual((destination / "bin/copilot").stat().st_mode & 0o777, 0o755)
            self.assertEqual((destination / "LICENSE.md").read_bytes(), fetch_copilot.LICENSE.read_bytes())

    def test_a_zip_target_publishes_copilot_exe(self):
        data = fixture_zip()
        with tempfile.TemporaryDirectory() as temp, \
                patched_targets("windows-x64", data, GOOD), serve(data) as urlopen, \
                mock.patch("fetch_copilot.platform.system", return_value="Windows"):
            destination = Path(temp) / "copilot"
            fetch_copilot.fetch(destination, "windows-x64")
            self.assertEqual((destination / "bin/copilot.exe").read_bytes(), b"synthetic executable")
            self.assertEqual((destination / "LICENSE.md").read_bytes(), fetch_copilot.LICENSE.read_bytes())
            self.assertTrue(urlopen.call_args[0][0].endswith("/copilot-win32-x64.zip"))

    def test_invalid_archive_or_cli_is_never_published(self):
        with tempfile.TemporaryDirectory() as temp:
            for name, kind, expected_cli in [
                ("../copilot", tarfile.REGTYPE, True),
                ("copilot", tarfile.SYMTYPE, True),
                ("copilot", tarfile.REGTYPE, False),
            ]:
                data = fixture_archive(name=name, kind=kind)
                destination = Path(temp) / "copilot"
                binary_hash = GOOD if expected_cli else "0" * 64
                with patched_targets("macos-arm64", data, binary_hash), serve(data):
                    with self.assertRaises(ValueError):
                        fetch_copilot.fetch(destination)
                self.assertFalse(destination.exists())
            data = fixture_archive()
            with serve(data):
                with self.assertRaisesRegex(ValueError, "archive SHA-256"):
                    fetch_copilot.fetch(destination)
            self.assertFalse(destination.exists())

    def test_invalid_zip_is_never_published(self):
        cases = [
            (fixture_zip((("other.exe", b"synthetic executable"),)), GOOD),
            (fixture_zip((("copilot.exe", b"synthetic executable"), ("x.txt", b"x"))), GOOD),
            (fixture_zip((("../copilot.exe", b"synthetic executable"),)), GOOD),
            (fixture_zip((("copilot.exe/", b""),)), GOOD),
            (fixture_zip(), "0" * 64),
        ]
        with tempfile.TemporaryDirectory() as temp:
            destination = Path(temp) / "copilot"
            for data, binary_hash in cases:
                with patched_targets("windows-x64", data, binary_hash), serve(data):
                    with self.assertRaises(ValueError):
                        fetch_copilot.fetch(destination, "windows-x64")
                self.assertFalse(destination.exists())

    def test_targets_without_verified_hashes_are_refused(self):
        with tempfile.TemporaryDirectory() as temp:
            for target in ("macos-x64", "linux-x64", "nonsense"):
                with self.assertRaises(ValueError):
                    fetch_copilot.fetch(Path(temp) / "copilot", target)

    def test_the_default_target_follows_the_host(self):
        with mock.patch("fetch_copilot.platform.system", return_value="Windows"), \
                mock.patch("fetch_copilot.platform.machine", return_value="AMD64"):
            self.assertEqual(fetch_copilot.default_target(), "windows-x64")
