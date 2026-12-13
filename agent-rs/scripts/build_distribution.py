#!/usr/bin/env python3
"""Build a native agent distribution with the pinned modelM8 release."""

import argparse
import gzip
import hashlib
import io
from pathlib import Path
import platform
import re
import shutil
import stat
import subprocess
import tarfile
import tempfile
import zipfile

import fetch_modelm8
import fetch_copilot
import fetch_codex
import platforms

AGENT_DIR = Path(__file__).resolve().parent.parent
TARGET = platforms.TARGETS["macos-arm64"]["rust"]
BUILD_TARGETS = ("macos-arm64", "windows-x64", "linux-x64")
HOSTS = {platforms.TARGETS[name]["host"]: name for name in BUILD_TARGETS}
PLUGIN_DIR = AGENT_DIR.parent / "plugin"
START_FILE = "Starta JAIne.command"  # macOS name; kept for verify_distribution.py
START_FILES = {name: platforms.TARGETS[name]["start_file"] for name in BUILD_TARGETS}
START_SOURCE_DIRS = {"macos-arm64": "macos", "windows-x64": "windows"}
MAX_PACKAGE_PATH = 200
ARCHIVE_MTIME = 946684800  # 2000-01-01T00:00:00Z
ZIP_DATE_TIME = (2000, 1, 1, 0, 0, 0)
PLUGIN_CLASSES = ("AgentClient", "ChangeFollower", "JaineChatPanel", "JaineConfig", "JaineIcon",
                  "JaineSidebar", "MentionPopup")
STOCK_CONFIG = b"jaine.agent.baseUrl=http://127.0.0.1:8787\njaine.agent.token=dev-change-me\n"
MAX_JAR_SIZE = 16 * 1024 * 1024
SHADED_ROOT = "se/jaine/internal/jackson/"
SHADED_CLASSES = {
    SHADED_ROOT + "core/JsonFactory.class",
    SHADED_ROOT + "databind/ObjectMapper.class",
    SHADED_ROOT + "annotation/JsonProperty.class",
}
SHADED_RESOURCES = {
    "META-INF/LICENSE",
    "META-INF/NOTICE",
    "META-INF/FastDoubleParser-LICENSE",
    "META-INF/FastDoubleParser-NOTICE",
    "META-INF/thirdparty-LICENSE",
}
SHADED_SERVICES = {
    "META-INF/services/se.jaine.internal.jackson.core.ObjectCodec":
        b"se.jaine.internal.jackson.databind.ObjectMapper\n",
    "META-INF/services/se.jaine.internal.jackson.core.JsonFactory":
        b"se.jaine.internal.jackson.core.JsonFactory\n",
}


def manifest_attributes(data):
    lines = data.decode("utf-8").replace("\r\n", "\n").split("\n")
    unfolded = []
    for line in lines:
        if line.startswith(" ") and unfolded:
            unfolded[-1] += line[1:]
        else:
            unfolded.append(line)
    attributes = {}
    ended = False
    for line in unfolded:
        if not line:
            ended = True
            continue
        if ended:
            raise ValueError("Unexpected plugin manifest section")
        key, separator, value = line.partition(": ")
        if not separator or key.lower() in attributes:
            raise ValueError("Invalid plugin manifest")
        attributes[key.lower()] = value
    return attributes


