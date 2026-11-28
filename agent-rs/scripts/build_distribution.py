#!/usr/bin/env python3
"""Build a macOS ARM64 agent distribution with the pinned modelM8 release."""

import argparse
from pathlib import Path
import platform
import shutil
import subprocess
import tempfile

import fetch_modelm8

AGENT_DIR = Path(__file__).resolve().parent.parent
TARGET = "aarch64-apple-darwin"


def build(destination):
    destination = Path(destination).absolute()
    if destination.exists() or destination.is_symlink():
        raise FileExistsError("Destination already exists: {}".format(destination))
    if not destination.parent.is_dir():
        raise ValueError("Destination parent does not exist: {}".format(destination.parent))
    if platform.system() != "Darwin" or platform.machine() != "arm64":
        raise ValueError("Building this distribution requires macOS ARM64")

    lock = fetch_modelm8.load_lock(fetch_modelm8.LOCK_PATH)
    with tempfile.TemporaryDirectory(prefix=".jaine-dist-", dir=destination.parent) as temp:
        distribution = Path(temp) / "jaine"
        distribution.mkdir()
        fetch_modelm8.fetch(lock, distribution / "modelm8")
        target_dir = AGENT_DIR / "target"
        subprocess.run(
            ["cargo", "build", "--locked", "--release", "--target", TARGET,
             "--target-dir", str(target_dir)],
            cwd=AGENT_DIR,
            check=True,
        )
        bin_dir = distribution / "bin"
        bin_dir.mkdir()
        shutil.copy2(target_dir / TARGET / "release" / "jaine-agent", bin_dir / "jaine-agent")
        shutil.copy2(AGENT_DIR / ".env.example", bin_dir / ".env.example")
        shutil.copy2(fetch_modelm8.LOCK_PATH, distribution / "modelm8.lock.json")
        shutil.copy2(AGENT_DIR / "DISTRIBUTION.md", distribution / "README.md")
        distribution.rename(destination)
    return destination


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("destination", type=Path, help="New directory for the distribution")
    args = parser.parse_args()
    try:
        result = build(args.destination)
    except (OSError, ValueError, subprocess.SubprocessError) as error:
        parser.exit(1, "Distribution build failed: {}\n".format(error))
    print(result)


if __name__ == "__main__":
    main()
