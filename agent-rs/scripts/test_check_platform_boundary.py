from pathlib import Path
import tempfile
import unittest

import check_platform_boundary as gate


class PlatformBoundaryTests(unittest.TestCase):
    def check(self, files):
        with tempfile.TemporaryDirectory() as temp:
            root = Path(temp)
            for name, text in files.items():
                path = root / name
                path.parent.mkdir(parents=True, exist_ok=True)
                path.write_text(text)
            return gate.violations(root)

    def test_the_agent_source_is_clean(self):
        self.assertEqual(gate.violations(), [])

    def test_production_code_is_rejected(self):
        for line in ("use std::os::unix::fs::PermissionsExt;", "#[cfg(windows)]",
                     "#[cfg(not(unix))]", "unsafe { libc::getpid() };"):
            found = self.check({"a.rs": "fn main() {}\n" + line + "\n"})
            self.assertEqual(len(found), 1, line)
            self.assertTrue(found[0].startswith("a.rs:2:"))

    def test_the_platform_layer_tests_and_test_modules_are_allowed(self):
        self.assertEqual(self.check({
            "platform/unix.rs": "use libc::c_int;\n",
            "a_tests.rs": "#[cfg(unix)]\n",
            "integration_tests.rs": "#[cfg(windows)]\n",
            "b.rs": "#[cfg(test)]\nmod tests {\n    #[cfg(unix)]\n    fn f() {\n    }\n}\n",
        }), [])

    def test_code_after_a_test_module_and_other_test_items_are_still_checked(self):
        found = self.check({
            "b.rs": "#[cfg(test)]\nmod tests {\n}\n#[cfg(unix)]\nfn f() {}\n",
            "c.rs": "#[cfg(test)]\nfn helper() {}\n#[cfg(unix)]\nfn g() {}\n",
        })
        self.assertEqual(sorted(line.split(":")[0] for line in found), ["b.rs", "c.rs"])

    def test_the_allowlist_names_existing_files(self):
        for name in gate.ALLOWLIST:
            self.assertTrue((gate.SRC / name).is_file(), name)


if __name__ == "__main__":
    unittest.main()
