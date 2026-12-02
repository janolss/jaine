import re
import unittest
from pathlib import Path

import platforms

PINS = Path(__file__).resolve().parent.parent / "src/platform/trust/pins.rs"


class PlatformTableTest(unittest.TestCase):
    def test_hosts_are_unique_and_found(self):
        hosts = [target["host"] for target in platforms.TARGETS.values()]
        self.assertEqual(len(hosts), len(set(hosts)))
        self.assertEqual(platforms.target_for_host("Windows", "AMD64"), "windows-x64")
        self.assertEqual(platforms.target_for_host("Darwin", "arm64"), "macos-arm64")
        self.assertIsNone(platforms.target_for_host("Plan9", "x"))

    def test_hashes_are_complete_or_absent_together_and_well_formed(self):
        for name, target in platforms.TARGETS.items():
            hashes = [target["copilot_archive_sha256"], target["copilot_cli_sha256"]]
            self.assertEqual(hashes[0] is None, hashes[1] is None, name)
            for value in hashes:
                if value is not None:
                    self.assertRegex(value, r"^[0-9a-f]{64}$", name)

    def test_pins_and_platforms_agree_for_every_target(self):
        text = PINS.read_text(encoding="utf-8")
        found = dict(re.findall(r'"([a-z0-9-]+)"\s*=>\s*Some\("([0-9a-f]{64})"\)', text))
        for name, value in found.items():
            self.assertIn(name, platforms.TARGETS)
            self.assertEqual(platforms.TARGETS[name]["copilot_cli_sha256"], value, name)
        for name, target in platforms.TARGETS.items():
            self.assertEqual(target["copilot_cli_sha256"], found.get(name), name)
        self.assertIn("macos-arm64", found)
        self.assertIn("windows-x64", found)


if __name__ == "__main__":
    unittest.main()
