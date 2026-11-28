from pathlib import Path
import tempfile
import unittest
from unittest import mock

import build_distribution


class BuildDistributionTests(unittest.TestCase):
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
