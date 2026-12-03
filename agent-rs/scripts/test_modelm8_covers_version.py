import unittest
from pathlib import Path

import modelm8_covers_version as covers


class CoversVersionTests(unittest.TestCase):
    def lock(self, target):
        return {"target": target}

    def run_check(self, error):
        def fake_fetch(lock, destination):
            if error:
                raise error

        original = covers.fetch_modelm8.load_lock
        covers.fetch_modelm8.load_lock = lambda path, target: {"target": target}
        try:
            return covers.check("macos-arm64", Path("unused"), fake_fetch)
        finally:
            covers.fetch_modelm8.load_lock = original

    def test_a_package_that_covers_the_version(self):
        self.assertTrue(self.run_check(None))

    def test_a_package_that_does_not_declare_this_version_is_not_ready(self):
        self.assertFalse(self.run_check(ValueError("modelM8 manifest does not cover this JAIne version")))

    def test_a_missing_platform_entry_is_not_ready(self):
        self.assertFalse(self.run_check(ValueError("No verified modelM8 release configured for windows-x64")))

    def test_other_errors_still_fail(self):
        with self.assertRaises(ValueError):
            self.run_check(ValueError("modelM8 archive SHA-256 does not match the lock file"))


if __name__ == "__main__":
    unittest.main()
