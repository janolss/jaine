//! The SHA-256 of the one Copilot CLI release (1.0.117) that each target accepts. The same
//! values are in `scripts/platforms.py`; `scripts/test_fetch_copilot.py` checks that they agree.
//! A target without a value never accepts a Copilot CLI.

/// The hash of the CLI program file for the target this agent was built for.
pub(crate) fn expected_cli_sha256() -> Option<&'static str> {
    match super::super::layout::host_target()? {
        "macos-arm64" => Some("154302a5260fa6970b9ff5e887bf3fbc37b42363ac2ba8a9b8ecd99ed261a13a"),
        // Verified 2026-12-02 against copilot-win32-x64.zip (archive SHA-256
        // 57a7101fb6d7e3fc43b34f35c58a527c2a42762fb493a75630a17a47c3f115e7); filled in
        // together with the Windows trust checks by track D.
        "windows-x64" => None,
        _ => None,
    }
}
