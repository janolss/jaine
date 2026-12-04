"""Portable helpers the distribution checks use to run, stop and clean up the agent.

Nothing here assumes POSIX: process groups, signals, search paths and file names are chosen per
operating system. The Linux branch is the behaviour the checks always had.
"""

import contextlib
import os
from pathlib import Path
import platform
import shutil
import signal
import subprocess
import tempfile
import uuid

import platforms

WINDOWS = os.name == "nt"
# Windows-only creation flags; the attributes do not exist on other systems.
CREATE_NEW_PROCESS_GROUP = getattr(subprocess, "CREATE_NEW_PROCESS_GROUP", 0x200)
CREATE_NEW_CONSOLE = getattr(subprocess, "CREATE_NEW_CONSOLE", 0x10)
EXE = ".exe" if WINDOWS else ""
POSIX_PATH = "/usr/bin:/bin:/usr/sbin:/sbin"


def host_target():
    """The target name for this machine, or None."""
    return platforms.target_for_host(platform.system(), platform.machine())


def agent_path(distribution):
    return Path(distribution) / "bin" / ("jaine-agent" + EXE)


def modelm8_path(distribution):
    return Path(distribution) / "modelm8" / "bin" / ("modelm8.cmd" if WINDOWS else "modelm8")


def copilot_path(distribution):
    return Path(distribution) / "copilot" / "bin" / ("copilot" + EXE)


def data_dir(home):
    """Where the agent keeps its data when `home` is the user's home directory."""
    home = Path(home)
    if WINDOWS:
        return home / "AppData" / "Local" / "JAIne" / "Data"
    if platform.system() == "Darwin":
        return home / "Library" / "Application Support" / "JAIne" / "Data"
    return home / "jaine"


def private_directory(path):
    """Create `path` as a directory only its owner can use, as the agent requires of its state.

    On POSIX `mkdir(mode=0o700)` does that. On Windows the directory inherits the
    parent's ACL, and a process with an elevated token creates it owned by the Administrators
    group, while the agent wants the user itself as owner, so the owner is set to the current
    user's SID.
    """
    path = Path(path)
    if not WINDOWS:
        path.mkdir(mode=0o700)
        return path
    # No mode: Python's own 0o700 ACL on Windows holds an OWNER RIGHTS entry, which the agent's
    # checks do not accept. The directory inherits from its parent instead, which the caller has
    # made trustworthy.
    path.mkdir()
    if WINDOWS:
        user = subprocess.run(["whoami", "/user", "/fo", "csv", "/nh"], check=True,
                              capture_output=True, text=True).stdout
        sid = user.strip().split(",")[-1].strip('"')
        subprocess.run(["icacls", str(path), "/setowner", "*" + sid], check=True,
                       capture_output=True, text=True)
        if os.environ.get("JAINE_SHOW_ACLS"):
            for level in (path, path.parent):
                owner = subprocess.run(
                    ["powershell", "-NoProfile", "-Command", "(Get-Acl -LiteralPath '{}').Owner".format(level)],
                    capture_output=True, text=True).stdout.strip()
                acl = subprocess.run(["icacls", str(level)], capture_output=True, text=True).stdout
                print("--- {} (owner: {}; whoami: {})\n{}".format(level, owner, user.strip(), acl), flush=True)
    return path


@contextlib.contextmanager
def scratch_directory(prefix, dir=None):
    """A temporary directory the agent's trust checks can accept when `dir` is trustworthy.

    On POSIX this is `tempfile.TemporaryDirectory`. On Windows that function gives the directory
    an ACL with an OWNER RIGHTS entry, which the agent refuses (and as a parent, it breaks the
    chain of every directory below it), so the directory is created plainly and inherits.
    """
    if not WINDOWS:
        with tempfile.TemporaryDirectory(prefix=prefix, dir=dir) as path:
            yield path
        return
    path = Path(dir if dir is not None else tempfile.gettempdir()) / (prefix + uuid.uuid4().hex[:8])
    path.mkdir()
    try:
        yield str(path)
    finally:
        shutil.rmtree(path, ignore_errors=True)


