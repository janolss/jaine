#!/usr/bin/env python3
"""Build a native agent distribution with the pinned modelM8 release."""

import argparse
import hashlib
import io
from pathlib import Path
import platform
import re
import shutil
import subprocess
import tempfile
import zipfile

import fetch_modelm8
import fetch_copilot

AGENT_DIR = Path(__file__).resolve().parent.parent
TARGET = "aarch64-apple-darwin"
HOSTS = {
    ("Darwin", "arm64"): ("macos-arm64", TARGET),
    ("Linux", "x86_64"): ("linux-x64", "x86_64-unknown-linux-gnu"),
}
PLUGIN_DIR = AGENT_DIR.parent / "plugin"
START_FILE = "Starta JAIne.command"
PLUGIN_CLASSES = ("AgentClient", "ChangeFollower", "JaineChatPanel", "JaineConfig", "JaineIcon",
                  "JaineSidebar")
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


def build(destination, plugin_jar=None):
    destination = Path(destination).absolute()
    if destination.exists() or destination.is_symlink():
        raise FileExistsError("Destination already exists: {}".format(destination))
    if not destination.parent.is_dir():
        raise ValueError("Destination parent does not exist: {}".format(destination.parent))
    host = HOSTS.get((platform.system(), platform.machine()))
    if host is None:
        raise ValueError("Building this distribution requires macOS ARM64 or Linux x86_64")
    model_target, rust_target = host

    plugin_data = read_plugin_jar(plugin_jar) if plugin_jar is not None else None
    lock = fetch_modelm8.load_lock(fetch_modelm8.LOCK_PATH, model_target)
    with tempfile.TemporaryDirectory(prefix=".jaine-dist-", dir=destination.parent) as temp:
        distribution = Path(temp) / "jaine"
        distribution.mkdir()
        fetch_modelm8.fetch(lock, distribution / "modelm8")
        if model_target == "macos-arm64":
            fetch_copilot.fetch(distribution / "copilot")
        target_dir = AGENT_DIR / "target"
        subprocess.run(
            ["cargo", "build", "--locked", "--release", "--target", rust_target,
             "--target-dir", str(target_dir)],
            cwd=AGENT_DIR,
            check=True,
        )
        bin_dir = distribution / "bin"
        bin_dir.mkdir()
        shutil.copy2(target_dir / rust_target / "release" / "jaine-agent", bin_dir / "jaine-agent")
        shutil.copy2(AGENT_DIR / ".env.example", bin_dir / ".env.example")
        shutil.copy2(fetch_modelm8.LOCK_PATH, distribution / "modelm8.lock.json")
        shutil.copy2(AGENT_DIR / "DISTRIBUTION.md", distribution / "README.md")
        # Web mode needs the bundled Copilot CLI, so only macOS gets a start file.
        if model_target == "macos-arm64":
            start_file = distribution / START_FILE
            shutil.copy2(AGENT_DIR / "packaging" / "macos" / START_FILE, start_file)
            start_file.chmod(0o755)
        if plugin_data is not None:
            plugin_dir = distribution / "plugin"
            plugin_dir.mkdir()
            (plugin_dir / "jaine.jar").write_bytes(plugin_data)
            (plugin_dir / "jaine.jar.sha256").write_text(
                "{}  jaine.jar\n".format(hashlib.sha256(plugin_data).hexdigest()), encoding="ascii"
            )
        distribution.rename(destination)
    return destination


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("destination", type=Path, help="New directory for the distribution")
    parser.add_argument("--plugin-jar", type=Path, help="Trusted JAIne JAR built with plugin/scripts/build.sh")
    args = parser.parse_args()
    try:
        result = build(args.destination, args.plugin_jar)
    except (OSError, ValueError, subprocess.SubprocessError) as error:
        parser.exit(1, "Distribution build failed: {}\n".format(error))
    print(result)


if __name__ == "__main__":
    main()
