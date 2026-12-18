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
    /// Enable metadata logging.
    pub debug_log: bool,
}

impl Default for TraySettings {
    fn default() -> Self {
        Self {
            notify: true,
            check_updates: true,
            debug_log: false,
        }
    }
}

const FILE: &str = "tray.json";

pub fn load(dir: &Path) -> (TraySettings, bool) {
    match std::fs::read(dir.join(FILE)) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            return (TraySettings::default(), false);
        }
        Ok(bytes) => {
            if let Ok(settings) = serde_json::from_slice(&bytes) {
                return (settings, false);
            }
        }
        Err(_) => {}
    }
    (
        TraySettings {
            check_updates: false,
            ..Default::default()
        },
        true,
    )
}

pub fn save(dir: &Path, settings: &TraySettings) -> Result<(), String> {
    std::fs::create_dir_all(dir).map_err(|error| error.to_string())?;
    let mut tmp = tempfile::NamedTempFile::new_in(dir).map_err(|e| e.to_string())?;
    serde_json::to_writer(&mut tmp, settings).map_err(|e| e.to_string())?;
    tmp.as_file().sync_all().map_err(|e| e.to_string())?;
    tmp.persist(dir.join(FILE)).map_err(|e| e.to_string())?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn both_are_on_by_default_and_old_files_keep_working() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(load(dir.path()), (TraySettings::default(), false));
        // A file from before the update setting existed.
        std::fs::write(dir.path().join(FILE), r#"{"notify":false}"#).unwrap();
        assert_eq!(
            load(dir.path()).0,
            TraySettings {
                notify: false,
                check_updates: true,
                debug_log: false
            }
        );
        std::fs::write(dir.path().join(FILE), "not json").unwrap();
        assert!(load(dir.path()).1);
        assert!(!load(dir.path()).0.check_updates);
    }

    #[test]
    fn saved_settings_are_read_back() {
        let dir = tempfile::tempdir().unwrap();
        let settings = TraySettings {
            notify: true,
            check_updates: false,
            debug_log: true,
        };
        save(&dir.path().join("new"), &settings).unwrap();
        let folder = dir.path().join("new");
        let partial = tempfile::NamedTempFile::new_in(&folder).unwrap();
        std::fs::write(partial.path(), b"{").unwrap();
        drop(partial);
        assert_eq!(load(&folder), (settings, false));
        save(&folder, &TraySettings::default()).unwrap();
        assert_eq!(load(&folder), (TraySettings::default(), false));
    }
}
