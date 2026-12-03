#!/usr/bin/env python3
"""Download the pinned modelM8 release and verify it before extraction."""

import argparse
import hashlib
import json
import os
import posixpath
from pathlib import Path
import re
import stat
import tarfile
import tempfile
import urllib.request
import zipfile

import platforms

LOCK_PATH = Path(__file__).resolve().parent.parent / "modelm8.lock.json"
AGENT_MANIFEST = LOCK_PATH.parent / "Cargo.toml"
TARGETS = tuple(platforms.TARGETS)
# The top-level lock fields describe macOS arm64; every other target lives under `platforms`.
TOP_LEVEL_TARGET = "macos-arm64"
LOCK_PLATFORMS = frozenset({"windows-x64", "windows-arm64", "macos-x64", "linux-x64"})
MAX_UNPACKED_BYTES = 1024 ** 3
PACKAGE_DIR = "modelm8"


def load_lock(path, target=TOP_LEVEL_TARGET):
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
    platforms_lock = lock.get("platforms", {})
    if not isinstance(platforms_lock, dict) or set(platforms_lock) - LOCK_PLATFORMS:
        raise ValueError("Invalid modelM8 platforms in lock file")
    if target == TOP_LEVEL_TARGET:
        entry = lock
    else:
        entry = platforms_lock.get(target)
        if entry is None:
            raise ValueError("No verified modelM8 release configured for {}".format(target))
    if (
        not isinstance(entry, dict)
        or (target == TOP_LEVEL_TARGET and entry.get("target") != target)
        or entry.get("asset") != "modelm8-{}-{}.{}".format(
            version, target, platforms.TARGETS[target]["archive"])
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


def validate_launch(launch):
    """Check the shape of the optional manifest field `launch` (program, args, env)."""
    if not isinstance(launch, dict) or set(launch) - {"program", "args", "env"}:
        raise ValueError("Invalid modelM8 manifest launch")
    program = launch.get("program")
    if (not isinstance(program, str) or not program or "\0" in program
            or program.startswith(("/", "\\")) or re.match(r"^[A-Za-z]:", program)
            or ".." in re.split(r"[/\\]", program)):
        raise ValueError("Invalid modelM8 manifest launch program")
    args = launch.get("args", [])
    if not isinstance(args, list) or any(not isinstance(arg, str) for arg in args):
        raise ValueError("Invalid modelM8 manifest launch args")
    env = launch.get("env", {})
    if not isinstance(env, dict) or any(
            not isinstance(key, str) or not isinstance(value, str) for key, value in env.items()):
        raise ValueError("Invalid modelM8 manifest launch env")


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
    if "launch" in manifest:
        validate_launch(manifest["launch"])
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


def _member_parts(name):
    """Validated path components of an archive member below the package directory."""
    if (not isinstance(name, str) or not name or "\0" in name or "\\" in name or ":" in name
            or name.startswith("/")):
        raise ValueError("Unsafe path in modelM8 archive: {!r}".format(name))
    parts = name[:-1].split("/") if name.endswith("/") else name.split("/")
    if any(part in ("", ".", "..") for part in parts) or parts[0] != PACKAGE_DIR:
        raise ValueError("Unsafe path in modelM8 archive: {!r}".format(name))
    return parts


class _Unpacker:
    """Writes verified members below `root`, enforcing the safety rules and the size limit."""

    def __init__(self, root):
        self.root = root
        self.seen = set()
        self.total = 0
        self.links = []

    def add(self, name, is_dir, executable, size, opener):
        parts = _member_parts(name)
        key = tuple(part.casefold() for part in parts)
        if key in self.seen:
            raise ValueError("Duplicate path in modelM8 archive: {!r}".format(name))
        self.seen.add(key)
        if size > MAX_UNPACKED_BYTES - self.total:
            raise ValueError("modelM8 archive unpacks to more than the size limit")
        target = self.root.joinpath(*parts)
        if is_dir:
            target.mkdir(parents=True, exist_ok=True)
            return
        target.parent.mkdir(parents=True, exist_ok=True)
        descriptor = os.open(str(target), os.O_WRONLY | os.O_CREAT | os.O_EXCL | getattr(os, "O_BINARY", 0),
                             0o755 if executable else 0o644)
        with os.fdopen(descriptor, "wb") as out, opener() as source:
            while True:
                chunk = source.read(1024 * 1024)
                if not chunk:
                    break
                self.total += len(chunk)
                if self.total > MAX_UNPACKED_BYTES:
                    raise ValueError("modelM8 archive unpacks to more than the size limit")
                out.write(chunk)
        os.chmod(str(target), 0o755 if executable else 0o644)


    def add_symlink(self, name, linkname):
        """Remember a relative link that stays inside the package (npm's `.bin` entries).

        Links are created last, so no later member can be written through one.
        """
        parts = _member_parts(name)
        key = tuple(part.casefold() for part in parts)
        if key in self.seen:
            raise ValueError("Duplicate path in modelM8 archive: {!r}".format(name))
        self.seen.add(key)
        if (os.name == "nt" or not linkname or "\0" in linkname or "\\" in linkname
                or linkname.startswith("/") or len(linkname) > 1024):
            raise ValueError("Unsafe link in modelM8 archive: {!r}".format(name))
        resolved = posixpath.normpath(posixpath.join(posixpath.dirname(name), linkname))
        if resolved.split("/")[0] != PACKAGE_DIR or resolved == PACKAGE_DIR or ".." in resolved.split("/"):
            raise ValueError("Unsafe link in modelM8 archive: {!r}".format(name))
        self.links.append((self.root.joinpath(*parts), linkname))

    def finish(self):
        for target, linkname in self.links:
            target.parent.mkdir(parents=True, exist_ok=True)
            os.symlink(linkname, str(target))


def extract_archive(archive, unpacked):
    """Unpack a `.tar.gz` or `.zip` with only regular files and directories below `modelm8/`."""
    unpacker = _Unpacker(unpacked)
    if archive.suffix == ".zip":
        with zipfile.ZipFile(archive) as bundle:
            for info in bundle.infolist():
                unix_mode = info.external_attr >> 16 if info.create_system == 3 else 0
                kind = stat.S_IFMT(unix_mode)
                if kind not in (0, stat.S_IFREG, stat.S_IFDIR):
                    raise ValueError("Unsafe member type in modelM8 archive: {!r}".format(info.filename))
                if info.flag_bits & 0x1:
                    raise ValueError("Encrypted member in modelM8 archive: {!r}".format(info.filename))
                unpacker.add(info.filename, info.is_dir(), bool(unix_mode & 0o111),
                             info.file_size, lambda info=info: bundle.open(info))
    else:
        with tarfile.open(archive, mode="r:gz") as bundle:
            for member in bundle:
                if member.issym():
                    unpacker.add_symlink(member.name, member.linkname)
                    continue
                if not (member.isreg() or member.isdir()):
                    raise ValueError("Unsafe member type in modelM8 archive: {!r}".format(member.name))
                unpacker.add(member.name, member.isdir(), bool(member.mode & 0o111),
                             member.size, lambda member=member: bundle.extractfile(member))
    unpacker.finish()


def launcher_path(package, target):
    """The launcher inside an unpacked package, after checking everything the target needs."""
    if platforms.TARGETS[target]["exe"]:
        launcher = package / "bin" / "modelm8.cmd"
        if not launcher.is_file() or not (package / "runtime" / "node.exe").is_file():
            raise ValueError("Verified modelM8 archive has no launcher or Node.js runtime")
    else:
        launcher = package / "bin" / "modelm8"
        if not launcher.is_file() or not os.access(str(launcher), os.X_OK):
            raise ValueError("Verified modelM8 archive has no executable launcher")
    return launcher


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
        archive = Path(temp) / ("package.zip" if lock["asset"].endswith(".zip") else "package.tar.gz")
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
        try:
            extract_archive(archive, unpacked)
        except (tarfile.TarError, zipfile.BadZipFile, EOFError) as error:
            raise ValueError("Cannot read modelM8 archive: {}".format(error)) from error
        package = unpacked / PACKAGE_DIR
        validate_manifest(package, lock)
        launcher = launcher_path(package, lock["target"])
        package.rename(destination)
    return destination / launcher.relative_to(package)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("destination", type=Path, help="New directory for the extracted package")
    parser.add_argument("--target", choices=TARGETS, default=TOP_LEVEL_TARGET,
                        help="Package target (default: macos-arm64)")
    args = parser.parse_args()
    try:
        launcher = fetch(load_lock(LOCK_PATH, args.target), args.destination)
    except (OSError, ValueError) as error:
        parser.exit(1, "modelM8 download failed: {}\n".format(error))
    print(launcher)


if __name__ == "__main__":
    main()
