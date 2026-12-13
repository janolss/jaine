#!/usr/bin/env python3
"""Exercise a built distribution against a local simulated 2c8 server."""

import argparse
import contextlib
import hashlib
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
import json
import os
from pathlib import Path
import re
import shutil
import signal
import socket
import subprocess
import tempfile
import threading
import time
import urllib.error
import urllib.request

from build_distribution import start_file_for
import fetch_copilot
import fetch_codex
import fetch_modelm8
import platforms
import proc


REPOSITORY = "11111111-1111-4111-8111-111111111111"
SIMPLE_ASSETS = (
    ("simple/", "simple.html", "text/html"),
    ("simple/app.js", "simple.js", "text/javascript"),
    ("simple/style.css", "simple.css", "text/css"),
)


class MockBackend(BaseHTTPRequestHandler):
    def do_GET(self):
        if self.path.split("?", 1)[0] == "/api/v1/repositories":
            payload = [{"uuid": REPOSITORY, "name": "Test Repo"}]
        elif self.path == "/api/tags":
            payload = {"models": []}
        else:
            self.send_error(404)
            return
        data = json.dumps(payload).encode()
        self.send_response(200)
        self.send_header("Content-Type", "application/json")
        self.send_header("Content-Length", str(len(data)))
        self.end_headers()
        self.wfile.write(data)

    def log_message(self, format, *args):
        pass


def request_json(url, body=None):
    headers = {"Authorization": "Bearer integration-token"}
    if body is not None:
        headers["Content-Type"] = "application/json"
        body = json.dumps(body).encode()
    request = urllib.request.Request(url, data=body, headers=headers)
    opener = urllib.request.build_opener(urllib.request.ProxyHandler({}))
    with opener.open(request, timeout=5) as response:
        return json.load(response)


def verify_incompatible_version(agent, manifest_path):
    with tempfile.TemporaryDirectory(prefix="jaine-incompatible-test-") as temp:
        root = Path(temp)
        bin_dir = root / "bin"
        modelm8_bin = root / "modelm8" / "bin"
        bin_dir.mkdir()
        modelm8_bin.mkdir(parents=True)
        copied_agent = bin_dir / Path(agent).name
        shutil.copy2(agent, copied_agent)
        marker = root / "modelm8-started"
        command = proc.write_stub(modelm8_bin / "modelm8", marker)
        with manifest_path.open(encoding="utf-8") as file:
            manifest = json.load(file)
        manifest["compatibility"]["jaine"] = "=999.0.0"
        manifest["compatibility"]["additionalJaine"] = []
        (root / "modelm8" / "manifest.json").write_text(json.dumps(manifest), encoding="utf-8")
        result = subprocess.run(
            [str(copied_agent)],
            cwd=root,
            env=proc.base_env(root, {
                "MODELM8_TRANSPORT": "stdio",
                "MODELM8_COMMAND": str(command),
                "AGENT_TOKEN": "integration-token",
            }),
            capture_output=True,
            text=True,
            timeout=15,
        )
        if result.returncode == 0 or "modelM8 compatibility error" not in result.stderr or marker.exists():
            raise RuntimeError("Incompatible bundle was not rejected before modelM8 start: {}".format(result.stderr))


def verify_missing_bundled_launcher(agent):
    with tempfile.TemporaryDirectory(prefix="jaine-missing-bundle-test-") as temp:
        root = Path(temp)
        (root / "bin").mkdir()
        copied_agent = root / "bin" / Path(agent).name
        shutil.copy2(agent, copied_agent)
        result = subprocess.run(
            [str(copied_agent)],
            cwd=root,
            env=proc.base_env(root, {"MODELM8_TRANSPORT": "bundled"}),
            capture_output=True,
            text=True,
            timeout=15,
        )
        if result.returncode == 0 or "bundled modelM8 launcher" not in result.stderr:
            raise RuntimeError("Missing bundled modelM8 was not reported: {}".format(result.stderr))


def verify_doctor_modelm8(agent, directory, version):
    """The bundled modelM8 must satisfy the agent's own diagnostic check."""
    with proc.scratch_directory(prefix=".jaine-doctor-test-", dir=directory) as cwd:
        result = subprocess.run(
            [str(agent), "doctor", "--modelm8"],
            cwd=cwd,
            env=proc.base_env(cwd, {
                "AGENT_TOKEN": "integration-token",
                "MODELM8_TRANSPORT": "bundled",
                "TWO_C8_BASE_URL": "https://example.invalid",
                "TWO_C8_API_KEY": "synthetic-test-key",
                "USE_LLM": "false",
            }),
            capture_output=True,
            text=True,
            timeout=30,
        )
        expected = "OK modelM8 reported version {} and a valid schema-1 diagnostic declaration"
        if result.returncode != 0 or expected.format(version) not in result.stdout:
            raise RuntimeError("Bundled modelM8 failed doctor:\n{}{}".format(
                result.stdout, result.stderr))


