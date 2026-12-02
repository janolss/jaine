"""The one place that names the platforms JAIne is built and shipped for.

Tier 1 targets are built, tested and released. Tier 2 targets are listed so that the code that
reads this table has a place for them, but they have no values yet and are refused. A hash that
is `None` means "not verified": nothing may be fetched or accepted for that target.
`linux-x64` exists only for the Linux CI check; it has no Copilot CLI, no start file and no
release.

The Copilot hashes must match `agent-rs/src/platform/trust/pins.rs`;
`test_platforms.py` checks that.
"""

TARGETS = {
    "macos-arm64": {
        "tier": 1,
        "host": ("Darwin", "arm64"),
        "rust": "aarch64-apple-darwin",
        "exe": "",
        "archive": "tar.gz",
        "copilot_asset": "copilot-darwin-arm64.tar.gz",
        "copilot_member": "copilot",
        "copilot_archive_sha256": "081e8b48ef046c7a1d1c1f3178fa0260998c2848fa720b600a27f24840e4f8bc",
        "copilot_cli_sha256": "154302a5260fa6970b9ff5e887bf3fbc37b42363ac2ba8a9b8ecd99ed261a13a",
        "start_file": "Starta JAIne.command",
    },
    "windows-x64": {
        "tier": 1,
        "host": ("Windows", "AMD64"),
        "rust": "x86_64-pc-windows-msvc",
        "exe": ".exe",
        "archive": "zip",
        "copilot_asset": "copilot-win32-x64.zip",
        "copilot_member": "copilot.exe",
        # Measured 2026-12-02; track D adds them to pins.rs and checks them again.
        "copilot_archive_sha256": "57a7101fb6d7e3fc43b34f35c58a527c2a42762fb493a75630a17a47c3f115e7",
        "copilot_cli_sha256": "2cb31175c781ab41a46ae6916c7332d9f05dca3fe298aaa29c8b71b7e11b9734",
        "start_file": "Starta JAIne.cmd",
    },
    "macos-x64": {
        "tier": 2,
        "host": ("Darwin", "x86_64"),
        "rust": "x86_64-apple-darwin",
        "exe": "",
        "archive": "tar.gz",
        "copilot_asset": "copilot-darwin-x64.tar.gz",
        "copilot_member": "copilot",
        "copilot_archive_sha256": None,
        "copilot_cli_sha256": None,
        "start_file": "Starta JAIne.command",
    },
    "windows-arm64": {
        "tier": 2,
        "host": ("Windows", "ARM64"),
        "rust": "aarch64-pc-windows-msvc",
        "exe": ".exe",
        "archive": "zip",
        "copilot_asset": "copilot-win32-arm64.zip",
        "copilot_member": "copilot.exe",
        "copilot_archive_sha256": None,
        "copilot_cli_sha256": None,
        "start_file": "Starta JAIne.cmd",
    },
    "linux-x64": {
        "tier": None,
        "host": ("Linux", "x86_64"),
        "rust": "x86_64-unknown-linux-gnu",
        "exe": "",
        "archive": "tar.gz",
        "copilot_asset": None,
        "copilot_member": None,
        "copilot_archive_sha256": None,
        "copilot_cli_sha256": None,
        "start_file": None,
    },
}


def target_for_host(system, machine):
    """The target name for `platform.system()` and `platform.machine()`, or None."""
    for name, target in TARGETS.items():
        if target["host"] == (system, machine):
            return name
    return None
