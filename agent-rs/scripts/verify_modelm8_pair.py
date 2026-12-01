#!/usr/bin/env python3
"""Check that the agent works with a modelM8 package that JAIne does not pin yet.

modelM8's CI runs this from the JAIne revision its package declares, on a
directory holding only `bin/jaine-agent` and `modelm8/`. A complete
distribution is checked by verify_distribution.py instead.
"""

import argparse
import json
from pathlib import Path

import verify_distribution


def verify(directory):
    directory = Path(directory).resolve(strict=True)
    with (directory / "modelm8" / "manifest.json").open(encoding="utf-8") as file:
        version = json.load(file)["version"]
    verify_distribution.verify_agent_with_modelm8(directory, version, copilot=False)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("directory", type=Path)
    args = parser.parse_args()
    verify(args.directory)
    print("Agent and modelM8 integration test passed")


if __name__ == "__main__":
    main()
