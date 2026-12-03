#!/usr/bin/env python3
"""Publish the tested JAIne release (agent archives, tray installers, latest.json) without
overwriting release assets.

The directory holds already downloaded artifacts under fixed names:
  jaine-macos-arm64.tar.gz + .sha256    jaine-windows-x64.zip + .sha256   (tested agent distributions)
  JAIne.dmg                             JAIne.app.tar.gz + .sig           JAIne-setup.exe + .sig
Each is published as <asset> and <asset>.sha256 under a versioned name; latest.json is created
here, byte-identical on a re-run. The .sig files are embedded in latest.json, not uploaded."""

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


# Fixed input names inside the artifact directory. The release workflow downloads the
# artifacts of the test jobs and the tray jobs into one directory with exactly these names.
# `sha256_required` inputs must come with a `<name>.sha256` made by the job that tested them;
# the others get their checksum from this script. `.sig` files are read, never uploaded.
AGENT_MACOS = "jaine-macos-arm64.tar.gz"
AGENT_WINDOWS = "jaine-windows-x64.zip"
TRAY_DMG = "JAIne.dmg"
TRAY_APP = "JAIne.app.tar.gz"
TRAY_APP_SIG = "JAIne.app.tar.gz.sig"
TRAY_EXE = "JAIne-setup.exe"
TRAY_EXE_SIG = "JAIne-setup.exe.sig"

# (input name, sha256 file required, release asset name for version V)
INPUTS = [
    (AGENT_MACOS, True, "jaine-agent-{v}-macos-arm64.tar.gz"),
    (AGENT_WINDOWS, True, "jaine-agent-{v}-windows-x64.zip"),
    (TRAY_DMG, False, "JAIne_{v}_aarch64.dmg"),
    (TRAY_APP, False, "JAIne_{v}_aarch64.app.tar.gz"),
    (TRAY_EXE, False, "JAIne_{v}_x64-setup.exe"),
]

TAG_PATTERN = re.compile(
    r"v(0|[1-9]\d*)\.(0|[1-9]\d*)\.(0|[1-9]\d*)"
    r"(?:-([0-9A-Za-z-]+(?:\.[0-9A-Za-z-]+)*))?"
    r"(?:\+[0-9A-Za-z-]+(?:\.[0-9A-Za-z-]+)*)?"
)
PUB_DATE_PATTERN = re.compile(r"\d{4}-\d{2}-\d{2}T\d{2}:\d{2}:\d{2}Z")


def read_signature(path):
    if not path.is_file():
        raise ValueError("Missing signature file: {}".format(path.name))
    signature = path.read_text(encoding="utf-8").strip()
    if not signature:
        raise ValueError("Empty signature file: {}".format(path.name))
    return signature


def download_url(repo, tag, name):
    return "https://github.com/{}/releases/download/{}/{}".format(repo, quote(tag, safe=""), quote(name, safe=""))


def latest_json(repo, tag, pub_date, signatures, names):
    """The updater manifest. Deterministic: sorted keys, fixed indent, trailing newline."""
    manifest = {
        "version": tag[1:],
        "pub_date": pub_date,
        "platforms": {
            "windows-x86_64": {
                "signature": signatures[TRAY_EXE],
                "url": download_url(repo, tag, names[TRAY_EXE]),
            },
            "darwin-aarch64": {
                "signature": signatures[TRAY_APP],
                "url": download_url(repo, tag, names[TRAY_APP]),
            },
        },
    }
    return json.dumps(manifest, indent=2, sort_keys=True) + "\n"


def publish(repo, tag, directory, pub_date, gh=run_gh):
    if not re.fullmatch(r"[A-Za-z0-9_.-]+/[A-Za-z0-9_.-]+", repo):
        raise ValueError("Invalid repository")
    match = TAG_PATTERN.fullmatch(tag)
    if not match:
        raise ValueError("Invalid release tag; expected a v-prefixed version")
    if not PUB_DATE_PATTERN.fullmatch(pub_date):
        raise ValueError("Invalid pub date; expected UTC RFC 3339, e.g. 2026-01-02T03:04:05Z")
    version = tag[1:]
    directory = Path(directory)

    # Everything is checked before anything is created or uploaded.
    sources = []
    for name, sha_required, release_name in INPUTS:
        source = directory / name
        if not source.is_file():
            raise ValueError("Missing release input: {}".format(name))
        digest = sha256(source)
        checksum_file = directory / (name + ".sha256")
        if checksum_file.is_file():
            if checksum_file.read_text(encoding="utf-8") != "{}  {}\n".format(digest, name):
                raise ValueError("Downloaded {} checksum mismatch".format(name))
        elif sha_required:
            raise ValueError("Missing checksum file: {}.sha256".format(name))
        sources.append((source, digest, release_name.format(v=version)))
    signatures = {name: read_signature(directory / (name + ".sig")) for name in (TRAY_APP, TRAY_EXE)}
    names = {name: release_name.format(v=version) for name, _, release_name in INPUTS}

    with tempfile.TemporaryDirectory(prefix="jaine-release-") as temp:
        files = []

        def add(asset):
            checksum = Path(str(asset) + ".sha256")
            checksum.write_text("{}  {}\n".format(sha256(asset), asset.name), encoding="utf-8", newline="\n")
            files.extend([(asset, sha256(asset)), (checksum, sha256(checksum))])

        for source, digest, release_name in sources:
            asset = Path(temp) / release_name
            shutil.copyfile(source, asset)
            if sha256(asset) != digest:
                raise ValueError("{} changed during release preparation".format(source.name))
            add(asset)
        manifest = Path(temp) / "latest.json"
        manifest.write_text(latest_json(repo, tag, pub_date, signatures, names), encoding="utf-8", newline="\n")
        add(manifest)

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
    parser.add_argument("--pub-date", required=True, help="tag commit time in UTC, e.g. 2026-01-02T03:04:05Z")
    args = parser.parse_args()
    try:
        uploaded = publish(args.repository, args.tag, args.directory, args.pub_date)
    except (OSError, ValueError, subprocess.SubprocessError) as error:
        parser.exit(1, "Release publication failed: {}\n".format(error))
    print("Release verified; {} missing asset(s) uploaded separately.".format(uploaded))


if __name__ == "__main__":
    main()
