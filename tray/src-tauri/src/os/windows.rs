//! Windows.

use std::path::{Path, PathBuf};

pub const AGENT_EXE_NAME: &str = "jaine-agent.exe";

/// The agent's data folder (`agent.json` and the stored settings). `local_app_data` is
/// `%LOCALAPPDATA%`. The installation folder is `%LOCALAPPDATA%\JAIne`, so the data goes
/// in a subfolder of its own (plan 3.3).
#[allow(dead_code)] // Documents the contract with the agent's `paths.rs`; checked by a test.
pub fn data_dir(local_app_data: &Path) -> PathBuf {
    local_app_data.join("JAIne").join("Data")
}

/// Where Modeling Tool keeps its versions (`<dir>/local/<version>/ext`).
///
/// TODO(plan 9.3, open question): the real location on Windows is not known. This is a
/// guess that mirrors macOS. Find it with
/// `Get-ChildItem -Recurse -Directory -Filter ext` under `%USERPROFILE%\.2conciliate` and
/// `%LOCALAPPDATA%` on a Windows machine with Modeling Tool, then change it here. Until
/// then "Aktivera plugin" is grey on Windows if the folder does not exist.
pub fn conciliate_dir(home: &Path) -> PathBuf {
    home.join(".2conciliate")
}
