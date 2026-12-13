import hashlib
import io
import json
import os
from pathlib import Path
import tarfile
import tempfile
import unittest
from unittest import mock
import zipfile

import build_distribution
import fetch_modelm8

WINDOWS_START_LINES = [
    "@echo off",
    'cd /d "%~dp0"',
    '"bin\\jaine-agent.exe" web',
    "set status=%errorlevel%",
    'if not "%status%"=="0" (',
    "  echo.",
    "  echo JAIne kunde inte starta ^(felkod %status%^). Se README.md, avsnittet Felsökning.",
    "  pause",
    ")",
    "exit /b %status%",
]


class BuildDistributionTests(unittest.TestCase):
    def plugin_jar(self, path, extra=None, config=None, omit=None, manifest=None, service=None):
        resources = build_distribution.PLUGIN_DIR / "src/main/resources"
        with zipfile.ZipFile(path, "w") as jar:
            jar.writestr("META-INF/MANIFEST.MF",
                         manifest if manifest is not None else (resources / "META-INF/MANIFEST.MF").read_bytes())
            jar.writestr("OSGI-INF/service-declaration.xml",
                         service if service is not None
                         else (resources / "OSGI-INF/service-declaration.xml").read_bytes())
            jar.writestr("jaine.properties", config if config is not None else build_distribution.STOCK_CONFIG)
            for name in build_distribution.PLUGIN_CLASSES:
                if name != omit:
                    jar.writestr("se/jaine/{}.class".format(name), b"synthetic class")
            jar.writestr("se/jaine/AgentClient$ChatResult.class", b"synthetic class")
            if extra:
                jar.writestr(extra, b"unexpected")

    def test_optional_plugin_is_packaged_and_survives_archive(self):
        with tempfile.TemporaryDirectory() as temp:
            root = Path(temp)
            jar = root / "input.jar"
            self.plugin_jar(jar)
            agent = root / "agent"
            binary = agent / "target" / build_distribution.TARGET / "release" / "jaine-agent"
            binary.parent.mkdir(parents=True)
            binary.write_bytes(b"synthetic agent")
            (agent / ".env.example").write_text("EXAMPLE=1\n")
            (agent / "DISTRIBUTION.md").write_text("test\n")
            (agent / "third-party/mermaid").mkdir(parents=True)
            (agent / "third-party/mermaid/LICENSE").write_text("synthetic license\n")
            start_source = agent / "packaging/macos" / build_distribution.START_FILE
            start_source.parent.mkdir(parents=True)
            start_source.write_text("#!/bin/sh\n")
            lock = root / "lock.json"
            lock.write_text("{}")
            destination = root / "distribution"

            def fake_fetch(_lock, path):
                path.mkdir()

            def fake_copilot(path, target="macos-arm64"):
                (path / "bin").mkdir(parents=True)
                (path / "bin/copilot").write_bytes(b"synthetic cli")
                (path / "LICENSE.md").write_bytes(b"synthetic license")

            def fake_codex(path, target):
                (path / "bin").mkdir(parents=True)
                (path / "bin/codex").write_bytes(b"synthetic codex")
                (path / "LICENSE").write_bytes(b"synthetic license")

            with mock.patch("build_distribution.platform.system", return_value="Darwin"), \
                    mock.patch("build_distribution.platform.machine", return_value="arm64"), \
                    mock.patch("build_distribution.AGENT_DIR", agent), \
                    mock.patch("build_distribution.fetch_modelm8.LOCK_PATH", lock), \
                    mock.patch("build_distribution.fetch_modelm8.load_lock", return_value={}), \
                    mock.patch("build_distribution.fetch_modelm8.fetch", side_effect=fake_fetch), \
                    mock.patch("build_distribution.fetch_copilot.fetch", side_effect=fake_copilot), \
                    mock.patch("build_distribution.fetch_codex.fetch", side_effect=fake_codex), \
                    mock.patch("build_distribution.subprocess.run"):
                build_distribution.build(destination, jar)
                build_distribution.build(root / "agent-only")

            self.assertFalse((root / "agent-only" / "plugin").exists())
            self.assertTrue(os.access(destination / build_distribution.START_FILE, os.X_OK))
            self.assertEqual((destination / "copilot/bin/copilot").read_bytes(), b"synthetic cli")
            self.assertEqual((destination / "copilot/LICENSE.md").read_bytes(), b"synthetic license")
            self.assertEqual((destination / "codex/bin/codex").read_bytes(), b"synthetic codex")
            archive = root / "distribution.tar.gz"
            with tarfile.open(archive, "w:gz") as tar:
                tar.add(destination, arcname="distribution")
            with tarfile.open(archive, "r:gz") as tar:
                packaged = tar.extractfile("distribution/plugin/jaine.jar").read()
                checksum = tar.extractfile("distribution/plugin/jaine.jar.sha256").read().decode()
            self.assertEqual(packaged, jar.read_bytes())
            self.assertEqual(checksum, hashlib.sha256(packaged).hexdigest() + "  jaine.jar\n")

    def test_invalid_plugin_is_rejected_before_fetch(self):
        cases = [
            {"extra": "se/conciliate/extensions/Framework.class"},
            {"extra": "lib/ExtensionFrameworkMaven.jar"},
            {"extra": ".env"},
            {"config": b"jaine.agent.token=private-token\n"},
            {"omit": "JaineSidebar"},
            {"manifest": b"Manifest-Version: 1.0\nBundle-SymbolicName: other\n\n"},
            {"service": b"unexpected"},
        ]
        with tempfile.TemporaryDirectory() as temp:
            root = Path(temp)
            for number, case in enumerate(cases):
                with self.subTest(case=case):
                    jar = root / "input.jar"
                    self.plugin_jar(jar, **case)
                    destination = root / str(number)
                    with mock.patch("build_distribution.platform.system", return_value="Darwin"), \
                            mock.patch("build_distribution.platform.machine", return_value="arm64"), \
                            mock.patch("build_distribution.fetch_modelm8.fetch") as fetch:
                        with self.assertRaises(ValueError):
                            build_distribution.build(destination, jar)
                        fetch.assert_not_called()
                    self.assertFalse(destination.exists())

    def test_duplicate_and_invalid_archives_are_rejected(self):
        with tempfile.TemporaryDirectory() as temp:
            jar = Path(temp) / "input.jar"
            jar.write_bytes(b"not a jar")
            with self.assertRaisesRegex(ValueError, "Invalid plugin JAR"):
                build_distribution.read_plugin_jar(jar)
            self.plugin_jar(jar)
            # A duplicate resource could be interpreted differently by ZIP readers.
            with zipfile.ZipFile(jar, "a") as archive, \
                    mock.patch("warnings.warn"):
                archive.writestr("jaine.properties", b"private-token")
            with self.assertRaisesRegex(ValueError, "Duplicate"):
                build_distribution.read_plugin_jar(jar)

    def test_existing_destination_is_not_replaced(self):
        with tempfile.TemporaryDirectory() as temp:
            destination = Path(temp) / "existing"
            destination.mkdir()
            with mock.patch("build_distribution.fetch_modelm8.fetch") as fetch:
                with self.assertRaises(FileExistsError):
                    build_distribution.build(destination)
                fetch.assert_not_called()

    def test_failed_fetch_does_not_leave_distribution(self):
        with tempfile.TemporaryDirectory() as temp:
            destination = Path(temp) / "new"
            with mock.patch("build_distribution.platform.system", return_value="Darwin"), \
                    mock.patch("build_distribution.platform.machine", return_value="arm64"), \
                    mock.patch("build_distribution.fetch_modelm8.fetch", side_effect=ValueError("bad hash")):
                with self.assertRaisesRegex(ValueError, "bad hash"):
                    build_distribution.build(destination)
            self.assertFalse(destination.exists())
            self.assertEqual(list(Path(temp).iterdir()), [])

    def test_unsupported_platform_is_rejected(self):
        with tempfile.TemporaryDirectory() as temp:
            with mock.patch("build_distribution.platform.system", return_value="Linux"), \
                    mock.patch("build_distribution.platform.machine", return_value="aarch64"):
                with self.assertRaisesRegex(ValueError, "Linux x86_64"):
                    build_distribution.build(Path(temp) / "new")

    def test_linux_build_uses_pinned_synthetic_package(self):
        with tempfile.TemporaryDirectory() as temp:
            root = Path(temp)
            agent = root / "agent"
            agent.mkdir()
            (agent / ".env.example").write_text("EXAMPLE=1\n")
            (agent / "DISTRIBUTION.md").write_text("test\n")
            (agent / "third-party/mermaid").mkdir(parents=True)
            (agent / "third-party/mermaid/LICENSE").write_text("synthetic license\n")
            archive_data = io.BytesIO()
            lock_data = json.loads(fetch_modelm8.LOCK_PATH.read_text())
            manifest = {
                "name": "modelM8", "version": lock_data["version"], "build": lock_data["releaseTag"],
                "target": "linux-x64", "mcp": {"transports": ["stdio"]},
                "compatibility": {"jaine": "=" + fetch_modelm8.agent_version(), "jaineRevision": "a" * 40},
            }
            with tarfile.open(fileobj=archive_data, mode="w:gz") as archive:
                for name, data, mode in (
                    ("modelm8/bin/modelm8", b"#!/bin/sh\nexit 0\n", 0o755),
                    ("modelm8/manifest.json", json.dumps(manifest).encode(), 0o644),
                ):
                    entry = tarfile.TarInfo(name)
                    entry.size, entry.mode = len(data), mode
                    archive.addfile(entry, io.BytesIO(data))
            data = archive_data.getvalue()
            lock_data["platforms"]["linux-x64"] = {
                "asset": "modelm8-{}-linux-x64.tar.gz".format(lock_data["version"]),
                "sha256": hashlib.sha256(data).hexdigest()}
            lock = root / "lock.json"
            lock.write_text(json.dumps(lock_data))
            binary = agent / "target/x86_64-unknown-linux-gnu/release/jaine-agent"
            binary.parent.mkdir(parents=True)
            binary.write_bytes(b"synthetic agent")
            with mock.patch("build_distribution.platform.system", return_value="Linux"), \
                    mock.patch("build_distribution.platform.machine", return_value="x86_64"), \
                    mock.patch("build_distribution.AGENT_DIR", agent), \
                    mock.patch("build_distribution.fetch_modelm8.LOCK_PATH", lock), \
                    mock.patch("fetch_modelm8.urllib.request.urlopen", return_value=io.BytesIO(data)), \
                    mock.patch("build_distribution.subprocess.run", wraps=build_distribution.subprocess.run) as run:
                # Extract with the real tar; simulate only the Rust build.
                real_run = run._mock_wraps
                run.side_effect = lambda command, **kwargs: (
                    None if command[0] == "cargo" else real_run(command, **kwargs))
                destination = build_distribution.build(root / "distribution")
                cargo = next(call for call in run.call_args_list if call.args[0][0] == "cargo")
                self.assertIn("x86_64-unknown-linux-gnu", cargo.args[0])
            self.assertEqual((destination / "bin/jaine-agent").read_bytes(), b"synthetic agent")
            self.assertTrue((destination / "modelm8/bin/modelm8").is_file())
            self.assertEqual(json.loads((destination / "modelm8.lock.json").read_text()), lock_data)

    def test_linux_build_fails_closed_without_a_release(self):
        with tempfile.TemporaryDirectory() as temp:
            root = Path(temp)
            lock_data = json.loads(fetch_modelm8.LOCK_PATH.read_text())
            lock_data["platforms"]["linux-x64"] = None
            lock = root / "lock.json"
            lock.write_text(json.dumps(lock_data))
            with mock.patch("build_distribution.platform.system", return_value="Linux"), \
                    mock.patch("build_distribution.platform.machine", return_value="x86_64"), \
                    mock.patch("build_distribution.fetch_modelm8.LOCK_PATH", lock), \
                    mock.patch("fetch_modelm8.urllib.request.urlopen") as download, \
                    mock.patch("build_distribution.subprocess.run") as run:
                with self.assertRaisesRegex(ValueError, "No verified.*linux-x64"):
                    build_distribution.build(root / "new")
                download.assert_not_called()
                run.assert_not_called()
            self.assertEqual(list(root.iterdir()), [lock])

    def windows_package(self, root):
        agent = root / "agent"
        binary = agent / "target/x86_64-pc-windows-msvc/release/jaine-agent.exe"
        binary.parent.mkdir(parents=True)
        binary.write_bytes(b"synthetic agent")
        (agent / ".env.example").write_text("EXAMPLE=1\n")
        (agent / "DISTRIBUTION.md").write_text("test\n")
        (agent / "third-party/mermaid").mkdir(parents=True)
        (agent / "third-party/mermaid/LICENSE").write_text("synthetic license\n")
        source = agent / "packaging/windows" / "Starta JAIne.cmd"
        source.parent.mkdir(parents=True)
        source.write_bytes((build_distribution.AGENT_DIR / "packaging/windows/Starta JAIne.cmd").read_bytes())
        lock = root / "lock.json"
        lock.write_text("{}")

        def fake_modelm8(_lock, path):
            (path / "bin").mkdir(parents=True)
            (path / "bin/modelm8.exe").write_bytes(b"synthetic modelm8")

        def fake_copilot(path, target):
            self.assertEqual(target, "windows-x64")
            (path / "bin").mkdir(parents=True)
            (path / "bin/copilot.exe").write_bytes(b"synthetic cli")
            (path / "LICENSE.md").write_bytes(b"synthetic license")

        def fake_codex(path, target):
            self.assertEqual(target, "windows-x64")
            (path / "bin").mkdir(parents=True)
            (path / "bin/codex.exe").write_bytes(b"synthetic codex")
            (path / "LICENSE").write_bytes(b"synthetic license")

        return agent, lock, fake_modelm8, fake_copilot, fake_codex

    def build_windows(self, root, name, **kwargs):
        agent, lock, fake_modelm8, fake_copilot, fake_codex = self.windows_package(root) \
            if not (root / "agent").exists() else self._windows
        self._windows = (agent, lock, fake_modelm8, fake_copilot, fake_codex)
        with mock.patch("build_distribution.platform.system", return_value="Windows"), \
                mock.patch("build_distribution.platform.machine", return_value="AMD64"), \
                mock.patch("build_distribution.AGENT_DIR", agent), \
                mock.patch("build_distribution.fetch_modelm8.LOCK_PATH", lock), \
                mock.patch("build_distribution.fetch_modelm8.load_lock", return_value={}), \
                mock.patch("build_distribution.fetch_modelm8.fetch", side_effect=fake_modelm8), \
                mock.patch("build_distribution.fetch_copilot.fetch", side_effect=fake_copilot), \
                mock.patch("build_distribution.fetch_codex.fetch", side_effect=fake_codex), \
                mock.patch("build_distribution.subprocess.run") as run:
            result = build_distribution.build(root / name, **kwargs)
            self.assertIn("x86_64-pc-windows-msvc", run.call_args.args[0])
        return result

    def test_windows_build_has_exe_names_and_cmd_start_file(self):
        with tempfile.TemporaryDirectory() as temp:
            root = Path(temp)
            destination = self.build_windows(root, "distribution")
            self.assertEqual((destination / "bin/jaine-agent.exe").read_bytes(), b"synthetic agent")
            self.assertFalse((destination / "bin/jaine-agent").exists())
            self.assertTrue((destination / "copilot/bin/copilot.exe").is_file())
            self.assertTrue((destination / "modelm8/bin/modelm8.exe").is_file())
            start = (destination / "Starta JAIne.cmd").read_bytes()
            self.assertFalse((destination / build_distribution.START_FILE).exists())
            self.assertEqual(build_distribution.start_file_for("windows-x64"), "Starta JAIne.cmd")
            self.assertEqual(build_distribution.start_file_for("macos-arm64"), build_distribution.START_FILE)
            self.assertIsNone(build_distribution.start_file_for("linux-x64"))
            self.assertEqual(start, b"\r\n".join(
                line.encode("utf-8") for line in WINDOWS_START_LINES) + b"\r\n")

    def test_windows_start_file_in_repository_is_crlf(self):
        data = (build_distribution.AGENT_DIR / "packaging/windows/Starta JAIne.cmd").read_bytes()
        self.assertEqual(data.count(b"\n"), data.count(b"\r\n"))
        self.assertEqual(data.decode("utf-8"), "\r\n".join(WINDOWS_START_LINES) + "\r\n")

    def test_windows_zip_archive_is_deterministic(self):
        with tempfile.TemporaryDirectory() as temp:
            root = Path(temp)
            first = root / "one.zip"
            second = root / "two.zip"
            (root / "a").mkdir()
            (root / "b").mkdir()
            self.build_windows(root, "a/dist", archive=first)
            os.utime(root / "agent/.env.example", (1, 1))
            self.build_windows(root, "b/dist", archive=second)
            self.assertEqual(first.read_bytes(), second.read_bytes())
            digest = hashlib.sha256(first.read_bytes()).hexdigest()
            self.assertEqual((root / "one.zip.sha256").read_text(), digest + "  one.zip\n")
            with zipfile.ZipFile(first) as archive:
                names = archive.namelist()
                self.assertEqual(names, sorted(names, key=lambda n: n.rstrip("/")))
                self.assertEqual(names[0], "dist/")
                self.assertIn("dist/bin/jaine-agent.exe", names)
                self.assertTrue(all(i.date_time == (2000, 1, 1, 0, 0, 0) for i in archive.infolist()))
                self.assertIsNone(archive.testzip())

    @unittest.skipIf(os.name == "nt", "execute bits do not exist on Windows")
    def test_tar_archive_is_deterministic_and_keeps_exec_bit(self):
        with tempfile.TemporaryDirectory() as temp:
            root = Path(temp)
            source = root / "dist"
            (source / "bin").mkdir(parents=True)
            (source / "bin/tool").write_bytes(b"x")
            (source / "bin/tool").chmod(0o755)
            (source / "readme").write_bytes(b"y")
            (source / "readme").chmod(0o600)
            first = build_distribution.make_archive(source, root / "a.tar.gz")
            os.utime(source / "readme", (5, 5))
            second = build_distribution.make_archive(source, root / "b.tar.gz")
            self.assertEqual(first.read_bytes(), second.read_bytes())
            with tarfile.open(first) as tar:
                members = {m.name: m for m in tar.getmembers()}
            self.assertEqual(list(members), ["dist", "dist/bin", "dist/bin/tool", "dist/readme"])
            self.assertEqual(members["dist/bin/tool"].mode, 0o755)
            self.assertEqual(members["dist/readme"].mode, 0o644)
            self.assertTrue(all(m.uid == 0 and m.gid == 0 and m.mtime == 946684800
                                for m in members.values()))
            self.assertTrue((root / "a.tar.gz.sha256").read_text().endswith("  a.tar.gz\n"))

    def test_windows_path_length_is_checked(self):
        with tempfile.TemporaryDirectory() as temp:
            root = Path(temp)
            build_distribution.check_path_lengths(self.build_windows(root, "ok"))
            too_long = root / "long"
            (too_long / ("a" * 100) / ("b" * 100)).mkdir(parents=True)
            with self.assertRaisesRegex(ValueError, "longer than 200"):
                build_distribution.check_path_lengths(too_long)

    def test_windows_build_fails_closed_without_a_release(self):
        with tempfile.TemporaryDirectory() as temp:
            root = Path(temp)
            lock_data = json.loads(fetch_modelm8.LOCK_PATH.read_text())
            lock_data["platforms"]["windows-x64"] = None
            lock = root / "lock.json"
            lock.write_text(json.dumps(lock_data))
            with mock.patch("build_distribution.platform.system", return_value="Windows"), \
                    mock.patch("build_distribution.platform.machine", return_value="AMD64"), \
                    mock.patch("build_distribution.fetch_modelm8.LOCK_PATH", lock), \
                    mock.patch("fetch_modelm8.urllib.request.urlopen") as download, \
                    mock.patch("build_distribution.subprocess.run") as run:
                with self.assertRaisesRegex(ValueError, "No verified.*windows-x64"):
                    build_distribution.build(root / "new")
                download.assert_not_called()
                run.assert_not_called()
            self.assertEqual(list(root.iterdir()), [lock])


if __name__ == "__main__":
    unittest.main()
