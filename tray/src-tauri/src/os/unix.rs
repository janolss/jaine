//! macOS (and, for development, other Unix hosts).

use std::path::{Path, PathBuf};

pub const AGENT_EXE_NAME: &str = "jaine-agent";

/// The agent's data folder (`agent.json` and the stored settings). `home` is the user's
/// home folder.
#[allow(dead_code)] // Documents the contract with the agent's `paths.rs`; checked by a test.
pub fn data_dir(home: &Path) -> PathBuf {
    home.join("Library/Application Support/JAIne/Data")
}

/// The parent of the per-version copies of the agent (see `runtime`).
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
pub fn runtime_parent(home: &Path) -> PathBuf {
    home.join("Library/Application Support/JAIne/runtime")
}

/// Where Modeling Tool keeps its versions (`<dir>/local/<version>/ext`).
pub fn conciliate_dir(home: &Path) -> PathBuf {
    home.join(".2conciliate")
}