def verify_bundled_copilot(distribution, target=None):
    target = target or ("windows-x64" if proc.WINDOWS else "macos-arm64")
    root = Path(distribution) / "copilot"
    cli = root / "bin" / ("copilot" + platforms.TARGETS[target]["exe"])
    license_path = root / "LICENSE.md"
    if cli.is_symlink() or not proc.is_executable(cli):
        raise ValueError("Missing bundled Copilot CLI")
    cli_sha256 = (fetch_copilot.CLI_SHA256 if target == "macos-arm64"
                  else platforms.TARGETS[target]["copilot_cli_sha256"])
    for path, expected in ((cli, cli_sha256), (license_path, fetch_copilot.LICENSE_SHA256)):
        if path.is_symlink() or not path.is_file():
            raise ValueError("Missing Copilot distribution file")
        digest = hashlib.sha256()
        with path.open("rb") as file:
            for chunk in iter(lambda: file.read(1024 * 1024), b""):
                digest.update(chunk)
        if digest.hexdigest() != expected:
            raise ValueError("Copilot distribution checksum mismatch")


def verify_bundled_codex(distribution, target):
    root = Path(distribution) / "codex"
    cli = root / "bin" / ("codex.exe" if target == "windows-x64" else "codex")
    license_path = root / "LICENSE"
    if cli.is_symlink() or not proc.is_executable(cli):
        raise ValueError("Missing bundled Codex CLI")
    for path, expected in ((cli, fetch_codex.TARGETS[target][2]),
                           (license_path, fetch_codex.LICENSE_HASH)):
        if path.is_symlink() or not path.is_file() or fetch_copilot._sha256_file(path) != expected:
            raise ValueError("Codex distribution checksum mismatch")
    if target == "windows-x64":
        for name, (_, expected) in fetch_codex.WINDOWS_HELPERS.items():
            path = root / "codex-resources" / name
            if path.is_symlink() or not path.is_file() or fetch_copilot._sha256_file(path) != expected:
                raise ValueError("Codex sandbox helper checksum mismatch")


def verify_web(base, assets=SIMPLE_ASSETS):
    opener = urllib.request.build_opener(urllib.request.ProxyHandler({}))
    source = Path(__file__).resolve().parent.parent / "web"
    for route, filename, content_type in assets:
        with opener.open(base + "/" + route, timeout=5) as response:
            if (response.status != 200
                    or response.headers.get_content_type() != content_type
                    or response.headers.get("Cache-Control") != "no-store"
                    or response.read() != (source / filename).read_bytes()):
                raise RuntimeError("Packaged web asset mismatch: {}".format(route))


def verify_removed_ui(base):
    opener = urllib.request.build_opener(urllib.request.ProxyHandler({}))
    for route in ("/ui", "/ui/", "/ui/app.js"):
        try:
            with opener.open(base + route, timeout=5):
                raise RuntimeError("Removed /ui route is still available: {}".format(route))
        except urllib.error.HTTPError as error:
            if error.code != 404:
                raise RuntimeError("Removed /ui route returned {}: {}".format(
                    error.code, route)) from error


def web_environment(home, extra_env=None):
    """An environment that keeps web mode from opening a browser."""
    return proc.web_env(home, extra_env)


def wait_for_web(process, log_path):
    """Return the printed web address and token once web mode is listening."""
    deadline = time.monotonic() + 30
    while True:
        started = re.search(r"(http://127\.0\.0\.1:\d+)/simple/#(\S+)",
                            log_path.read_text(encoding="utf-8", errors="replace"))
        if started:
            return started.group(1), started.group(2)
        if process.poll() is not None:
            raise RuntimeError("Web mode exited before becoming ready")
        if time.monotonic() >= deadline:
            raise RuntimeError("Web mode did not become ready")
        time.sleep(0.1)


@contextlib.contextmanager
def web_agent(agent, directory, extra_env=None):
    """Run `jaine-agent web` in an empty home; yield its address, token and home."""
    with proc.scratch_directory(prefix=".jaine-web-test-", dir=directory) as temp:
        home = Path(temp)
        env = web_environment(home, extra_env)
        log_path = home / "agent.log"
        with log_path.open("wb") as log:
            process = proc.start([agent, "web"], cwd=home, env=env, stdout=log, stderr=log)
        try:
            base, token = wait_for_web(process, log_path)
            yield base, token, home
            if proc.stop(process) != 0:
                raise RuntimeError("Web mode did not shut down cleanly")
        except Exception:
            print_log(log_path)
            raise
        finally:
            proc.kill_tree(process)