# Run in a child process: it detaches from its own console, attaches to the target's console and
# sends Ctrl+Break to every program on it. The child ignores the event itself, and stays attached
# for a moment so that the event has been delivered before it detaches.
_SEND_CTRL_BREAK = """
import ctypes, sys, time
kernel32 = ctypes.WinDLL("kernel32", use_last_error=True)
handler_type = ctypes.WINFUNCTYPE(ctypes.c_int, ctypes.c_uint)
handler = handler_type(lambda event: 1)
kernel32.FreeConsole()
if not kernel32.AttachConsole(int(sys.argv[1])):
    sys.exit("AttachConsole failed: error {}".format(ctypes.get_last_error()))
kernel32.SetConsoleCtrlHandler(handler, 1)
sent = kernel32.GenerateConsoleCtrlEvent(1, 0)
error = ctypes.get_last_error()
time.sleep(1)
kernel32.FreeConsole()
if not sent:
    sys.exit("GenerateConsoleCtrlEvent failed: error {}".format(error))
print("Ctrl+Break sent")
"""


def send_ctrl_break(pid):
    """Windows: send Ctrl+Break to the programs on the console of the process `pid`.

    A hosted CI runner has no desktop whose window close reaches a console program (`taskkill`
    without /F is refused for a console program, and WM_CLOSE posted to the console window has
    no effect), so the check of a closed console cannot be made there. The agent stops on Ctrl+Break
    and on a closed console by the same code path, which is what this exercises.
    """
    import sys
    result = subprocess.run([sys.executable, "-c", _SEND_CTRL_BREAK, str(pid)],
                            capture_output=True, text=True, timeout=30, check=False)
    output = (result.stdout + result.stderr).strip()
    if result.returncode != 0:
        raise RuntimeError("Could not send Ctrl+Break: {}".format(output))
    return output


def base_env(home, extra=None, path=None):
    """A minimal environment for the agent with every user directory inside `home`.

    `path` replaces the search path; by default it holds only the system directories.
    """
    home = Path(home)
    if WINDOWS:
        root = os.environ.get("SystemRoot", r"C:\Windows")
        env = {
            "SystemRoot": root,
            "SystemDrive": os.environ.get("SystemDrive", "C:"),
            "windir": root,
            "ComSpec": os.environ.get("ComSpec", str(Path(root) / "System32" / "cmd.exe")),
            "PATH": path if path is not None else os.pathsep.join(
                [str(Path(root) / "System32"), root]),
            "PATHEXT": ".COM;.EXE;.BAT;.CMD",
            "USERPROFILE": str(home),
            "HOME": str(home),
            "APPDATA": str(home / "AppData" / "Roaming"),
            "LOCALAPPDATA": str(home / "AppData" / "Local"),
            "TEMP": str(home),
            "TMP": str(home),
        }
        for name in ("APPDATA", "LOCALAPPDATA"):
            Path(env[name]).mkdir(parents=True, exist_ok=True)
    else:
        env = {
            "PATH": path if path is not None else POSIX_PATH,
            "HOME": str(home),
            "XDG_CONFIG_HOME": str(home),
            "XDG_DATA_HOME": str(home),
        }
    env.update(extra or {})
    return env


def web_env(home, extra=None):
    """The base environment for web mode, which must never open a browser."""
    return base_env(home, dict(extra or {}, JAINE_NO_BROWSER="1"))


def write_stub(path, marker=None):
    """Write an executable stub program, which creates `marker` when it runs.

    Returns the path actually written (`.cmd` is appended on Windows).
    """
    path = Path(path)
    if WINDOWS:
        path = path.with_name(path.name + ".cmd")
        body = "@echo off\r\n"
        if marker is not None:
            body += 'type nul > "{}"\r\n'.format(marker)
        path.write_bytes(body.encode())
    else:
        body = "#!/bin/sh\n"
        if marker is not None:
            body += ": > '{}'\n".format(str(marker).replace("'", "'\\''"))
        path.write_text(body)
        path.chmod(path.stat().st_mode | 0o111)
    return path


def is_executable(path):
    path = Path(path)
    return path.is_file() and (WINDOWS or os.access(path, os.X_OK))


