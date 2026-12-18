"""Exercise the installed binary's interactive setup using a pseudo-terminal."""

import os
from pathlib import Path
import shutil
import socket
import subprocess
import sys
import tempfile
import threading
import time
import unittest
import urllib.error
import urllib.request


ROOT = Path(__file__).resolve().parents[1]
EXE = ".exe" if os.name == "nt" else ""
TARGET = Path(os.environ.get("CARGO_TARGET_DIR") or ROOT / "target")
BINARY = TARGET / "debug" / f"jaine-agent{EXE}"

if os.name == "posix":
    import pty
    import select
    import signal
    import termios

try:
    from winpty import PtyProcess  # pywinpty, Windows only
except ImportError:
    PtyProcess = None


class Scenarios:
    """The setup scenarios, shared by the Unix and the Windows terminal drivers.

    A driver provides `setUp` (fills in `bin`, `launcher`, `work`, `environment`, `config`),
    `interactive(replies)` returning (exit code, output) and `assert_private`.
    """

    def tearDown(self):
        self.temporary.cleanup()

    def new_root(self):
        # A binary below the Cargo manifest directory reads the developer's
        # .env ahead of this test's private user configuration.
        self.temporary = tempfile.TemporaryDirectory(dir=ROOT.parent)
        self.root = Path(self.temporary.name)
        self.bin = self.root / "install/bin" / f"jaine-agent{EXE}"
        self.bin.parent.mkdir(parents=True)
        shutil.copy(BINARY, self.bin)
        self.work = self.root / "work"
        self.work.mkdir()


@unittest.skipUnless(os.name == "posix", "requires a Unix pseudo-terminal")
class UnixDriver:
    def setUp(self):
        self.new_root()
        self.launcher = self.root / "install/modelm8/bin/modelm8"
        self.launcher.parent.mkdir(parents=True)
        self.launcher.write_text("#!/bin/sh\nexit 0\n")
        self.home = self.root / "home"
        self.home.mkdir()
        self.environment = {"HOME": str(self.home), "PATH": os.defpath}
        if sys.platform == "darwin":
            self.config = self.home / "Library/Application Support/JAIne/Config/.env"
        else:
            self.environment["XDG_CONFIG_HOME"] = str(self.root / "config")
            self.config = self.root / "config/jaine/.env"

    def assert_private(self):
        self.assertEqual(self.config.stat().st_mode & 0o777, 0o600)
        self.assertEqual(self.config.parent.stat().st_mode & 0o777, 0o700)

    def assert_echo_restored(self):
        self.assertTrue(self.echo_after)

    def interactive(self, replies):
        pid, fd = pty.fork()
        if pid == 0:
            os.chdir(self.work)
            os.execve(self.bin, [str(self.bin), "setup"], self.environment)
        output = b""
        reaped = False
        try:
            for expected, reply in replies:
                deadline = time.monotonic() + 10
                while expected not in output:
                    remaining = deadline - time.monotonic()
                    if remaining <= 0 or not select.select([fd], [], [], remaining)[0]:
                        self.fail(f"missing prompt {expected!r}: {output!r}")
                    try:
                        chunk = os.read(fd, 4096)
                    except OSError:
                        self.fail(f"process exited before prompt {expected!r}: {output!r}")
                    if not chunk:
                        self.fail(f"process exited before prompt {expected!r}: {output!r}")
                    output += chunk
                os.write(fd, reply + b"\n")
            while True:
                if not select.select([fd], [], [], 10)[0]:
                    self.fail(f"setup did not exit: {output!r}")
                try:
                    chunk = os.read(fd, 4096)
                except OSError:
                    break
                if not chunk:
                    break
                output += chunk
            _, status = os.waitpid(pid, 0)
            reaped = True
            self.echo_after = bool(termios.tcgetattr(fd)[3] & termios.ECHO)
            return os.waitstatus_to_exitcode(status), output
        finally:
            if not reaped:
                try:
                    os.kill(pid, signal.SIGKILL)
                except ProcessLookupError:
                    pass
                os.waitpid(pid, 0)
            os.close(fd)