def read_plugin_jar(path):
    # Validate exactly the bytes later written to the distribution.
    with Path(path).open("rb") as file:
        data = file.read(MAX_JAR_SIZE + 1)
    if len(data) > MAX_JAR_SIZE:
        raise ValueError("Plugin JAR is too large")
    try:
        with zipfile.ZipFile(io.BytesIO(data)) as jar:
            entries = jar.infolist()
            if len(entries) > 2048 or any(entry.flag_bits & 1 for entry in entries):
                raise ValueError("Invalid plugin JAR entries")
            names = [entry.filename for entry in entries]
            if len(names) != len(set(names)):
                raise ValueError("Duplicate plugin JAR entry")
            directories = {"META-INF/", "META-INF/services/", "OSGI-INF/", "se/", "se/jaine/",
                           "se/jaine/internal/"}
            resources = {"META-INF/MANIFEST.MF", "OSGI-INF/service-declaration.xml",
                         "jaine.properties"}
            class_pattern = re.compile(
                r"se/jaine/(?:{})(?:\$[A-Za-z0-9_$]+)?\.class".format("|".join(PLUGIN_CLASSES))
            )
            shaded_pattern = re.compile(
                r"se/jaine/internal/jackson/(?:[A-Za-z0-9_$]+/)*(?:(?:[A-Za-z0-9_$]+|package-info)\.class)?"
            )
            if any(name not in directories and name not in resources
                   and name not in SHADED_RESOURCES and name not in SHADED_SERVICES
                   and not class_pattern.fullmatch(name) and not shaded_pattern.fullmatch(name)
                   for name in names):
                raise ValueError("Unexpected plugin JAR entry")
            required = resources | {"se/jaine/{}.class".format(name) for name in PLUGIN_CLASSES}
            shaded = any(name.startswith(SHADED_ROOT) for name in names)
            if shaded:
                required |= SHADED_CLASSES | SHADED_RESOURCES | SHADED_SERVICES.keys()
            elif any(name in SHADED_RESOURCES or name in SHADED_SERVICES for name in names):
                raise ValueError("Incomplete shaded plugin JAR")
            if not required.issubset(names):
                raise ValueError("Missing plugin JAR entry")
            if sum(entry.file_size for entry in entries) > MAX_JAR_SIZE:
                raise ValueError("Unpacked plugin JAR is too large")
            contents = {entry.filename: jar.read(entry) for entry in entries if not entry.is_dir()}
            if shaded and any(contents[name] != data for name, data in SHADED_SERVICES.items()):
                raise ValueError("Unexpected plugin service provider")
            if contents["jaine.properties"] != STOCK_CONFIG:
                raise ValueError("Plugin JAR must contain the stock jaine.properties")
            if contents["OSGI-INF/service-declaration.xml"] != (
                    PLUGIN_DIR / "src/main/resources/OSGI-INF/service-declaration.xml").read_bytes():
                raise ValueError("Unexpected plugin service declaration")
            expected = manifest_attributes(
                (PLUGIN_DIR / "src/main/resources/META-INF/MANIFEST.MF").read_bytes()
            )
            actual = manifest_attributes(contents["META-INF/MANIFEST.MF"])
            actual.pop("created-by", None)
            if actual != expected:
                raise ValueError("Unexpected plugin manifest")
    except (zipfile.BadZipFile, UnicodeError, KeyError, NotImplementedError) as error:
        raise ValueError("Invalid plugin JAR: {}".format(error)) from error
    return data


def start_file_for(target):
    """The start file name shipped for a target name, or None (Linux has none)."""
    return START_FILES[target]


def check_path_lengths(root, limit=MAX_PACKAGE_PATH):
    root = Path(root)
    for path in root.rglob("*"):
        relative = path.relative_to(root).as_posix()
        if len(relative) > limit:
            raise ValueError("Path in the package is longer than {} characters: {}".format(
                limit, relative))


def _entries(root):
    return sorted(root.rglob("*"), key=lambda path: path.relative_to(root).as_posix())


def _arcname(root, path):
    if path == root:
        return root.name
    return root.name + "/" + path.relative_to(root).as_posix()


def _executable(path):
    return bool(path.stat().st_mode & stat.S_IXUSR)


def _write_tar_gz(root, archive):
    with archive.open("wb") as raw:
        # The gzip header mtime is fixed so that the bytes do not depend on the clock.
        with gzip.GzipFile(filename="", mode="wb", fileobj=raw, compresslevel=9,
                           mtime=ARCHIVE_MTIME) as gz:
            with tarfile.open(fileobj=gz, mode="w", format=tarfile.PAX_FORMAT) as tar:
                for path in [root] + _entries(root):
                    info = tarfile.TarInfo(_arcname(root, path))
                    info.mtime = ARCHIVE_MTIME
                    info.uid = info.gid = 0
                    info.uname = info.gname = ""
                    if path.is_dir():
                        info.type = tarfile.DIRTYPE
                        info.mode = 0o755
                        tar.addfile(info)
                    else:
                        info.size = path.stat().st_size
                        info.mode = 0o755 if _executable(path) else 0o644
                        with path.open("rb") as file:
                            tar.addfile(info, file)


def _write_zip(root, archive):
    with zipfile.ZipFile(archive, "w", zipfile.ZIP_DEFLATED, compresslevel=9) as zf:
        for path in [root] + _entries(root):
            name = _arcname(root, path)
            if path.is_dir():
                info = zipfile.ZipInfo(name + "/", ZIP_DATE_TIME)
                info.create_system = 3
                info.external_attr = ((stat.S_IFDIR | 0o755) << 16) | 0x10
                zf.writestr(info, b"")
            else:
                info = zipfile.ZipInfo(name, ZIP_DATE_TIME)
                info.create_system = 3
                info.external_attr = (stat.S_IFREG | (0o755 if _executable(path) else 0o644)) << 16
                zf.writestr(info, path.read_bytes(), zipfile.ZIP_DEFLATED, 9)


