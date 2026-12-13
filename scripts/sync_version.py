#!/usr/bin/env python3
"""Keep the agent, tray and plugin versions equal (the agent's Cargo.toml is the source).

    python3 scripts/sync_version.py                        write the agent version into the tray files
    python3 scripts/sync_version.py --check                exit 1 and list differences
    python3 scripts/sync_version.py --check --tag vX.Y.Z   also require the tag to be "v" + version

Files: agent-rs/Cargo.toml, tray/package.json, tray/src-tauri/Cargo.toml,
tray/src-tauri/Cargo.lock (the jaine-tray entry), tray/src-tauri/tauri.conf.json,
plugin/pom.xml and the plugin's META-INF/MANIFEST.MF.
Only the version text is replaced; the rest of each file stays byte for byte.
"""

import argparse
from pathlib import Path
import re
import sys

SEMVER = re.compile(
    r"(0|[1-9]\d*)\.(0|[1-9]\d*)\.(0|[1-9]\d*)"
    r"(?:-[0-9A-Za-z-]+(?:\.[0-9A-Za-z-]+)*)?(?:\+[0-9A-Za-z-]+(?:\.[0-9A-Za-z-]+)*)?"
)

# Each pattern has the version in group 2.
CARGO_PACKAGE = re.compile(r'(?m)(^\[package\]\n(?:[^\[\n].*\n|\n)*?version = ")([^"]*)(")')
AGENT = "agent-rs/Cargo.toml"
TARGETS = [
    ("tray/package.json", re.compile(r'(?m)^(  "version": ")([^"]*)(")')),
    ("tray/src-tauri/Cargo.toml", CARGO_PACKAGE),
    ("tray/src-tauri/Cargo.lock", re.compile(r'(\[\[package\]\]\nname = "jaine-tray"\nversion = ")([^"]*)(")')),
    ("tray/src-tauri/tauri.conf.json", re.compile(r'(?m)^(  "version": ")([^"]*)(")')),
    ("plugin/pom.xml", re.compile(r'(<artifactId>jaine</artifactId>\s*<version>)([^<]*)(<)')),
    ("plugin/src/main/resources/META-INF/MANIFEST.MF", re.compile(r'(?m)^(Bundle-Version: )([^\r\n]*)()')),
]


def read(root, relative):
    with (Path(root) / relative).open("r", encoding="utf-8", newline="") as file:
        return file.read()


def find(text, pattern, relative):
    match = pattern.search(text)
    if not match:
        raise ValueError("{}: no version found".format(relative))
    return match


def agent_version(root):
    version = find(read(root, AGENT), CARGO_PACKAGE, AGENT).group(2)
    if not SEMVER.fullmatch(version):
        raise ValueError("{}: {!r} is not a semantic version".format(AGENT, version))
    return version


def versions(root):
    found = {AGENT: agent_version(root)}
    for relative, pattern in TARGETS:
        found[relative] = find(read(root, relative), pattern, relative).group(2)
    return found


def differences(root):
    """Lines describing every file whose version differs from the agent's."""
    found = versions(root)
    expected = found[AGENT]
    return [
        "{}: {} (agent-rs/Cargo.toml has {})".format(path, version, expected)
        for path, version in found.items()
        if version != expected
    ]


def sync(root):
    """Write the agent version into the other files; return the paths that changed."""
    expected = agent_version(root)
    changed = []
    for relative, pattern in TARGETS:
        text = read(root, relative)
        match = find(text, pattern, relative)
        if match.group(2) != expected:
            new = text[:match.start(2)] + expected + text[match.end(2):]
            with (Path(root) / relative).open("w", encoding="utf-8", newline="") as file:
                file.write(new)
            changed.append(relative)
    return changed


def check_tag(root, tag):
    version = agent_version(root)
    if tag != "v" + version:
        return "Release tag {} does not match agent version {} (expected v{})".format(tag, version, version)
    return None


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("--check", action="store_true", help="do not write; exit 1 if the versions differ")
    parser.add_argument("--tag", help="fail unless the tag equals v<agent version>")
    parser.add_argument("--root", type=Path, default=Path(__file__).resolve().parents[1], help=argparse.SUPPRESS)
    args = parser.parse_args(argv)
    try:
        problems = []
        if args.check:
            problems = differences(args.root)
        else:
            for path in sync(args.root):
                print("updated {}".format(path))
        if args.tag:
            problem = check_tag(args.root, args.tag)
            if problem:
                problems.append(problem)
        if problems:
            for line in problems:
                print(line, file=sys.stderr)
            return 1
        if args.check:
            print("versions agree: {}".format(agent_version(args.root)))
    except (OSError, ValueError) as error:
        print("sync_version: {}".format(error), file=sys.stderr)
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(main())
