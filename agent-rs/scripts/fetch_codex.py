#!/usr/bin/env python3
"""Fetch one pinned Codex CLI and its Apache licence for a distribution."""

import hashlib
from pathlib import Path
import platform
import shutil
import tempfile
import urllib.request

import fetch_copilot

VERSION = "rust-v0.169.0"
BASE = f"https://github.com/openai/codex/releases/download/{VERSION}/"
LICENSE_URL = f"https://raw.githubusercontent.com/openai/codex/{VERSION}/LICENSE"
LICENSE_HASH = "d17f227e4df5da1600391338865ce0f3055211760a36688f816941d58232d8dc"
TARGETS = {
    "macos-arm64": ("codex-aarch64-apple-darwin.tar.gz", "7f4c49c80bae1d0b4e347acfcdf11faa3475d87ae5e65a5eb1261d3c358145ee", "739cda86e15d30a6e2b40cf8dcbbfb988aaf48b305b27065573bb8e9fd41d002", "codex-aarch64-apple-darwin"),
    "windows-x64": ("codex-x86_64-pc-windows-msvc.exe", "ce1945eb440b5481ed1233ebaf32b7056ee7e4e452fa62ffe1cbfb26103cdee0", "ce1945eb440b5481ed1233ebaf32b7056ee7e4e452fa62ffe1cbfb26103cdee0", None),
}
WINDOWS_HELPERS = {
    "codex-command-runner.exe": ("codex-command-runner-x86_64-pc-windows-msvc.exe", "dbb8ac49c4b36d2de9977710b3400523f2336b7b326bcab7602108e88e0a69b0"),
    "codex-windows-sandbox-setup.exe": ("codex-windows-sandbox-setup-x86_64-pc-windows-msvc.exe", "885a1eda0640970c5aa03be7f3c540dc6f406915f7df2e7fee4b6a5e0fe30765"),
}
MAX_SIZE = 512 * 1024 * 1024


def download(url, path, expected, limit=MAX_SIZE):
    digest = hashlib.sha256()
    size = 0
    with urllib.request.urlopen(url, timeout=120) as source, path.open("xb") as output:
        while chunk := source.read(1024 * 1024):
            size += len(chunk)
            if size > limit:
                raise ValueError("Codex download exceeds size limit")
            digest.update(chunk)
            output.write(chunk)
    if digest.hexdigest() != expected:
        raise ValueError("Codex download SHA-256 mismatch")


def fetch(destination, target):
    if target not in TARGETS:
        raise ValueError("No verified Codex executable for target")
    destination = Path(destination).absolute()
    if destination.exists() or destination.is_symlink() or not destination.parent.is_dir():
        raise ValueError("Invalid Codex package destination")
    asset, archive_hash, binary_hash, member = TARGETS[target]
    with tempfile.TemporaryDirectory(prefix=".codex-", dir=destination.parent) as temp:
        root = Path(temp)
        archive = root / "download"
        package = root / "codex"
        (package / "bin").mkdir(parents=True)
        download(BASE + asset, archive, archive_hash)
        cli = package / "bin" / ("codex.exe" if target == "windows-x64" else "codex")
        if member:
            fetch_copilot._extract_tar(archive, member, cli)
        else:
            shutil.copyfile(archive, cli)
        if fetch_copilot._sha256_file(cli) != binary_hash:
            raise ValueError("Codex executable SHA-256 mismatch")
        if platform.system() != "Windows":
            cli.chmod(0o755)
        if target == "windows-x64":
            resources = package / "codex-resources"
            resources.mkdir()
            for name, (helper_asset, digest) in WINDOWS_HELPERS.items():
                download(BASE + helper_asset, resources / name, digest)
        download(LICENSE_URL, package / "LICENSE", LICENSE_HASH, 64 * 1024)
        package.rename(destination)
