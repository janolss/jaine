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
AGENT_MANIFEST = LOCK_PATH.parent / "Cargo.toml"
TARGETS = ("macos-arm64", "linux-x64")


def load_lock(path, target="macos-arm64"):
    with path.open(encoding="utf-8") as file:
        lock = json.load(file)
    if not isinstance(lock, dict):
        raise ValueError("Invalid modelM8 lock file")
    version = lock.get("version")
    if not isinstance(version, str) or not re.fullmatch(r"\d+\.\d+\.\d+", version):
        raise ValueError("Invalid modelM8 version in lock file")
    if target not in TARGETS:
        raise ValueError("Unsupported modelM8 target: {}".format(target))
    if lock.get("repository") != "janolss/modelM8" or lock.get("releaseTag") != "v" + version:
        raise ValueError("Invalid modelM8 release metadata in lock file")
    platforms = lock.get("platforms", {})
    if not isinstance(platforms, dict) or set(platforms) - {"linux-x64"}:
        raise ValueError("Invalid modelM8 platforms in lock file")
    if target == "macos-arm64":
        entry = lock
    else:
        entry = platforms.get(target)
        if entry is None:
            raise ValueError("No verified modelM8 release configured for {}".format(target))
    if (
        not isinstance(entry, dict)
        or (target == "macos-arm64" and entry.get("target") != target)
        or entry.get("asset") != "modelm8-{}-{}.tar.gz".format(version, target)
        or not isinstance(entry.get("sha256"), str)
        or not re.fullmatch(r"[0-9a-f]{64}", entry["sha256"])
    ):
        raise ValueError("Invalid modelM8 release metadata for {} in lock file".format(target))
    return {
        "repository": lock["repository"], "version": version,
        "releaseTag": lock["releaseTag"], "target": target,
        "asset": entry["asset"], "sha256": entry["sha256"],
    }


def agent_version():
    text = AGENT_MANIFEST.read_text(encoding="utf-8")
    package = re.search(r"(?ms)^\[package\]\s*\n(.*?)(?=^\[|\Z)", text)
    versions = re.findall(r'(?m)^version\s*=\s*"([^"]+)"\s*$', package.group(1) if package else "")
    if len(versions) != 1 or not re.fullmatch(r"(?:0|[1-9][0-9]*)\.(?:0|[1-9][0-9]*)\.(?:0|[1-9][0-9]*)", versions[0]):
        raise ValueError("Cannot determine exact JAIne package version")
    return versions[0]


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
    if (not isinstance(transports, list) or "stdio" not in transports
            or any(not isinstance(transport, str) for transport in transports)):
        raise ValueError("modelM8 manifest does not declare STDIO transport")
    compatibility = manifest.get("compatibility")
    if not isinstance(compatibility, dict):
        raise ValueError("Invalid modelM8 manifest compatibility")
    additional = compatibility.get("additionalJaine", [])
    if not isinstance(additional, list):
        raise ValueError("Invalid modelM8 manifest compatibility")
    matched = False
    required = "=" + agent_version()
    for entry in [compatibility] + additional:
        if not isinstance(entry, dict):
            raise ValueError("Invalid modelM8 manifest compatibility")
        constraint, revision = entry.get("jaine"), entry.get("jaineRevision")
        if (not isinstance(constraint, str) or not re.fullmatch(
                r"=(?:0|[1-9][0-9]*)\.(?:0|[1-9][0-9]*)\.(?:0|[1-9][0-9]*)", constraint)
                or not isinstance(revision, str) or not re.fullmatch(r"[0-9a-f]{40}", revision)):
            raise ValueError("Invalid modelM8 manifest compatibility")
        matched |= constraint == required
    if not matched:
        raise ValueError("modelM8 manifest does not cover this JAIne version")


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
    parser.add_argument("--target", choices=TARGETS, default="macos-arm64",
                        help="Package target (default: macos-arm64)")
    args = parser.parse_args()
    try:
        launcher = fetch(load_lock(LOCK_PATH, args.target), args.destination)
    except (OSError, ValueError, subprocess.SubprocessError) as error:
        parser.exit(1, "modelM8 download failed: {}\n".format(error))
    print(launcher)


if __name__ == "__main__":
    main()
