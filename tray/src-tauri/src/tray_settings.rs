//! The tray's own settings, `tray.json` in the app's data folder.

use serde::{Deserialize, Serialize};
use std::path::Path;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct TraySettings {
    /// Notify when the agent stops working.
    pub notify: bool,
    /// Look for new versions. This is the only traffic of the tray app itself that leaves
    /// the computer.
    pub check_updates: bool,
}

impl Default for TraySettings {
    fn default() -> Self {
        Self {
            notify: true,
            check_updates: true,
        }
    }
}

const FILE: &str = "tray.json";

/// Missing, unreadable and unknown values give the defaults.
pub fn load(dir: &Path) -> TraySettings {
    std::fs::read(dir.join(FILE))
        .ok()
        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
        .unwrap_or_default()
}

pub fn save(dir: &Path, settings: &TraySettings) -> Result<(), String> {
    std::fs::create_dir_all(dir).map_err(|error| error.to_string())?;
    let text = serde_json::to_string(settings).map_err(|error| error.to_string())?;
    std::fs::write(dir.join(FILE), text).map_err(|error| error.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn both_are_on_by_default_and_old_files_keep_working() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(load(dir.path()), TraySettings::default());
        // A file from before the update setting existed.
        std::fs::write(dir.path().join(FILE), r#"{"notify":false}"#).unwrap();
        assert_eq!(
            load(dir.path()),
            TraySettings {
                notify: false,
                check_updates: true
            }
        );
        std::fs::write(dir.path().join(FILE), "not json").unwrap();
        assert_eq!(load(dir.path()), TraySettings::default());
    }

    #[test]
    fn saved_settings_are_read_back() {
        let dir = tempfile::tempdir().unwrap();
        let settings = TraySettings {
            notify: true,
            check_updates: false,
        };
        save(&dir.path().join("new"), &settings).unwrap();
        assert_eq!(load(&dir.path().join("new")), settings);
    }
}
