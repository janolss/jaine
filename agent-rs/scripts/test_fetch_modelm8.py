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

    def manifest(self):
        return {
            "name": "modelM8",
            "version": self.lock["version"],
            "build": self.lock["releaseTag"],
            "target": self.lock["target"],
            "mcp": {"transports": ["stdio", "http"]},
            "compatibility": {
                "jaine": "=" + fetch_modelm8.agent_version(),
                "jaineRevision": "a" * 40,
            },
        }

    def archive(self, manifest=True):
        data = io.BytesIO()
        with tarfile.open(fileobj=data, mode="w:gz") as archive:
            content = b"#!/bin/sh\nexit 0\n"
            entry = tarfile.TarInfo("modelm8/bin/modelm8")
            entry.mode = 0o755
            entry.size = len(content)
            archive.addfile(entry, io.BytesIO(content))
            if manifest is not None:
                if manifest is True:
                    manifest = self.manifest()
                content = manifest if isinstance(manifest, bytes) else json.dumps(manifest).encode()
                entry = tarfile.TarInfo("modelm8/manifest.json")
                entry.size = len(content)
                archive.addfile(entry, io.BytesIO(content))
        return data.getvalue()

    def fetch_archive(self, data):
        self.lock["sha256"] = hashlib.sha256(data).hexdigest()
        with mock.patch("fetch_modelm8.urllib.request.urlopen", return_value=io.BytesIO(data)):
            return fetch_modelm8.fetch(self.lock, self.destination)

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

    def test_rejects_missing_or_invalid_manifest(self):
        for manifest in (None, b"not json", []):
            with self.subTest(manifest=manifest):
                with self.assertRaisesRegex(ValueError, "manifest"):
                    self.fetch_archive(self.archive(manifest))
                self.assertFalse(self.destination.exists())

    def test_rejects_incompatible_manifest_fields(self):
        for field, value in (
            ("name", "other"),
            ("version", "9.0.0"),
            ("build", "v9.0.0"),
            ("target", "linux-arm64"),
            ("mcp", {"transports": ["http"]}),
        ):
            with self.subTest(field=field):
                manifest = self.manifest()
                manifest[field] = value
                with self.assertRaisesRegex(ValueError, "manifest"):
                    self.fetch_archive(self.archive(manifest))
                self.assertFalse(self.destination.exists())

    def test_rejects_missing_manifest_field(self):
        manifest = self.manifest()
        del manifest["target"]
        with self.assertRaisesRegex(ValueError, "manifest target"):
            self.fetch_archive(self.archive(manifest))
        self.assertFalse(self.destination.exists())

    def test_rejects_inconsistent_release_metadata(self):
        self.lock["asset"] = "../other.tar.gz"
        path = Path(self.temp.name) / "lock.json"
        path.write_text(json.dumps(self.lock), encoding="utf-8")
        with self.assertRaisesRegex(ValueError, "release metadata"):
            fetch_modelm8.load_lock(path)

    def test_linux_lock_requires_complete_verified_metadata(self):
        path = Path(self.temp.name) / "lock.json"
        original = json.loads(fetch_modelm8.LOCK_PATH.read_text())
        legacy = dict(original)
        del legacy["platforms"]
        path.write_text(json.dumps(legacy))
        self.assertEqual(fetch_modelm8.load_lock(path), self.lock)
        with self.assertRaisesRegex(ValueError, "No verified.*linux-x64"):
            fetch_modelm8.load_lock(path, "linux-x64")
        original["platforms"] = {"linux-x64": None}
        path.write_text(json.dumps(original))
        with self.assertRaisesRegex(ValueError, "No verified.*linux-x64"):
            fetch_modelm8.load_lock(path, "linux-x64")
        asset = "modelm8-{}-linux-x64.tar.gz".format(original["version"])
        for entry in ({}, {"asset": asset, "sha256": "bad"},
                      {"asset": "../" + asset, "sha256": "a" * 64}):
            original["platforms"] = {"linux-x64": entry}
            path.write_text(json.dumps(original))
            with self.subTest(entry=entry), self.assertRaisesRegex(ValueError, "release metadata"):
                fetch_modelm8.load_lock(path, "linux-x64")

    def test_linux_synthetic_archive_has_same_guarantees(self):
        path = Path(self.temp.name) / "lock.json"
        original = json.loads(fetch_modelm8.LOCK_PATH.read_text())
        original["platforms"] = {"linux-x64": {
            "asset": "modelm8-{}-linux-x64.tar.gz".format(original["version"]), "sha256": "a" * 64}}
        path.write_text(json.dumps(original))
        self.lock = fetch_modelm8.load_lock(path, "linux-x64")
        self.assertEqual(fetch_modelm8.load_lock(path)["target"], "macos-arm64")
        manifest = self.manifest()
        manifest["compatibility"]["jaine"] = "=9.0.0"
        manifest["compatibility"]["additionalJaine"] = [{
            "jaine": "=" + fetch_modelm8.agent_version(), "jaineRevision": "b" * 40}]
        self.assertTrue(self.fetch_archive(self.archive(manifest)).is_file())
        self.destination.rename(Path(self.temp.name) / "saved")
        for field, value in (("target", "macos-arm64"), ("mcp", {"transports": ["http"]}),
                             ("compatibility", {"jaine": "=9.0.0", "jaineRevision": "a" * 40}),
                             ("compatibility", {"jaine": ">=0.3.1", "jaineRevision": "a" * 40}),
                             ("compatibility", {"jaine": "=" + fetch_modelm8.agent_version(),
                                                "jaineRevision": "bad"}),
                             ("compatibility", {"jaine": "=" + fetch_modelm8.agent_version(),
                                                "jaineRevision": "a" * 40,
                                                "additionalJaine": [{"jaine": "=1.2.3",
                                                                     "jaineRevision": "bad"}]})):
            invalid = dict(manifest)
            invalid[field] = value
            with self.subTest(field=field, value=value), self.assertRaisesRegex(ValueError, "manifest"):
                self.fetch_archive(self.archive(invalid))
            self.assertFalse(self.destination.exists())
        with mock.patch("fetch_modelm8.urllib.request.urlopen", return_value=io.BytesIO(self.archive())):
            self.lock["sha256"] = "0" * 64
            with mock.patch("fetch_modelm8.subprocess.run") as extract:
                with self.assertRaisesRegex(ValueError, "SHA-256"):
                    fetch_modelm8.fetch(self.lock, self.destination)
                extract.assert_not_called()
        self.assertFalse(self.destination.exists())

    def test_does_not_replace_existing_destination(self):
        self.destination.mkdir()
        with mock.patch("fetch_modelm8.urllib.request.urlopen") as download:
            with self.assertRaises(FileExistsError):
                fetch_modelm8.fetch(self.lock, self.destination)
            download.assert_not_called()


if __name__ == "__main__":
    unittest.main()
