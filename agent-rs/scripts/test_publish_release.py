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


PUB_DATE = "2026-05-06T07:08:09Z"
NAMES = [
    "jaine-agent-0.3.0-macos-arm64.tar.gz",
    "jaine-agent-0.3.0-windows-x64.zip",
    "JAIne_0.3.0_aarch64.dmg",
    "JAIne_0.3.0_aarch64.app.tar.gz",
    "JAIne_0.3.0_x64-setup.exe",
    "latest.json",
]


def digest_of(data):
    return hashlib.sha256(data).hexdigest()


class PublishReleaseTests(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory()
        self.addCleanup(self.temp.cleanup)
        self.directory = Path(self.temp.name)
        self.contents = {
            "jaine-macos-arm64.tar.gz": b"mac archive",
            "jaine-windows-x64.zip": b"win archive",
            "JAIne.dmg": b"dmg",
            "JAIne.app.tar.gz": b"app",
            "JAIne-setup.exe": b"exe",
        }
        for name, data in self.contents.items():
            (self.directory / name).write_bytes(data)
        for name in ("jaine-macos-arm64.tar.gz", "jaine-windows-x64.zip"):
            (self.directory / (name + ".sha256")).write_text(
                "{}  {}\n".format(digest_of(self.contents[name]), name), encoding="utf-8", newline="\n"
            )
        (self.directory / "JAIne.app.tar.gz.sig").write_text("APPSIG\n", encoding="utf-8")
        (self.directory / "JAIne-setup.exe.sig").write_text("EXESIG\n", encoding="utf-8")
        self.tag = "v0.3.0"
        self.digest = digest_of(self.contents["jaine-macos-arm64.tar.gz"])
        self.name = NAMES[0]

    def publish(self, github, tag=None, repo="owner/repo"):
        return publish_release.publish(repo, tag or self.tag, self.directory, PUB_DATE, github)

    def test_existing_release_and_safe_rerun(self):
        github = FakeGitHub(self.tag)
        self.assertEqual(self.publish(github), 12)
        self.assertEqual(self.publish(github), 0)
        self.assertEqual(github.contents[self.name], self.contents["jaine-macos-arm64.tar.gz"])
        self.assertEqual(
            github.contents[self.name + ".sha256"],
            "{}  {}\n".format(self.digest, self.name).encode(),
        )
        self.assertEqual(sorted(n for n in github.contents if not n.endswith(".sha256")), sorted(NAMES))
        for name in NAMES:
            self.assertIn(name + ".sha256", github.contents)
        self.assertFalse(any(n.endswith(".sig") for n in github.contents))
        self.assertEqual(sum(call[:2] == ["release", "upload"] for call in github.calls), 1)
        self.assertFalse(any(call[:2] == ["release", "create"] for call in github.calls))

    def test_latest_json_is_deterministic_and_complete(self):
        github = FakeGitHub(self.tag)
        self.publish(github)
        raw = github.contents["latest.json"]
        base = "https://github.com/owner/repo/releases/download/v0.3.0/"
        expected = {
            "version": "0.3.0",
            "pub_date": PUB_DATE,
            "platforms": {
                "windows-x86_64": {"signature": "EXESIG", "url": base + "JAIne_0.3.0_x64-setup.exe"},
                "darwin-aarch64": {"signature": "APPSIG", "url": base + "JAIne_0.3.0_aarch64.app.tar.gz"},
            },
        }
        self.assertEqual(json.loads(raw), expected)
        self.assertEqual(raw.decode(), json.dumps(expected, indent=2, sort_keys=True) + "\n")
        other = FakeGitHub(self.tag)
        self.publish(other)
        self.assertEqual(other.contents["latest.json"], raw)

    def test_new_release_uses_verified_files_and_prerelease_flag(self):
        tag = "v0.3.0-beta.1"
        github = FakeGitHub(tag, exists=False)
        self.assertEqual(self.publish(github, tag), 0)
        create = next(call for call in github.calls if call[:2] == ["release", "create"])
        self.assertIn("--verify-tag", create)
        self.assertIn("--prerelease", create)
        self.assertIn("jaine-agent-0.3.0-beta.1-macos-arm64.tar.gz", github.contents)
        self.assertIn(b"0.3.0-beta.1", github.contents["latest.json"])

    def test_stable_release_is_not_prerelease(self):
        github = FakeGitHub(self.tag, exists=False)
        self.publish(github)
        create = next(call for call in github.calls if call[:2] == ["release", "create"])
        self.assertNotIn("--prerelease", create)
        self.assertEqual(len(github.contents), 12)

    def test_existing_matching_asset_is_preserved_and_only_missing_is_uploaded(self):
        github = FakeGitHub(self.tag)
        github.release["assets"].append({
            "name": self.name, "state": "uploaded", "digest": "sha256:" + self.digest,
        })
        self.assertEqual(self.publish(github), 11)
        self.assertNotIn(self.name, github.contents)
        self.assertIn(self.name + ".sha256", github.contents)

    def test_conflicting_asset_stops_before_upload(self):
        github = FakeGitHub(self.tag)
        github.release["assets"].append({
            "name": self.name, "state": "uploaded", "digest": "sha256:wrong",
        })
        with self.assertRaisesRegex(ValueError, "does not match"):
            self.publish(github)
        self.assertFalse(any(call[:2] == ["release", "upload"] for call in github.calls))

    def test_changed_latest_json_stops_before_upload(self):
        github = FakeGitHub(self.tag)
        self.publish(github)
        github.calls.clear()
        (self.directory / "JAIne-setup.exe.sig").write_text("OTHERSIG\n", encoding="utf-8")
        with self.assertRaisesRegex(ValueError, "does not match.*latest.json"):
            self.publish(github)
        self.assertFalse(any(call[:2] in (["release", "upload"], ["release", "create"]) for call in github.calls))

    def test_different_pub_date_is_stopped(self):
        github = FakeGitHub(self.tag)
        self.publish(github)
        with self.assertRaisesRegex(ValueError, "latest.json"):
            publish_release.publish("owner/repo", self.tag, self.directory, "2026-05-06T07:08:10Z", github)

    def test_missing_or_empty_signature_fails_before_any_call(self):
        github = FakeGitHub(self.tag, exists=False)
        (self.directory / "JAIne-setup.exe.sig").unlink()
        with self.assertRaisesRegex(ValueError, "Missing signature"):
            self.publish(github)
        (self.directory / "JAIne-setup.exe.sig").write_text("\n", encoding="utf-8")
        with self.assertRaisesRegex(ValueError, "Empty signature"):
            self.publish(github)
        self.assertEqual(github.calls, [])

    def test_missing_input_or_checksum_fails(self):
        github = FakeGitHub(self.tag, exists=False)
        (self.directory / "jaine-windows-x64.zip.sha256").unlink()
        with self.assertRaisesRegex(ValueError, "Missing checksum"):
            self.publish(github)
        (self.directory / "jaine-windows-x64.zip.sha256").write_text(
            "{}  jaine-windows-x64.zip\n".format(digest_of(self.contents["jaine-windows-x64.zip"])), encoding="utf-8"
        )
        (self.directory / "JAIne.dmg").unlink()
        with self.assertRaisesRegex(ValueError, "Missing release input"):
            self.publish(github)
        self.assertEqual(github.calls, [])

    def test_invalid_pub_date_is_rejected(self):
        with self.assertRaisesRegex(ValueError, "pub date"):
            publish_release.publish("owner/repo", self.tag, self.directory, "2026-05-06 07:08:09", FakeGitHub(self.tag))

    def test_bad_checksum_and_access_error_do_not_create_release(self):
        github = FakeGitHub(self.tag, exists=False)
        archive = self.directory / "jaine-windows-x64.zip"
        archive.write_bytes(b"tampered")
        with self.assertRaisesRegex(ValueError, "checksum mismatch"):
            self.publish(github)
        self.assertEqual(github.calls, [])
        archive.write_bytes(self.contents["jaine-windows-x64.zip"])
        github.api_error = "forbidden"
        with self.assertRaisesRegex(ValueError, "forbidden"):
            self.publish(github)
        self.assertFalse(any(call[:2] == ["release", "create"] for call in github.calls))

    def test_upload_error_is_reported(self):
        github = FakeGitHub(self.tag)
        github.upload_error = "upload failed"
        with self.assertRaisesRegex(ValueError, "upload failed"):
            self.publish(github)

    def test_release_created_concurrently_is_reused(self):
        github = FakeGitHub(self.tag, exists=False)

        def gh(args):
            if args[:2] == ["release", "create"]:
                github.release = {"tag_name": self.tag, "assets": []}
                return subprocess.CompletedProcess(
                    args, 1, "", "a release with the same tag name already exists"
                )
            return github(args)

        self.assertEqual(self.publish(gh), 12)
        self.assertIn(self.name, github.contents)

    def test_successful_upload_must_still_be_visible(self):
        github = FakeGitHub(self.tag)

        def gh(args):
            if args[:2] == ["release", "upload"]:
                return subprocess.CompletedProcess(args, 0, "", "")
            return github(args)

        with self.assertRaisesRegex(ValueError, "missing after upload"):
            self.publish(gh)


if __name__ == "__main__":
    unittest.main()
