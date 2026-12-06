import hashlib
import io
import json
import os
from pathlib import Path
import tarfile
import tempfile
import unittest
import warnings
import zipfile
from unittest import mock

import fetch_modelm8
import platforms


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
            with mock.patch("fetch_modelm8.extract_archive") as extract:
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
            with mock.patch("fetch_modelm8.extract_archive") as extract:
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

    # --- Windows and archive-safety cases ---

    def windows_lock(self, suffix="zip"):
        path = Path(self.temp.name) / "wlock.json"
        original = json.loads(fetch_modelm8.LOCK_PATH.read_text())
        original["platforms"] = {"windows-x64": {
            "asset": "modelm8-{}-windows-x64.{}".format(original["version"], suffix), "sha256": "a" * 64}}
        path.write_text(json.dumps(original))
        return fetch_modelm8.load_lock(path, "windows-x64")

    def windows_manifest(self, **extra):
        manifest = self.manifest()
        manifest["target"] = "windows-x64"
        manifest.update(extra)
        return manifest

    def zip_archive(self, members=None, manifest=None, infos=()):
        if members is None:
            members = {"modelm8/bin/modelm8.cmd": b"@echo off\r\n", "modelm8/runtime/node.exe": b"MZ",
                       "modelm8/manifest.json": json.dumps(manifest or self.windows_manifest()).encode()}
        data = io.BytesIO()
        with zipfile.ZipFile(data, "w") as archive:
            for name, content in members.items() if isinstance(members, dict) else members:
                archive.writestr(name, content)
            for info in infos:
                archive.writestr(info, b"target")
        return data.getvalue()

    def tar_archive(self, members, mode=0o644, extra=()):
        data = io.BytesIO()
        with tarfile.open(fileobj=data, mode="w:gz") as archive:
            for name, content in members:
                entry = tarfile.TarInfo(name)
                entry.mode = mode
                entry.size = len(content)
                archive.addfile(entry, io.BytesIO(content))
            for entry in extra:
                archive.addfile(entry)
        return data.getvalue()

    def test_windows_zip_package_is_fetched(self):
        self.lock = self.windows_lock()
        launcher = self.fetch_archive(self.zip_archive())
        self.assertEqual(launcher, self.destination / "bin" / "modelm8.cmd")
        self.assertTrue((self.destination / "runtime" / "node.exe").is_file())

    def test_windows_asset_must_be_zip_and_other_targets_load(self):
        with self.assertRaisesRegex(ValueError, "release metadata"):
            self.windows_lock("tar.gz")
        path = Path(self.temp.name) / "lock.json"
        original = json.loads(fetch_modelm8.LOCK_PATH.read_text())
        v = original["version"]
        original["platforms"] = {
            "windows-arm64": {"asset": "modelm8-{}-windows-arm64.zip".format(v), "sha256": "b" * 64},
            "macos-x64": {"asset": "modelm8-{}-macos-x64.tar.gz".format(v), "sha256": "c" * 64}}
        path.write_text(json.dumps(original))
        self.assertEqual(fetch_modelm8.load_lock(path, "macos-x64")["target"], "macos-x64")
        self.assertTrue(fetch_modelm8.load_lock(path, "windows-arm64")["asset"].endswith(".zip"))
        with self.assertRaisesRegex(ValueError, "No verified.*windows-x64"):
            fetch_modelm8.load_lock(path, "windows-x64")
        original["platforms"]["freebsd-x64"] = original["platforms"]["macos-x64"]
        path.write_text(json.dumps(original))
        with self.assertRaisesRegex(ValueError, "platforms"):
            fetch_modelm8.load_lock(path)

    def test_current_lock_has_verified_windows_release(self):
        lock = fetch_modelm8.load_lock(fetch_modelm8.LOCK_PATH, "windows-x64")
        self.assertEqual(lock["version"], "3.0.0")
        self.assertEqual(lock["asset"], "modelm8-3.0.0-windows-x64.zip")

    def test_windows_package_requires_cmd_and_node_exe(self):
        self.lock = self.windows_lock()
        manifest = json.dumps(self.windows_manifest()).encode()
        for members in ({"modelm8/runtime/node.exe": b"x", "modelm8/manifest.json": manifest},
                        {"modelm8/bin/modelm8.cmd": b"x", "modelm8/manifest.json": manifest}):
            with self.subTest(members=sorted(members)), self.assertRaisesRegex(ValueError, "launcher"):
                self.fetch_archive(self.zip_archive(members))
            self.assertFalse(self.destination.exists())

    @unittest.skipIf(os.name == "nt", "execute bits do not exist on Windows")
    def test_posix_launcher_must_be_executable(self):
        manifest = json.dumps(self.manifest()).encode()
        data = self.tar_archive([("modelm8/bin/modelm8", b"x"), ("modelm8/manifest.json", manifest)])
        with self.assertRaisesRegex(ValueError, "executable launcher"):
            self.fetch_archive(data)
        self.assertFalse(self.destination.exists())

    def test_unsafe_zip_members_are_rejected(self):
        self.lock = self.windows_lock()
        good = [("modelm8/manifest.json", b"{}")]
        cases = {
            "absolute": good + [("/etc/passwd", b"x")],
            "dotdot": good + [("modelm8/../evil", b"x")],
            "backslash": good + [("modelm8\\..\\evil", b"x")],
            "drive": good + [("C:/evil", b"x")],
            "outside": good + [("other/file", b"x")],
            "duplicate": good + [("modelm8/a", b"x"), ("modelm8/a", b"y")],
            "case duplicate": good + [("modelm8/a", b"x"), ("modelm8/A", b"y")],
        }
        for label, members in cases.items():
            with self.subTest(label), self.assertRaisesRegex(ValueError, "archive"):
                with warnings.catch_warnings():
                    warnings.simplefilter("ignore")
                    self.fetch_archive(self.zip_archive(members))
            self.assertFalse(self.destination.exists())
        link = zipfile.ZipInfo("modelm8/bin/link")
        link.create_system = 3
        link.external_attr = 0o120777 << 16
        with self.assertRaisesRegex(ValueError, "Unsafe member type"):
            self.fetch_archive(self.zip_archive([], infos=[link]))

    def test_unsafe_tar_members_are_rejected(self):
        def special(kind):
            entry = tarfile.TarInfo("modelm8/bin/x")
            entry.type = kind
            entry.linkname = "/etc/passwd"
            return entry
        good = [("modelm8/manifest.json", b"{}")]
        cases = {
            "absolute": (good + [("/etc/passwd", b"x")], ()),
            "dotdot": (good + [("modelm8/../evil", b"x")], ()),
            "outside": (good + [("evil", b"x")], ()),
            "duplicate": (good + [("modelm8/a", b"x"), ("modelm8/a", b"y")], ()),
            "symlink": (good, [special(tarfile.SYMTYPE)]),
            "hardlink": (good, [special(tarfile.LNKTYPE)]),
            "fifo": (good, [special(tarfile.FIFOTYPE)]),
            "device": (good, [special(tarfile.CHRTYPE)]),
        }
        for label, (members, extra) in cases.items():
            with self.subTest(label), self.assertRaisesRegex(ValueError, "archive"):
                self.fetch_archive(self.tar_archive(members, extra=extra))
            self.assertFalse(self.destination.exists())

    @unittest.skipIf(os.name == "nt", "symbolic links in packages are POSIX only")
    def test_relative_links_inside_the_package_are_kept(self):
        with tempfile.TemporaryDirectory() as temp:
            root = Path(temp)
            unpacker = fetch_modelm8._Unpacker(root)
            unpacker.add("modelm8/app/node_modules/dotenv/bin/dotenv.js", False, True, 1, lambda: io.BytesIO(b"x"))
            unpacker.add_symlink("modelm8/app/node_modules/.bin/dotenv", "../dotenv/bin/dotenv.js")
            unpacker.finish()
            link = root / "modelm8/app/node_modules/.bin/dotenv"
            self.assertTrue(link.is_symlink())
            self.assertEqual(link.read_bytes(), b"x")
            for name, target in (("modelm8/a/l", "../../x"), ("modelm8/a/m", "/etc/passwd"), ("modelm8/a/n", "..")):
                with self.subTest(target), self.assertRaisesRegex(ValueError, "Unsafe link"):
                    fetch_modelm8._Unpacker(root).add_symlink(name, target)

    def test_size_limit_is_enforced(self):
        manifest = json.dumps(self.manifest()).encode()
        data = self.tar_archive([("modelm8/bin/modelm8", b"x" * 100), ("modelm8/manifest.json", manifest)],
                                mode=0o755)
        with mock.patch.object(fetch_modelm8, "MAX_UNPACKED_BYTES", 50):
            with self.assertRaisesRegex(ValueError, "size limit"):
                self.fetch_archive(data)
        self.assertFalse(self.destination.exists())
        self.lock = self.windows_lock()
        with mock.patch.object(fetch_modelm8, "MAX_UNPACKED_BYTES", 10):
            with self.assertRaisesRegex(ValueError, "size limit"):
                self.fetch_archive(self.zip_archive())
        self.assertEqual(fetch_modelm8.MAX_UNPACKED_BYTES, 1024 ** 3)

    def test_corrupt_archive_is_a_value_error(self):
        with self.assertRaisesRegex(ValueError, "Cannot read"):
            self.fetch_archive(b"not an archive")
        self.lock = self.windows_lock()
        with self.assertRaisesRegex(ValueError, "Cannot read"):
            self.fetch_archive(b"not an archive")

    def test_launch_field_validation(self):
        self.lock = self.windows_lock()
        valid = {"program": "runtime/node.exe", "args": ["app/main.js"], "env": {"A": "b"}}
        self.assertTrue(self.fetch_archive(self.zip_archive(manifest=self.windows_manifest(launch=valid))).is_file())
        self.destination.rename(Path(self.temp.name) / "saved")
        self.assertTrue(self.fetch_archive(self.zip_archive(
            manifest=self.windows_manifest(launch={"program": "bin/modelm8.cmd"}))).is_file())
        self.destination.rename(Path(self.temp.name) / "saved2")
        for launch in ([], "x", {}, {"program": ""}, {"program": 3}, {"program": "/bin/sh"},
                       {"program": "..\\evil.exe"}, {"program": "a/../b"}, {"program": "C:\\x.exe"},
                       {"program": "\\\\host\\x"}, {"program": "p", "args": "x"},
                       {"program": "p", "args": [1]}, {"program": "p", "env": []},
                       {"program": "p", "env": {"A": 1}}, {"program": "p", "env": {"A": None}},
                       {"program": "p", "extra": 1}):
            with self.subTest(launch=launch), self.assertRaisesRegex(ValueError, "launch"):
                self.fetch_archive(self.zip_archive(manifest=self.windows_manifest(launch=launch)))
            self.assertFalse(self.destination.exists())

    def test_targets_come_from_the_platform_table(self):
        self.assertEqual(set(fetch_modelm8.TARGETS), set(platforms.TARGETS))


if __name__ == "__main__":
    unittest.main()
