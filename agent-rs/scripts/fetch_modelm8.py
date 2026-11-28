#!/usr/bin/env python3
"""Download the pinned modelM8 release and verify it before extraction."""

import argparse
import hashlib
import json
import os
from pathlib import Path
import re
import subprocess
import tempfile
import urllib.request

LOCK_PATH = Path(__file__).resolve().parent.parent / "modelm8.lock.json"


def load_lock(path):
    with path.open(encoding="utf-8") as file:
        lock = json.load(file)
    if not isinstance(lock, dict):
        raise ValueError("Invalid modelM8 lock file")
    version = lock.get("version")
    if not isinstance(version, str) or not re.fullmatch(r"\d+\.\d+\.\d+", version):
        raise ValueError("Invalid modelM8 version in lock file")
    if (
        lock.get("repository") != "janolss/modelM8"
        or lock.get("target") != "macos-arm64"
        or lock.get("releaseTag") != "v" + version
        or lock.get("asset") != "modelm8-{}-macos-arm64.tar.gz".format(version)
        or not isinstance(lock.get("sha256"), str)
        or not re.fullmatch(r"[0-9a-f]{64}", lock["sha256"])
    ):
        raise ValueError("Invalid modelM8 release metadata in lock file")
    return lock


def validate_manifest(package, lock):
    try:
        with (package / "manifest.json").open(encoding="utf-8") as file:
            manifest = json.load(file)
    except (OSError, UnicodeError, json.JSONDecodeError) as error:
        raise ValueError("Cannot read modelM8 manifest: {}".format(error)) from error
    if not isinstance(manifest, dict):
        raise ValueError("Invalid modelM8 manifest: expected an object")

    for field, expected in (
        ("name", "modelM8"),
        ("version", lock["version"]),
        ("build", lock["releaseTag"]),
        ("target", lock["target"]),
    ):
        if manifest.get(field) != expected:
            raise ValueError("modelM8 manifest {} does not match {}".format(field, expected))
    mcp = manifest.get("mcp")
    transports = mcp.get("transports") if isinstance(mcp, dict) else None
    if not isinstance(transports, list) or "stdio" not in transports:
        raise ValueError("modelM8 manifest does not declare STDIO transport")


def fetch(lock, destination):
    destination = Path(destination).absolute()
    if destination.exists() or destination.is_symlink():
        raise FileExistsError("Destination already exists: {}".format(destination))
    if not destination.parent.is_dir():
        raise ValueError("Destination parent does not exist: {}".format(destination.parent))

    url = "https://github.com/{}/releases/download/{}/{}".format(
        lock["repository"], lock["releaseTag"], lock["asset"]
    )
    with tempfile.TemporaryDirectory(prefix=".modelm8-", dir=destination.parent) as temp:
        archive = Path(temp) / "package.tar.gz"
        digest = hashlib.sha256()
        with urllib.request.urlopen(url, timeout=60) as response, archive.open("wb") as file:
            while True:
                chunk = response.read(1024 * 1024)
                if not chunk:
                    break
                digest.update(chunk)
                file.write(chunk)
        if digest.hexdigest() != lock["sha256"]:
            raise ValueError("modelM8 archive SHA-256 does not match the lock file")

        unpacked = Path(temp) / "unpacked"
        unpacked.mkdir()
        subprocess.run(["tar", "-xzf", str(archive), "-C", str(unpacked)], check=True)
        package = unpacked / "modelm8"
        validate_manifest(package, lock)
        launcher = package / "bin" / "modelm8"
        if not launcher.is_file() or not os.access(launcher, os.X_OK):
            raise ValueError("Verified modelM8 archive has no executable launcher")
        package.rename(destination)
    return destination / "bin" / "modelm8"


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("destination", type=Path, help="New directory for the extracted package")
    args = parser.parse_args()
    try:
        launcher = fetch(load_lock(LOCK_PATH), args.destination)
    except (OSError, ValueError, subprocess.SubprocessError) as error:
        parser.exit(1, "modelM8 download failed: {}\n".format(error))
    print(launcher)


if __name__ == "__main__":
    main()
