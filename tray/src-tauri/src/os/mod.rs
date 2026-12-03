//! The few places where the tray app differs between macOS and Windows.
//!
//! The tray cannot use the agent's `platform` layer (it is a separate crate), so it has
//! this small module of its own. Every function takes the base folder as an argument so
//! that it can be tested on any host; the callers pass the user's home folder
//! (macOS) or `%LOCALAPPDATA%` (Windows) from Tauri's path resolver.

#[cfg(unix)]
mod unix;
#[cfg(windows)]
mod windows;

#[cfg(unix)]
pub use unix::*;
#[cfg(windows)]
pub use windows::*;

use std::path::{Path, PathBuf};

/// The agent program inside a distribution folder: `bin/jaine-agent[.exe]`.
pub fn agent_exe(root: &Path) -> PathBuf {
    root.join("bin").join(AGENT_EXE_NAME)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_agent_program_is_in_bin() {
        let exe = agent_exe(Path::new("root"));
        assert_eq!(exe.parent(), Some(Path::new("root").join("bin").as_path()));
        let name = exe.file_name().unwrap().to_str().unwrap();
        assert_eq!(
            name,
            if cfg!(windows) {
                "jaine-agent.exe"
            } else {
                "jaine-agent"
            }
        );
    }

    #[test]
    fn the_data_folder_matches_the_agent() {
        // The agent's `paths.rs` puts its data here; see the distribution layout in the plan.
        let dir = data_dir(Path::new("base"));
        let expected = if cfg!(windows) {
            "base/JAIne/Data"
        } else {
            "base/Library/Application Support/JAIne/Data"
        };
        assert_eq!(dir, Path::new(expected));
    }

    #[test]
    fn modeling_tool_data_is_looked_for_under_the_home_folder() {
        assert_eq!(
            conciliate_dir(Path::new("home")),
            Path::new("home").join(".2conciliate")
        );
    }
}
