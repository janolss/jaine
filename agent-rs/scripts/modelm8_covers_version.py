#!/usr/bin/env python3
"""Tell CI whether the pinned modelM8 package exists for this host and covers this JAIne version.

A new JAIne version cannot be bundled before modelM8 has released a package that declares it in
`compatibility`, and a new platform cannot be bundled before modelM8 publishes a package for it.
CI jobs use the answer to skip the distribution steps (with a warning) until then. The release
workflow does not use this script: a release must fail instead.

Prints `covered=true` or `covered=false` (also appended to $GITHUB_OUTPUT when set).
"""

import os
from pathlib import Path
import sys
import tempfile

import fetch_modelm8
import platforms

NOT_COVERED = ("does not cover this JAIne version", "No verified modelM8 release configured")


def check(target, lock_path=fetch_modelm8.LOCK_PATH, fetch=fetch_modelm8.fetch):
    """True if the package is available and covers this version; False if it is not yet."""
    try:
        lock = fetch_modelm8.load_lock(lock_path, target)
        with tempfile.TemporaryDirectory() as temp:
            fetch(lock, Path(temp) / "modelm8")
    except ValueError as error:
        if any(text in str(error) for text in NOT_COVERED):
            print("::warning::modelM8 is not ready for {}: {}".format(target, error))
            return False
        raise
    return True


def main():
    import platform

    target = platforms.target_for_host(platform.system(), platform.machine())
    if target is None:
        raise SystemExit("Unsupported host")
    line = "covered={}".format("true" if check(target) else "false")
    print(line)
    output = os.environ.get("GITHUB_OUTPUT")
    if output:
        with open(output, "a", encoding="utf-8") as file:
            file.write(line + "\n")


if __name__ == "__main__":
    sys.exit(main())