@unittest.skipUnless(
    os.name == "nt" and PtyProcess is not None, "requires Windows and pywinpty"
)
class WindowsDriver:
    # Not run in the Linux sandbox; run by the Windows CI job (pip install pywinpty).
    def setUp(self):
        self.new_root()
        self.launcher = self.root / "install/modelm8/bin/modelm8.cmd"
        self.launcher.parent.mkdir(parents=True)
        self.launcher.write_text("@exit /b 0\r\n")
        self.appdata = self.root / "appdata"
        self.local = self.root / "local"
        self.appdata.mkdir()
        self.local.mkdir()
        self.environment = {
            "USERPROFILE": str(self.root / "home"),
            "APPDATA": str(self.appdata),
            "LOCALAPPDATA": str(self.local),
            "SystemRoot": os.environ["SystemRoot"],
            "PATH": os.environ["SystemRoot"] + r"\System32",
        }
        self.config = self.appdata / "JAIne" / ".env"

    def assert_private(self):
        # The owner and DACL are checked by the Rust tests of the private_fs module.
        self.assertTrue(self.config.is_file())

    def assert_echo_restored(self):
        # The console mode is restored by the agent; a hidden prompt leaves nothing to compare.
        pass

    def interactive(self, replies):
        process = PtyProcess.spawn(
            [str(self.bin), "setup"], cwd=str(self.work), env=self.environment
        )
        chunks = []

        def pump():
            try:
                while True:
                    chunks.append(process.read())
            except EOFError:
                pass

        reader = threading.Thread(target=pump, daemon=True)
        reader.start()
        try:
            for expected, reply in replies:
                deadline = time.monotonic() + 10
                while expected.decode() not in "".join(chunks):
                    if time.monotonic() > deadline:
                        self.fail(f"missing prompt {expected!r}: {''.join(chunks)!r}")
                    time.sleep(0.05)
                process.write(reply.decode("latin-1") + "\r\n")
            reader.join(10)
            if reader.is_alive():
                self.fail(f"setup did not exit: {''.join(chunks)!r}")
            process.wait()
            return process.exitstatus, "".join(chunks).encode()
        finally:
            if process.isalive():
                process.terminate(force=True)


class SetupScenarios(Scenarios):
    def test_bundled_setup_and_existing_file(self):
        secret = b"private-$value"
        status, output = self.interactive([
            (b"Choice [1]:", b"1"),
            (b"2c8 backend URL", b"https://example.org/backend"),
            (b"2c8 API key (hidden):", secret),
            (b"Ollama model", b"custom:model"),
        ])
        self.assertEqual(status, 0, output)
        self.assertNotIn(secret, output)
        content = self.config.read_text()
        self.assertIn('TWO_C8_API_KEY="private-\\$value"', content)
        self.assertIn("MODELM8_TRANSPORT=bundled", content)
        self.assert_private()
        status, output = self.interactive([])
        self.assertNotEqual(status, 0)
        self.assertIn(b"already exists", output)
        self.assertEqual(self.config.read_text(), content)

    def test_http_and_shadowing_warning(self):
        (self.work / ".env").write_text("PORT=9999\n")
        status, output = self.interactive([
            (b"Choice [1]:", b"2"),
            (b"modelM8 HTTP URL", b""),
            (b"Ollama model", b""),
        ])
        self.assertEqual(status, 0, output)
        self.assertIn(b"higher priority", output)
        content = self.config.read_text()
        self.assertIn("MODELM8_TRANSPORT=http", content)
        self.assertIn('MODELM8_URL="http://127.0.0.1:3028/mcp"', content)
        self.assertNotIn("TWO_C8_API_KEY", content)
        token = next(line for line in content.splitlines() if line.startswith("AGENT_TOKEN="))
        token = token.split("=", 1)[1].strip('"')
        (self.work / ".env").unlink()
        with socket.socket() as sock:
            sock.bind(("127.0.0.1", 0))
            port = sock.getsockname()[1]
        environment = dict(self.environment, PORT=str(port), USE_LLM="false")
        process = subprocess.Popen(
            [self.bin], cwd=self.work, env=environment,
            stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL,
        )
        try:
            deadline = time.monotonic() + 10
            while True:
                try:
                    request = urllib.request.Request(
                        f"http://127.0.0.1:{port}/v1/chat",
                        data=b"not json", headers={"Authorization": f"Bearer {token}"},
                    )
                    urllib.request.urlopen(request, timeout=1)
                    self.fail("invalid JSON should be rejected")
                except urllib.error.HTTPError as error:
                    self.assertEqual(error.code, 400)
                    break
                except urllib.error.URLError:
                    if process.poll() is not None or time.monotonic() >= deadline:
                        self.fail("agent did not start with the generated configuration")
                    time.sleep(0.1)
        finally:
            process.terminate()
            process.wait(timeout=10)

    def test_noninteractive_does_not_create_file(self):
        result = subprocess.run(
            [self.bin, "setup"], cwd=self.work, env=self.environment,
            input="", text=True, capture_output=True, check=False,
        )
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("interactive terminal", result.stderr)
        self.assertFalse(self.config.exists())

    def test_missing_bundle_does_not_create_file(self):
        self.launcher.unlink()
        status, output = self.interactive([(b"Choice [1]:", b"1")])
        self.assertNotEqual(status, 0)
        self.assertIn(b"launcher not found", output)
        self.assertFalse(self.config.exists())

    def test_ctrl_c_restores_echo_and_does_not_write(self):
        status, _ = self.interactive([
            (b"Choice [1]:", b"1"),
            (b"2c8 backend URL", b"https://example.org/backend"),
            (b"2c8 API key (hidden):", b"\x03"),
        ])
        self.assertNotEqual(status, 0)
        self.assert_echo_restored()
        self.assertFalse(self.config.exists())


class UnixSetupTests(UnixDriver, SetupScenarios, unittest.TestCase):
    pass


class WindowsSetupTests(WindowsDriver, SetupScenarios, unittest.TestCase):
    pass


if __name__ == "__main__":
    unittest.main()
