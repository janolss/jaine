import hashlib
from pathlib import Path
import tarfile
import tempfile
import unittest
from unittest import mock
import zipfile

import build_distribution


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
            lock = root / "lock.json"
            lock.write_text("{}")
            destination = root / "distribution"

            def fake_fetch(_lock, path):
                path.mkdir()

            with mock.patch("build_distribution.platform.system", return_value="Darwin"), \
                    mock.patch("build_distribution.platform.machine", return_value="arm64"), \
                    mock.patch("build_distribution.AGENT_DIR", agent), \
                    mock.patch("build_distribution.fetch_modelm8.LOCK_PATH", lock), \
                    mock.patch("build_distribution.fetch_modelm8.load_lock", return_value={}), \
                    mock.patch("build_distribution.fetch_modelm8.fetch", side_effect=fake_fetch), \
                    mock.patch("build_distribution.subprocess.run"):
                build_distribution.build(destination, jar)
                build_distribution.build(root / "agent-only")

            self.assertFalse((root / "agent-only" / "plugin").exists())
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
            with mock.patch("build_distribution.platform.system", return_value="Linux"):
                with self.assertRaisesRegex(ValueError, "macOS ARM64"):
                    build_distribution.build(Path(temp) / "new")


if __name__ == "__main__":
    unittest.main()