def process_group_alive(group):
    return proc.group_alive(group)


def verify_start_file(distribution, target="macos-arm64"):
    """The double-click file starts web mode, and closing its terminal stops it."""
    start_file = distribution / start_file_for(target)
    with proc.scratch_directory(prefix=".jaine-start-test-", dir=distribution.parent) as temp:
        home = Path(temp)
        env = web_environment(home)
        log_path = home / "agent.log"
        with log_path.open("wb") as log:
            if proc.WINDOWS:
                # A new console, as when the file is double-clicked.
                process = subprocess.Popen(
                    [str(start_file)], cwd=home, env=env, stdin=subprocess.DEVNULL,
                    stdout=log, stderr=log, creationflags=proc.CREATE_NEW_CONSOLE)
            else:
                process = proc.start([start_file], new_session=True, cwd=home, env=env,
                                     stdin=subprocess.DEVNULL, stdout=log, stderr=log)
        try:
            wait_for_web(process, log_path)
            if proc.WINDOWS:
                close_console_and_wait(process, distribution)
            else:
                # Closing a terminal window hangs up its whole process group.
                os.killpg(process.pid, getattr(signal, "SIGHUP"))
                process.wait(timeout=10)
                deadline = time.monotonic() + 10
                while process_group_alive(process.pid):
                    if time.monotonic() >= deadline:
                        raise RuntimeError("Web mode survived its closed terminal")
                    time.sleep(0.1)
        except Exception:
            print_log(log_path)
            raise
        finally:
            if proc.WINDOWS or process_group_alive(process.pid):
                proc.kill_tree(process)
            process.wait()


def print_log(path):
    """Print an agent log; the console's code page cannot always show what the agent logged."""
    text = Path(path).read_text(encoding="utf-8", errors="replace")
    print(text.encode("ascii", "backslashreplace").decode("ascii"))


def close_console_and_wait(process, distribution):
    """Windows: stop the start file's console with Ctrl+Break, then expect every program of the
    package (the agent and modelM8's Node.js) to be gone.

    Closing the console window is the case that matters to a user, but it cannot be done on a
    CI runner (see `proc.send_ctrl_break`); the agent handles both by the same code. Check the
    window itself by hand on a Windows desktop before a release."""
    running = proc.processes_under(distribution)
    if not running:
        raise RuntimeError("No program of the package is running in the console")
    closed = proc.send_ctrl_break(process.pid)
    deadline = time.monotonic() + 20
    while True:
        remaining = [pid for pid in proc.processes_under(distribution) if proc.pid_alive(pid)]
        if process.poll() is not None and not remaining:
            return
        if time.monotonic() >= deadline:
            raise RuntimeError("Web mode survived Ctrl+Break: {} ({}); the start file {}; "
                               "still running: {}".format(remaining, closed,
                                                          "has ended" if process.poll() is not None
                                                          else "is still running",
                                                          proc.describe_processes(remaining)))
        time.sleep(0.2)


def verify_simple_web(agent, directory):
    """Start `jaine-agent web` and check its assets and private Copilot directory."""
    with web_agent(agent, directory) as (base, _, home):
        verify_web(base)
        verify_removed_ui(base)
        state = proc.data_dir(home) / "copilot-web"
        if not state.is_dir() or list(home.glob(".jaine-copilot-*")):
            raise RuntimeError("Web mode did not use the fixed Copilot directory")


def verify(distribution):
    distribution = Path(distribution).resolve(strict=True)
    target = proc.host_target()
    if target not in ("macos-arm64", "windows-x64", "linux-x64"):
        raise ValueError("Unsupported distribution test host")
    if (distribution / "modelm8.lock.json").read_bytes() != fetch_modelm8.LOCK_PATH.read_bytes():
        raise ValueError("Packaged modelM8 lock does not match source")
    lock = fetch_modelm8.load_lock(fetch_modelm8.LOCK_PATH, target)
    fetch_modelm8.validate_manifest(distribution / "modelm8", lock)
    # Web mode requires the bundled Copilot CLI, which only the packages with a start file have.
    copilot = start_file_for(target) is not None
    if copilot:
        verify_bundled_copilot(distribution, target)
        verify_bundled_codex(distribution, target)
    verify_agent_with_modelm8(distribution, lock["version"], copilot)
    if copilot:
        verify_simple_web(proc.agent_path(distribution), distribution.parent)
        verify_start_file(distribution, target)


