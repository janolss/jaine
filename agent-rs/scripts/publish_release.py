#!/usr/bin/env python3
"""Publish the tested JAIne agent distribution without overwriting release assets."""

import argparse
import hashlib
import json
from pathlib import Path
import re
import shutil
import subprocess
import tempfile
from urllib.parse import quote


def sha256(path):
    digest = hashlib.sha256()
    with path.open("rb") as file:
        for chunk in iter(lambda: file.read(1024 * 1024), b""):
            digest.update(chunk)
    return digest.hexdigest()


def run_gh(args):
    return subprocess.run(["gh"] + args, capture_output=True, text=True)


def error_text(result):
    return (result.stderr or result.stdout or "gh exited with status {}".format(result.returncode)).strip()


def get_release(repo, tag, gh):
    result = gh(["api", "--include", "repos/{}/releases/tags/{}".format(repo, quote(tag, safe=""))])
    status = re.match(r"HTTP/\S+ (\d{3})\b", result.stdout)
    if result.returncode:
        if status and status.group(1) == "404":
            return None
        raise ValueError("Could not read release: {}".format(error_text(result)))
    if not status or status.group(1) != "200":
        raise ValueError("Unexpected GitHub release response")
    separator = re.search(r"\r?\n\r?\n", result.stdout)
    if not separator:
        raise ValueError("Invalid GitHub release response")
    release = json.loads(result.stdout[separator.end():])
    if not isinstance(release, dict) or release.get("tag_name") != tag or not isinstance(release.get("assets"), list):
        raise ValueError("GitHub release has invalid tag or assets")
    return release


def missing_assets(release, files):
    missing = []
    for file, digest in files:
        matches = [asset for asset in release["assets"] if asset.get("name") == file.name]
        if len(matches) > 1:
            raise ValueError("Duplicate release asset: {}".format(file.name))
        if not matches:
            missing.append(file)
        elif matches[0].get("state") != "uploaded" or matches[0].get("digest") != "sha256:" + digest:
            raise ValueError("Existing release asset does not match local SHA-256: {}".format(file.name))
    return missing


def publish(repo, tag, directory, gh=run_gh):
    if not re.fullmatch(r"[A-Za-z0-9_.-]+/[A-Za-z0-9_.-]+", repo):
        raise ValueError("Invalid repository")
    match = re.fullmatch(
        r"v(0|[1-9]\d*)\.(0|[1-9]\d*)\.(0|[1-9]\d*)"
        r"(?:-([0-9A-Za-z-]+(?:\.[0-9A-Za-z-]+)*))?"
        r"(?:\+[0-9A-Za-z-]+(?:\.[0-9A-Za-z-]+)*)?",
        tag,
    )
    if not match:
        raise ValueError("Invalid release tag; expected a v-prefixed version")
    directory = Path(directory)
    original = directory / "jaine-macos-arm64.tar.gz"
    digest = sha256(original)
    expected_checksum = "{}  {}\n".format(digest, original.name)
    if (directory / (original.name + ".sha256")).read_text(encoding="utf-8") != expected_checksum:
        raise ValueError("Downloaded distribution checksum mismatch")

    with tempfile.TemporaryDirectory(prefix="jaine-release-") as temp:
        asset = Path(temp) / "jaine-agent-{}-macos-arm64.tar.gz".format(tag[1:])
        shutil.copyfile(original, asset)
        if sha256(asset) != digest:
            raise ValueError("Distribution changed during release preparation")
        checksum = Path(str(asset) + ".sha256")
        checksum.write_text("{}  {}\n".format(digest, asset.name), encoding="utf-8")
        files = [(asset, digest), (checksum, sha256(checksum))]

        release = get_release(repo, tag, gh)
        if release is None:
            args = ["release", "create", tag] + [str(file) for file, _ in files]
            args += ["--repo", repo, "--verify-tag", "--generate-notes"]
            if match.group(4):
                args.append("--prerelease")
            created = gh(args)
            if created.returncode and "release with the same tag name already exists" not in error_text(created).lower():
                raise ValueError("Could not create release: {}".format(error_text(created)))
            release = get_release(repo, tag, gh)
            if release is None:
                raise ValueError("Release could not be found after creation")

        missing = missing_assets(release, files)
        if missing:
            result = gh(["release", "upload", tag] + [str(file) for file in missing] + ["--repo", repo])
            if result.returncode:
                raise ValueError("Could not upload release assets: {}".format(error_text(result)))

        verified = get_release(repo, tag, gh)
        if verified is None or missing_assets(verified, files):
            raise ValueError("Release assets are missing after upload")
        return len(missing)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("repository")
    parser.add_argument("tag")
    parser.add_argument("directory", type=Path)
    args = parser.parse_args()
    try:
        uploaded = publish(args.repository, args.tag, args.directory)
    except (OSError, ValueError, subprocess.SubprocessError) as error:
        parser.exit(1, "Release publication failed: {}\n".format(error))
    print("Release verified; {} missing asset(s) uploaded separately.".format(uploaded))


if __name__ == "__main__":
    main()
