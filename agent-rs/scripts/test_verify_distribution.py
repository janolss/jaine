import json
from pathlib import Path
import tempfile
from types import SimpleNamespace
import unittest
from unittest import mock

import verify_distribution


class VerifyDistributionTests(unittest.TestCase):
    def test_incompatible_fixture_removes_additional_matches(self):
        with tempfile.TemporaryDirectory() as temp:
            root = Path(temp)
            agent = root / "jaine-agent"
            agent.write_text("test agent")
            manifest = root / "manifest.json"
            manifest.write_text(json.dumps({
                "compatibility": {
                    "jaine": "=0.3.0",
                    "additionalJaine": [{"jaine": "=0.3.1", "jaineRevision": "a" * 40}],
                },
            }))

            def run(args, **kwargs):
                fixture_manifest = Path(args[0]).parent.parent / "modelm8" / "manifest.json"
                compatibility = json.loads(fixture_manifest.read_text())["compatibility"]
                self.assertEqual(compatibility["jaine"], "=999.0.0")
                self.assertEqual(compatibility["additionalJaine"], [])
                return SimpleNamespace(returncode=1, stderr="modelM8 compatibility error")

            with mock.patch("verify_distribution.subprocess.run", side_effect=run):
                verify_distribution.verify_incompatible_version(agent, manifest)


if __name__ == "__main__":
    unittest.main()