def verify_agent_with_modelm8(distribution, version, copilot):
    """What the agent and the modelM8 package beside it must do together.

    Needs only `bin/jaine-agent` and `modelm8/`, and the bundled Copilot CLI
    when `copilot` is set.
    """
    agent = proc.agent_path(distribution)
    modelm8 = proc.modelm8_path(distribution)
    for executable in (agent, modelm8):
        if not proc.is_executable(executable):
            raise ValueError("Missing executable: {}".format(executable))
    verify_incompatible_version(agent, distribution / "modelm8" / "manifest.json")
    verify_missing_bundled_launcher(agent)
    verify_agent_chat(distribution, agent, modelm8, copilot)
    verify_doctor_modelm8(agent, distribution.parent, version)


def verify_agent_chat(distribution, agent, modelm8, copilot):
    """One chat turn through the bundled modelM8 against a synthetic backend."""
    backend = ThreadingHTTPServer(("127.0.0.1", 0), MockBackend)
    thread = threading.Thread(target=backend.serve_forever)
    thread.start()
    try:
        with socket.socket() as sock:
            sock.bind(("127.0.0.1", 0))
            port = sock.getsockname()[1]
        base = "http://127.0.0.1:{}".format(port)
        backend_url = "http://127.0.0.1:{}".format(backend.server_port)
        extra = {
            "PORT": str(port),
            "AGENT_TOKEN": "integration-token",
            "MODELM8_TRANSPORT": "bundled",
            "MODELM8_COMMAND": str(Path(distribution.anchor) / "unused" / "explicit-modelm8"),
            "MODELM8_TIMEOUT_MS": "10000",
            "TWO_C8_BASE_URL": backend_url,
            "TWO_C8_API_KEY": "synthetic-test-key",
            "OLLAMA_BASE_URL": backend_url,
            "USE_LLM": "false",
            "SOURCE_GROUNDED": "false",
        }
        with proc.scratch_directory(prefix=".jaine-dist-test-", dir=distribution.parent) as cwd, \
                tempfile.TemporaryFile(mode="w+") as log:
            env = proc.base_env(cwd, extra)
            if copilot:
                state = Path(cwd) / "copilot-state"
                proc.private_directory(state)
                env.update({
                    "JAINE_COPILOT_CHAT": "true",
                    "JAINE_COPILOT_STATE": str(state),
                    "JAINE_COPILOT_MODEL": "synthetic-model",
                })
            process = proc.start([agent], cwd=cwd, env=env, stdout=log, stderr=log)
            try:
                deadline = time.monotonic() + 30
                while True:
                    if process.poll() is not None:
                        raise RuntimeError("Bundled agent exited before becoming ready")
                    try:
                        health = request_json(base + "/health")
                        break
                    except urllib.error.URLError:
                        if time.monotonic() >= deadline:
                            raise RuntimeError("Bundled agent did not become ready")
                        time.sleep(0.1)
                if (
                    not health.get("modelm8ProcessConnected")
                    or health.get("modelm8") != "stdio: {}".format(modelm8)
                ):
                    raise RuntimeError("Bundled modelM8 is not connected")
                if copilot:
                    capability = request_json(base + "/v1/capabilities")["providers"]["copilotChatOnly"]
                    if capability != {"experimental": True, "enabled": True,
                                      "serverTokenConfigured": False, "verification": "not_checked"}:
                        raise RuntimeError("Unexpected packaged Copilot capability: {}".format(capability))
                reply = request_json(base + "/v1/chat", {
                    "message": "lista repon",
                    "context": {"repositoryId": REPOSITORY},
                })
                # Replies are written for a person, so the identifiers are taken out of them.
                if ("Test Repo ← context" not in reply.get("reply", "")
                        or REPOSITORY in reply.get("reply", "")
                        or reply.get("toolsUsed") != ["list_repositories"]):
                    raise RuntimeError("Unexpected chat response: {}".format(reply))
                if proc.stop(process) != 0:
                    raise RuntimeError("Bundled agent did not shut down cleanly")
            except Exception:
                log.seek(0)
                print(log.read())
                raise
            finally:
                proc.terminate_or_kill(process)
    finally:
        backend.shutdown()
        thread.join()
        backend.server_close()


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("distribution", type=Path)
    args = parser.parse_args()
    verify(args.distribution)
    print("Distribution integration test passed")


if __name__ == "__main__":
    main()
