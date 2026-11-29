#!/usr/bin/env python3
"""Package the verified, unmodified Copilot CLI and its license."""

import hashlib
from pathlib import Path
import shutil
import tarfile
import tempfile
import urllib.request

URL = "https://github.com/github/copilot-cli/releases/download/v1.0.117/copilot-darwin-arm64.tar.gz"
ARCHIVE_SHA256 = "081e8b48ef046c7a1d1c1f3178fa0260998c2848fa720b600a27f24840e4f8bc"
CLI_SHA256 = "154302a5260fa6970b9ff5e887bf3fbc37b42363ac2ba8a9b8ecd99ed261a13a"
LICENSE_SHA256 = "c694e2d9b3f3bb40704ca9bdc823dc90269999ab4c013dfd8a52c407046074b4"
LICENSE = Path(__file__).resolve().parent.parent / "third-party/copilot-cli-LICENSE.md"
MAX_SIZE = 512 * 1024 * 1024


def fetch(destination):
    destination = Path(destination).absolute()
    if destination.exists() or destination.is_symlink() or not destination.parent.is_dir():
        raise ValueError("Invalid Copilot package destination")
    license_data = LICENSE.read_bytes()
    if hashlib.sha256(license_data).hexdigest() != LICENSE_SHA256:
        raise ValueError("Copilot license SHA-256 mismatch")
    with tempfile.TemporaryDirectory(prefix=".copilot-", dir=destination.parent) as temp:
        root = Path(temp)
        archive = root / "archive.tar.gz"
        digest = hashlib.sha256()
        size = 0
        with urllib.request.urlopen(URL, timeout=120) as response, archive.open("wb") as file:
            while True:
                chunk = response.read(1024 * 1024)
                if not chunk:
                    break
                size += len(chunk)
                if size > MAX_SIZE:
                    raise ValueError("Copilot archive exceeds size limit")
                digest.update(chunk)
                file.write(chunk)
        if digest.hexdigest() != ARCHIVE_SHA256:
            raise ValueError("Copilot archive SHA-256 mismatch")
        package = root / "copilot"
        (package / "bin").mkdir(parents=True)
        cli = package / "bin/copilot"
        with tarfile.open(archive, "r:gz") as source:
            members = source.getmembers()
            if (len(members) != 1 or members[0].name != "copilot"
                    or not members[0].isfile() or not 0 < members[0].size <= MAX_SIZE):
                raise ValueError("Unexpected Copilot archive contents")
            data = source.extractfile(members[0])
            if data is None:
                raise ValueError("Missing Copilot executable")
            with data, cli.open("xb") as file:
                shutil.copyfileobj(data, file, 1024 * 1024)
        digest = hashlib.sha256()
        with cli.open("rb") as file:
            while True:
                chunk = file.read(1024 * 1024)
                if not chunk:
                    break
                digest.update(chunk)
        if digest.hexdigest() != CLI_SHA256:
            raise ValueError("Copilot executable SHA-256 mismatch")
        cli.chmod(0o755)
        (package / "LICENSE.md").write_bytes(license_data)
        package.rename(destination)
