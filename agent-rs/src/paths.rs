use std::env;
use std::path::{Path, PathBuf};

#[derive(Debug, PartialEq, Eq)]
/// Per-user directories: macOS `~/Library/Application Support/JAIne/{Config,Data}`, Windows
/// `%APPDATA%\JAIne` (config) and `%LOCALAPPDATA%\JAIne\Data` (data), Linux XDG directories.
pub struct UserDirectories {
    pub config: Option<PathBuf>,
    #[allow(dead_code)]
    pub data: Option<PathBuf>,
}

fn absolute(value: Option<std::ffi::OsString>) -> Option<PathBuf> {
    value.map(PathBuf::from).filter(|path| path.is_absolute())
}

pub fn user_directories() -> UserDirectories {
    user_directories_from(|name| env::var_os(name))
}

fn user_directories_from(get: impl Fn(&str) -> Option<std::ffi::OsString>) -> UserDirectories {
    #[cfg(target_os = "windows")]
    {
        UserDirectories {
            config: absolute(get("APPDATA")).map(|path| path.join("JAIne")),
            // Machine-local state (sessions, journals, caches) does not roam: it lives under
            // %LOCALAPPDATA%\JAIne\Data, while the configuration stays under %APPDATA%\JAIne.
            data: absolute(get("LOCALAPPDATA")).map(|path| path.join("JAIne").join("Data")),
        }
    }
    #[cfg(target_os = "macos")]
    {
        let root = absolute(get("HOME")).map(|path| path.join("Library/Application Support/JAIne"));
        UserDirectories {
            config: root.as_ref().map(|path| path.join("Config")),
            data: root.map(|path| path.join("Data")),
        }
    }
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    {
        let home = absolute(get("HOME"));
        UserDirectories {
            config: absolute(get("XDG_CONFIG_HOME"))
                .or_else(|| home.as_ref().map(|path| path.join(".config")))
                .map(|path| path.join("jaine")),
            data: absolute(get("XDG_DATA_HOME"))
                .or_else(|| home.map(|path| path.join(".local/share")))
                .map(|path| path.join("jaine")),
        }
    }
}

#[cfg(test)]
pub fn user_directories_from_test(
    home: &Path,
    appdata: &Path,
    local: &Path,
    xdg_config: &Path,
    xdg_data: &Path,
) -> UserDirectories {
    user_directories_from(|name| match name {
        "HOME" => Some(home.as_os_str().to_owned()),
        "APPDATA" => Some(appdata.as_os_str().to_owned()),
        "LOCALAPPDATA" => Some(local.as_os_str().to_owned()),
        "XDG_CONFIG_HOME" => Some(xdg_config.as_os_str().to_owned()),
        "XDG_DATA_HOME" => Some(xdg_data.as_os_str().to_owned()),
        _ => None,
    })
}

pub fn distribution_root(executable: &Path) -> Option<PathBuf> {
    executable.parent()?.parent().map(Path::to_path_buf)
}

pub fn modelm8_launcher(root: &Path) -> PathBuf {
    crate::platform::layout::modelm8_launcher(root)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    fn dirs(values: &[(&str, &str)]) -> UserDirectories {
        let values: HashMap<_, _> = values.iter().copied().collect();
        user_directories_from(|name| values.get(name).map(std::ffi::OsString::from))
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn macos_user_directories() {
        let root = Path::new("/Users/test/Library/Application Support/JAIne");
        assert_eq!(
            dirs(&[("HOME", "/Users/test")]),
            UserDirectories {
                config: Some(root.join("Config")),
                data: Some(root.join("Data")),
            }
        );
        assert_eq!(dirs(&[("HOME", "relative")]), dirs(&[]));
    }

    #[cfg(target_os = "windows")]
    #[test]
    fn windows_user_directories() {
        let result = dirs(&[
            ("APPDATA", r"C:\Users\test\AppData\Roaming"),
            ("LOCALAPPDATA", r"C:\Users\test\AppData\Local"),
        ]);
        assert_eq!(
            result.config,
            Some(PathBuf::from(r"C:\Users\test\AppData\Roaming\JAIne"))
        );
        assert_eq!(
            result.data,
            Some(PathBuf::from(r"C:\Users\test\AppData\Local\JAIne\Data"))
        );
        assert_eq!(dirs(&[("APPDATA", "relative")]), dirs(&[]));
    }

    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    #[test]
    fn xdg_paths_and_fallbacks() {
        assert_eq!(
            dirs(&[
                ("HOME", "/home/test"),
                ("XDG_CONFIG_HOME", "/custom/config"),
                ("XDG_DATA_HOME", "/custom/data")
            ]),
            UserDirectories {
                config: Some("/custom/config/jaine".into()),
                data: Some("/custom/data/jaine".into())
            }
        );
        assert_eq!(
            dirs(&[
                ("HOME", "/home/test"),
                ("XDG_CONFIG_HOME", "relative"),
                ("XDG_DATA_HOME", "")
            ]),
            UserDirectories {
                config: Some("/home/test/.config/jaine".into()),
                data: Some("/home/test/.local/share/jaine".into())
            }
        );
        assert_eq!(dirs(&[("HOME", "relative")]), dirs(&[]));
    }
}
