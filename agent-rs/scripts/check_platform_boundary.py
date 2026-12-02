#!/usr/bin/env python3
"""L3 gate: operating-system details stay inside `agent-rs/src/platform`.

Production code outside the platform layer must not use `libc`, `std::os::unix`,
`std::os::windows` or `cfg(unix)`/`cfg(windows)`. These are not checked:

- everything in `src/platform/` (that is where they belong),
- `*_tests.rs` files, `integration_tests.rs` and `test_support.rs`,
- `#[cfg(test)] mod name { ... }` blocks,
- the files in `ALLOWLIST`, each with the reason it is still there.
"""

import argparse
from pathlib import Path
import re
import sys

SRC = Path(__file__).resolve().parent.parent / "src"
PATTERN = re.compile(r"libc::|std::os::(?:unix|windows)|cfg\((?:unix|windows|not\(unix\))")
# Paths relative to src, with posix separators. Remove an entry when its track has landed.
ALLOWLIST = {
    "setup.rs": "interactive setup (track F) still has its own terminal and permission code",
    "doctor.rs": "executable_file checks permission bits itself (to move into the platform layer)",
}


def is_exempt(relative):
    return (relative.startswith("platform/")
            or relative.endswith("_tests.rs")
            or relative in ("integration_tests.rs", "test_support.rs")
            or relative in ALLOWLIST)


def production_lines(text):
    """The lines outside `#[cfg(test)] mod ... { }` blocks, as (number, line)."""
    lines = text.splitlines()
    depth = None  # brace depth inside a test module being skipped
    pending = False  # saw `#[cfg(test)]`, waiting for the item it applies to
    for number, line in enumerate(lines, 1):
        if depth is not None:
            depth += line.count("{") - line.count("}")
            if depth <= 0:
                depth = None
            continue
        if re.match(r"\s*#\[cfg\(test\)\]", line):
            pending = True
            continue
        if pending and re.match(r"\s*(?:pub(?:\([a-z]+\))?\s+)?mod\s+\w+\s*\{", line):
            depth = line.count("{") - line.count("}")
            pending = False
            if depth <= 0:
                depth = None
            continue
        if pending and not line.strip().startswith("#["):
            pending = False
        yield number, line


def violations(src=SRC):
    src = Path(src)
    found = []
    for path in sorted(src.rglob("*.rs")):
        relative = path.relative_to(src).as_posix()
        if is_exempt(relative):
            continue
        for number, line in production_lines(path.read_text(encoding="utf-8")):
            if PATTERN.search(line):
                found.append("{}:{}: {}".format(relative, number, line.strip()))
    return found


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("src", nargs="?", type=Path, default=SRC)
    found = violations(parser.parse_args().src)
    if found:
        print("OS-specific code outside agent-rs/src/platform:", file=sys.stderr)
        print("\n".join(found), file=sys.stderr)
        sys.exit(1)
    print("No OS-specific code outside the platform layer")


if __name__ == "__main__":
    main()