def start(args, new_session=False, **kwargs):
    """Start a process that can be stopped without touching this one.

    On Windows it gets its own process group, so that CTRL_BREAK reaches it alone. Elsewhere it
    keeps the caller's group unless `new_session` is set.
    """
    if WINDOWS:
        kwargs["creationflags"] = kwargs.get("creationflags", 0) | CREATE_NEW_PROCESS_GROUP
    elif new_session:
        kwargs["start_new_session"] = True
    return subprocess.Popen([str(arg) for arg in args], **kwargs)


def stop(process, timeout=10):
    """Stop the process as a user would (SIGTERM, CTRL_BREAK on Windows); return its exit code."""
    if WINDOWS:
        process.send_signal(signal.CTRL_BREAK_EVENT)
    else:
        process.send_signal(signal.SIGTERM)
    return process.wait(timeout=timeout)


def kill_tree(process):
    """Kill the process and everything it started, then reap it."""
    if process.poll() is None:
        if WINDOWS:
            subprocess.run(["taskkill", "/PID", str(process.pid), "/T", "/F"],
                           capture_output=True, check=False)
        else:
            # Only a process that leads its own group (see `start(new_session=True)`) has a group
            # to kill; the caller's own group must never be touched.
            with contextlib.suppress(ProcessLookupError, PermissionError):
                if os.getpgid(process.pid) == process.pid:
                    os.killpg(process.pid, getattr(signal, "SIGKILL"))
            with contextlib.suppress(ProcessLookupError):
                process.kill()
    with contextlib.suppress(subprocess.TimeoutExpired):
        process.wait(timeout=10)


def terminate_or_kill(process):
    """End a process that is still running: ask first, then kill its tree."""
    if process.poll() is None:
        process.terminate()
        try:
            process.wait(timeout=10)
        except subprocess.TimeoutExpired:
            kill_tree(process)


def pid_alive(pid):
    """Whether a process with this id is running."""
    if WINDOWS:
        import ctypes
        from ctypes import wintypes

        kernel = ctypes.WinDLL("kernel32", use_last_error=True)
        kernel.OpenProcess.restype = wintypes.HANDLE
        handle = kernel.OpenProcess(0x1000, False, pid)  # PROCESS_QUERY_LIMITED_INFORMATION
        if not handle:
            return False
        try:
            code = wintypes.DWORD()
            return bool(kernel.GetExitCodeProcess(handle, ctypes.byref(code))) and code.value == 259
        finally:
            kernel.CloseHandle(handle)
    try:
        os.kill(pid, 0)
    except ProcessLookupError:
        return False
    except PermissionError:
        return True
    return True


def group_alive(group):
    """Whether any process of a POSIX process group is left (`os.killpg` with signal 0)."""
    try:
        os.killpg(group, 0)
    except ProcessLookupError:
        return False
    except PermissionError:
        # macOS answers so while the group's last processes are exiting.
        return True
    return True


def describe_processes(pids):
    """Windows: name, parent and command line of each of `pids`, for a failure message."""
    if not pids:
        return "none"
    ids = ",".join(str(int(pid)) for pid in pids)
    script = ("Get-CimInstance Win32_Process | Where-Object {{ @({}) -contains $_.ProcessId }} | "
              "ForEach-Object {{ '{{0}} parent={{1}} {{2}}' -f $_.ProcessId, $_.ParentProcessId, "
              "$_.CommandLine }}").format(ids)
    powershell = shutil.which("powershell") or "powershell"
    result = subprocess.run([powershell, "-NoProfile", "-NonInteractive", "-Command", script],
                            capture_output=True, text=True, timeout=60, check=False)
    return (result.stdout.strip() or "unknown").replace("\r", "")


def processes_under(directory):
    """Ids of running programs whose executable lies below `directory` (Windows only)."""
    directory = str(Path(directory).resolve()).replace("'", "''")
    script = ("Get-CimInstance Win32_Process | Where-Object "
              "{{ $_.ExecutablePath -and $_.ExecutablePath -like '{}\\*' }} | "
              "ForEach-Object {{ $_.ProcessId }}").format(directory)
    powershell = shutil.which("powershell") or "powershell"
    result = subprocess.run([powershell, "-NoProfile", "-NonInteractive", "-Command", script],
                            capture_output=True, text=True, timeout=60, check=False)
    return [int(line) for line in result.stdout.split() if line.isdigit()]
