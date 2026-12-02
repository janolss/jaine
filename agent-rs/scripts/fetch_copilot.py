#!/usr/bin/env python3
"""Package the verified, unmodified Copilot CLI and its license for one target."""

import argparse
import hashlib
from pathlib import Path
import platform
import shutil
import sys
import tarfile
import tempfile
import urllib.request
import zipfile

sys.path.insert(0, str(Path(__file__).resolve().parent))
import platforms  # noqa: E402

BASE_URL = "https://github.com/github/copilot-cli/releases/download/v1.0.117/"
# Kept for verify_distribution.py, which still compares against the macOS values (track I2
# switches it to the target table).
CLI_SHA256 = platforms.TARGETS["macos-arm64"]["copilot_cli_sha256"]
ARCHIVE_SHA256 = platforms.TARGETS["macos-arm64"]["copilot_archive_sha256"]
LICENSE_SHA256 = "c694e2d9b3f3bb40704ca9bdc823dc90269999ab4c013dfd8a52c407046074b4"
LICENSE = Path(__file__).resolve().parent.parent / "third-party/copilot-cli-LICENSE.md"
MAX_SIZE = 512 * 1024 * 1024


def _sha256_file(path):
    digest = hashlib.sha256()
    with path.open("rb") as file:
        while True:
            chunk = file.read(1024 * 1024)
            if not chunk:
                break
            digest.update(chunk)
    return digest.hexdigest()


def _extract_tar(archive, member, cli):
    with tarfile.open(archive, "r:gz") as source:
        members = source.getmembers()
        if (len(members) != 1 or members[0].name != member
                or not members[0].isfile() or not 0 < members[0].size <= MAX_SIZE):
            raise ValueError("Unexpected Copilot archive contents")
        data = source.extractfile(members[0])
        if data is None:
            raise ValueError("Missing Copilot executable")
        with data, cli.open("xb") as file:
            shutil.copyfileobj(data, file, 1024 * 1024)


def _extract_zip(archive, member, cli):
    with zipfile.ZipFile(archive) as source:
        infos = source.infolist()
        if (len(infos) != 1 or infos[0].filename != member or infos[0].is_dir()
                or not 0 < infos[0].file_size <= MAX_SIZE
                or (infos[0].external_attr >> 28) not in (0, 8)):
            raise ValueError("Unexpected Copilot archive contents")
        with source.open(infos[0]) as data, cli.open("xb") as file:
            shutil.copyfileobj(data, file, 1024 * 1024)


def default_target():
    return platforms.target_for_host(platform.system(), platform.machine())


def fetch(destination, target="macos-arm64"):
    entry = platforms.TARGETS.get(target)
    if entry is None or not entry["copilot_asset"] or not entry["copilot_archive_sha256"] \
            or not entry["copilot_cli_sha256"]:
        raise ValueError(f"No verified Copilot CLI for target {target}")
    destination = Path(destination).absolute()
    if destination.exists() or destination.is_symlink() or not destination.parent.is_dir():
        raise ValueError("Invalid Copilot package destination")
    license_data = LICENSE.read_bytes()
    if hashlib.sha256(license_data).hexdigest() != LICENSE_SHA256:
        raise ValueError("Copilot license SHA-256 mismatch")
    member = entry["copilot_member"]
    with tempfile.TemporaryDirectory(prefix=".copilot-", dir=destination.parent) as temp:
        root = Path(temp)
        archive = root / "archive"
        digest = hashlib.sha256()
        size = 0
        with urllib.request.urlopen(BASE_URL + entry["copilot_asset"], timeout=120) as response, \
                archive.open("wb") as file:
            while True:
                chunk = response.read(1024 * 1024)
                if not chunk:
                    break
                size += len(chunk)
                if size > MAX_SIZE:
                    raise ValueError("Copilot archive exceeds size limit")
                digest.update(chunk)
                file.write(chunk)
        if digest.hexdigest() != entry["copilot_archive_sha256"]:
            raise ValueError("Copilot archive SHA-256 mismatch")
        package = root / "copilot"
        (package / "bin").mkdir(parents=True)
        cli = package / "bin" / member
        if entry["archive"] == "zip":
            _extract_zip(archive, member, cli)
        else:
            _extract_tar(archive, member, cli)
        if _sha256_file(cli) != entry["copilot_cli_sha256"]:
            raise ValueError("Copilot executable SHA-256 mismatch")
        if platform.system() != "Windows":
            cli.chmod(0o755)
        (package / "LICENSE.md").write_bytes(license_data)
        package.rename(destination)


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("destination", help="directory to create (copilot/ package)")
    parser.add_argument("--target", default=default_target(),
                        help="target name from platforms.py (default: this host)")
    args = parser.parse_args(argv)
    if args.target is None:
        parser.error("this host is not a known target; pass --target")
    fetch(args.destination, args.target)


if __name__ == "__main__":
    main()
