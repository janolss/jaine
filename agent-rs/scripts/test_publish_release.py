import hashlib
import json
from pathlib import Path
import subprocess
import tempfile
import unittest

import publish_release


class FakeGitHub:
    def __init__(self, tag, exists=True):
        self.tag = tag
        self.release = {"tag_name": tag, "assets": []} if exists else None
        self.calls = []
        self.contents = {}
        self.api_error = None
        self.upload_error = None

    def __call__(self, args):
        self.calls.append(args)
        if args[0] == "api":
            if self.api_error:
                return subprocess.CompletedProcess(args, 1, "HTTP/2.0 403 Forbidden\n\n{}", self.api_error)
            if self.release is None:
                return subprocess.CompletedProcess(args, 1, "HTTP/2.0 404 Not Found\n\n{}", "")
            return subprocess.CompletedProcess(args, 0, "HTTP/2.0 200 OK\n\n" + json.dumps(self.release), "")
        if args[:2] == ["release", "create"]:
            self.release = {"tag_name": self.tag, "assets": []}
            self.add_files(args[3:args.index("--repo")])
            return subprocess.CompletedProcess(args, 0, "", "")
        if args[:2] == ["release", "upload"]:
            if self.upload_error:
                return subprocess.CompletedProcess(args, 1, "", self.upload_error)
            self.add_files(args[3:args.index("--repo")])
            return subprocess.CompletedProcess(args, 0, "", "")
        raise AssertionError("Unexpected gh command: {}".format(args))

    def add_files(self, paths):
        for item in paths:
            file = Path(item)
            data = file.read_bytes()
            self.contents[file.name] = data
            self.release["assets"].append({
                "name": file.name,
                "state": "uploaded",
                "digest": "sha256:" + hashlib.sha256(data).hexdigest(),
            })


class PublishReleaseTests(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory()
        self.addCleanup(self.temp.cleanup)
        self.directory = Path(self.temp.name)
        self.archive = self.directory / "jaine-macos-arm64.tar.gz"
        self.archive.write_bytes(b"test archive")
        self.digest = hashlib.sha256(self.archive.read_bytes()).hexdigest()
        (self.directory / "jaine-macos-arm64.tar.gz.sha256").write_text(
            "{}  {}\n".format(self.digest, self.archive.name), encoding="utf-8"
        )
        self.tag = "v0.3.0"
        self.name = "jaine-agent-0.3.0-macos-arm64.tar.gz"

    def test_existing_release_and_safe_rerun(self):
        github = FakeGitHub(self.tag)
        self.assertEqual(publish_release.publish("owner/repo", self.tag, self.directory, github), 2)
        self.assertEqual(publish_release.publish("owner/repo", self.tag, self.directory, github), 0)
        self.assertEqual(github.contents[self.name], self.archive.read_bytes())
        self.assertEqual(
            github.contents[self.name + ".sha256"],
            "{}  {}\n".format(self.digest, self.name).encode(),
        )
        self.assertEqual(sum(call[:2] == ["release", "upload"] for call in github.calls), 1)
        self.assertFalse(any(call[:2] == ["release", "create"] for call in github.calls))

    def test_new_release_uses_verified_files_and_prerelease_flag(self):
        tag = "v0.3.0-beta.1"
        github = FakeGitHub(tag, exists=False)
        self.assertEqual(publish_release.publish("owner/repo", tag, self.directory, github), 0)
        create = next(call for call in github.calls if call[:2] == ["release", "create"])
        self.assertIn("--verify-tag", create)
        self.assertIn("--prerelease", create)
        self.assertIn("jaine-agent-0.3.0-beta.1-macos-arm64.tar.gz", github.contents)

    def test_existing_matching_asset_is_preserved_and_only_missing_is_uploaded(self):
        github = FakeGitHub(self.tag)
        github.release["assets"].append({
            "name": self.name, "state": "uploaded", "digest": "sha256:" + self.digest,
        })
        self.assertEqual(publish_release.publish("owner/repo", self.tag, self.directory, github), 1)
        self.assertNotIn(self.name, github.contents)
        self.assertIn(self.name + ".sha256", github.contents)

    def test_conflicting_asset_stops_before_upload(self):
        github = FakeGitHub(self.tag)
        github.release["assets"].append({
            "name": self.name, "state": "uploaded", "digest": "sha256:wrong",
        })
        with self.assertRaisesRegex(ValueError, "does not match"):
            publish_release.publish("owner/repo", self.tag, self.directory, github)
        self.assertFalse(any(call[:2] == ["release", "upload"] for call in github.calls))

    def test_bad_checksum_and_access_error_do_not_create_release(self):
        github = FakeGitHub(self.tag, exists=False)
        self.archive.write_bytes(b"tampered")
        with self.assertRaisesRegex(ValueError, "checksum mismatch"):
            publish_release.publish("owner/repo", self.tag, self.directory, github)
        self.assertEqual(github.calls, [])
        self.archive.write_bytes(b"test archive")
        github.api_error = "forbidden"
        with self.assertRaisesRegex(ValueError, "forbidden"):
            publish_release.publish("owner/repo", self.tag, self.directory, github)
        self.assertFalse(any(call[:2] == ["release", "create"] for call in github.calls))

    def test_upload_error_is_reported(self):
        github = FakeGitHub(self.tag)
        github.upload_error = "upload failed"
        with self.assertRaisesRegex(ValueError, "upload failed"):
            publish_release.publish("owner/repo", self.tag, self.directory, github)

    def test_release_created_concurrently_is_reused(self):
        github = FakeGitHub(self.tag, exists=False)

        def gh(args):
            if args[:2] == ["release", "create"]:
                github.release = {"tag_name": self.tag, "assets": []}
                return subprocess.CompletedProcess(
                    args, 1, "", "a release with the same tag name already exists"
                )
            return github(args)

        self.assertEqual(publish_release.publish("owner/repo", self.tag, self.directory, gh), 2)
        self.assertIn(self.name, github.contents)

    def test_successful_upload_must_still_be_visible(self):
        github = FakeGitHub(self.tag)

        def gh(args):
            if args[:2] == ["release", "upload"]:
                return subprocess.CompletedProcess(args, 0, "", "")
            return github(args)

        with self.assertRaisesRegex(ValueError, "missing after upload"):
            publish_release.publish("owner/repo", self.tag, self.directory, gh)


if __name__ == "__main__":
    unittest.main()