def make_archive(distribution, archive, kind=None):
    """Write a deterministic archive of `distribution` (top-level entry: its own name)."""
    distribution, archive = Path(distribution).absolute(), Path(archive).absolute()
    if kind is None:
        kind = "zip" if archive.name.endswith(".zip") else "tar.gz"
    if archive.exists() or archive.is_symlink():
        raise FileExistsError("Archive already exists: {}".format(archive))
    if not archive.parent.is_dir():
        raise ValueError("Archive parent does not exist: {}".format(archive.parent))
    try:
        (_write_zip if kind == "zip" else _write_tar_gz)(distribution, archive)
    except BaseException:
        archive.unlink(missing_ok=True)
        raise
    digest = hashlib.sha256(archive.read_bytes()).hexdigest()
    checksum = archive.with_name(archive.name + ".sha256")
    checksum.write_text("{}  {}\n".format(digest, archive.name), encoding="ascii", newline="\n")
    return archive


def host_target():
    name = HOSTS.get((platform.system(), platform.machine()))
    if name is None:
        raise ValueError(
            "Building this distribution requires macOS ARM64, Windows x64 or Linux x86_64")
    return name


def build(destination, plugin_jar=None, archive=None):
    destination = Path(destination).absolute()
    if destination.exists() or destination.is_symlink():
        raise FileExistsError("Destination already exists: {}".format(destination))
    if not destination.parent.is_dir():
        raise ValueError("Destination parent does not exist: {}".format(destination.parent))
    if archive is not None:
        archive = Path(archive).absolute()
        if archive.exists() or archive.is_symlink():
            raise FileExistsError("Archive already exists: {}".format(archive))
    model_target = host_target()
    info = platforms.TARGETS[model_target]
    rust_target, exe = info["rust"], info["exe"]
    start_name = info["start_file"]

    plugin_data = read_plugin_jar(plugin_jar) if plugin_jar is not None else None
    lock = fetch_modelm8.load_lock(fetch_modelm8.LOCK_PATH, model_target)
    with tempfile.TemporaryDirectory(prefix=".jaine-dist-", dir=destination.parent) as temp:
        distribution = Path(temp) / "jaine"
        distribution.mkdir()
        fetch_modelm8.fetch(lock, distribution / "modelm8")
        if info["tier"] == 1:
            fetch_copilot.fetch(distribution / "copilot", model_target)
            fetch_codex.fetch(distribution / "codex", model_target)
        target_dir = AGENT_DIR / "target"
        subprocess.run(
            ["cargo", "build", "--locked", "--release", "--target", rust_target,
             "--target-dir", str(target_dir)],
            cwd=AGENT_DIR,
            check=True,
        )
        bin_dir = distribution / "bin"
        bin_dir.mkdir()
        shutil.copy2(target_dir / rust_target / "release" / ("jaine-agent" + exe),
                     bin_dir / ("jaine-agent" + exe))
        shutil.copy2(AGENT_DIR / ".env.example", bin_dir / ".env.example")
        shutil.copy2(fetch_modelm8.LOCK_PATH, distribution / "modelm8.lock.json")
        shutil.copy2(AGENT_DIR / "DISTRIBUTION.md", distribution / "README.md")
        # Built into the agent, so its licence comes along.
        shutil.copy2(AGENT_DIR / "third-party" / "mermaid" / "LICENSE", distribution / "mermaid-LICENSE")
        # Web mode needs the bundled Copilot CLI, so only tier 1 targets get a start file.
        if start_name is not None:
            start_file = distribution / start_name
            shutil.copy2(AGENT_DIR / "packaging" / START_SOURCE_DIRS[model_target] / start_name,
                         start_file)
            if platform.system() != "Windows":
                start_file.chmod(0o755)
        if plugin_data is not None:
            plugin_dir = distribution / "plugin"
            plugin_dir.mkdir()
            (plugin_dir / "jaine.jar").write_bytes(plugin_data)
            (plugin_dir / "jaine.jar.sha256").write_text(
                "{}  jaine.jar\n".format(hashlib.sha256(plugin_data).hexdigest()), encoding="ascii", newline="\n"
            )
        if model_target == "windows-x64":
            check_path_lengths(distribution)
        distribution.rename(destination)
    if archive is not None:
        try:
            make_archive(destination, archive, info["archive"])
        except BaseException:
            shutil.rmtree(destination, ignore_errors=True)
            raise
    return destination


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("destination", type=Path, help="New directory for the distribution")
    parser.add_argument("--plugin-jar", type=Path, help="Trusted JAIne JAR built with plugin/scripts/build.sh")
    parser.add_argument("--archive", type=Path,
                        help="Also write a deterministic .tar.gz (.zip on Windows) and <archive>.sha256")
    args = parser.parse_args()
    try:
        result = build(args.destination, args.plugin_jar, args.archive)
    except (OSError, ValueError, subprocess.SubprocessError) as error:
        parser.exit(1, "Distribution build failed: {}\n".format(error))
    print(result)


if __name__ == "__main__":
    main()
