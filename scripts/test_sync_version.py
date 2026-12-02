import contextlib
import io
from pathlib import Path
import shutil
import tempfile
import unittest

import sync_version

REPO = Path(__file__).resolve().parents[1]
FILES = [sync_version.AGENT] + [relative for relative, _ in sync_version.TARGETS]


class SyncVersionTests(unittest.TestCase):
    def setUp(self):
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.root = Path(temp.name)
        for relative in FILES:
            target = self.root / relative
            target.parent.mkdir(parents=True, exist_ok=True)
            shutil.copyfile(REPO / relative, target)

    def run_main(self, *args):
        out, err = io.StringIO(), io.StringIO()
        with contextlib.redirect_stdout(out), contextlib.redirect_stderr(err):
            code = sync_version.main(["--root", str(self.root)] + list(args))
        return code, out.getvalue(), err.getvalue()

    def replace(self, relative, old, new):
        path = self.root / relative
        text = path.read_text(encoding="utf-8")
        self.assertIn(old, text)
        path.write_text(text.replace(old, new, 1), encoding="utf-8")

    def set_agent(self, version):
        old = sync_version.agent_version(self.root)
        self.replace(sync_version.AGENT, 'version = "{}"'.format(old), 'version = "{}"'.format(version))

    def test_repository_versions_agree(self):
        self.assertEqual(sync_version.differences(REPO), [])

    def test_check_passes_when_equal(self):
        code, out, _ = self.run_main("--check")
        self.assertEqual(code, 0)
        self.assertIn("agree", out)

    def test_check_lists_every_difference_and_writes_nothing(self):
        self.set_agent("9.8.7")
        before = {f: (self.root / f).read_bytes() for f in FILES}
        code, _, err = self.run_main("--check")
        self.assertEqual(code, 1)
        for relative, _ in sync_version.TARGETS:
            self.assertIn(relative, err)
        self.assertEqual(before, {f: (self.root / f).read_bytes() for f in FILES})

    def test_sync_writes_the_agent_version_and_changes_nothing_else(self):
        self.set_agent("9.8.7-beta.1")
        before = {f: (self.root / f).read_text(encoding="utf-8") for f in FILES}
        code, _, _ = self.run_main()
        self.assertEqual(code, 0)
        old = "0.5.0"
        for relative, _ in sync_version.TARGETS:
            after = (self.root / relative).read_text(encoding="utf-8")
            self.assertNotEqual(after, before[relative])
            self.assertEqual(after.count("9.8.7-beta.1"), 1, relative)
            self.assertEqual(after.replace("9.8.7-beta.1", old), before[relative])
        self.assertEqual(sync_version.differences(self.root), [])
        self.assertEqual(self.run_main()[0], 0)

    def test_only_the_jaine_tray_lock_entry_and_package_section_change(self):
        self.set_agent("1.2.3")
        self.run_main()
        lock = (self.root / "tray/src-tauri/Cargo.lock").read_text(encoding="utf-8")
        original = (REPO / "tray/src-tauri/Cargo.lock").read_text(encoding="utf-8")
        self.assertEqual(lock.replace('name = "jaine-tray"\nversion = "1.2.3"', 'name = "jaine-tray"\nversion = "0.5.0"'), original)
        toml = (self.root / "tray/src-tauri/Cargo.toml").read_text(encoding="utf-8")
        self.assertIn('tauri-build = { version = "2"', toml)
        self.assertIn('rust-version = "1.100.0"', toml)

    def test_single_file_difference_is_reported(self):
        self.replace("tray/package.json", '"version": "0.5.0"', '"version": "0.5.1"')
        code, _, err = self.run_main("--check")
        self.assertEqual(code, 1)
        self.assertIn("tray/package.json", err)
        self.assertNotIn("tauri.conf.json", err)

    def test_tag_must_equal_v_plus_version(self):
        version = sync_version.agent_version(self.root)
        self.assertEqual(self.run_main("--check", "--tag", "v" + version)[0], 0)
        code, _, err = self.run_main("--check", "--tag", "v0.0.1")
        self.assertEqual(code, 1)
        self.assertIn("does not match", err)
        self.assertEqual(self.run_main("--check", "--tag", version)[0], 1)

    def test_tag_is_checked_without_check_too(self):
        self.assertEqual(self.run_main("--tag", "v0.0.1")[0], 1)

    def test_missing_version_is_an_error(self):
        (self.root / "tray/package.json").write_text("{}\n", encoding="utf-8")
        code, _, err = self.run_main("--check")
        self.assertEqual(code, 1)
        self.assertIn("no version found", err)


if __name__ == "__main__":
    unittest.main()
