//! Putting the Modeling Tool plugin where Modeling Tool loads extensions from.

use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};

/// The `ext` folder of the newest Modeling Tool version under `~/.2conciliate/local`
/// (for example `2026.1.12/ext`). Folders that are not versions, such as
/// `Launcher`, and versions without an `ext` folder are skipped.
pub fn find_ext_dir(conciliate: &Path) -> Option<PathBuf> {
    let version = |name: &str| -> Option<Vec<u32>> {
        name.split('.').map(|part| part.parse().ok()).collect()
    };
    std::fs::read_dir(conciliate.join("local"))
        .ok()?
        .flatten()
        .filter_map(|entry| {
            let ext = entry.path().join("ext");
            let number = version(entry.file_name().to_str()?)?;
            ext.is_dir().then_some((number, ext))
        })
        .max_by(|a, b| a.0.cmp(&b.0))
        .map(|(_, ext)| ext)
}

/// `plugin/jaine.jar` of the agent distribution, if it is there and matches the
/// checksum that was written next to it.
pub fn find_jar(root: &Path) -> Option<PathBuf> {
    let jar = root.join("plugin/jaine.jar");
    let expected = std::fs::read_to_string(root.join("plugin/jaine.jar.sha256")).ok()?;
    let expected = expected.split_whitespace().next()?;
    let actual = hex(&Sha256::digest(std::fs::read(&jar).ok()?));
    (actual == expected).then_some(jar)
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

/// Copies the plugin as `jaine.jar`. It is written under another name first, so
/// that Modeling Tool never sees a half-written file, and then renamed.
pub fn install(jar: &Path, ext: &Path) -> Result<PathBuf, String> {
    let target = ext.join("jaine.jar");
    let partial = ext.join(".jaine.jar.partial");
    std::fs::copy(jar, &partial)
        .map_err(|error| format!("Kunde inte kopiera pluginet: {error}"))?;
    std::fs::rename(&partial, &target).map_err(|error| {
        let _ = std::fs::remove_file(&partial);
        format!(
            "Kunde inte kopiera pluginet till {}: {error}",
            ext.display()
        )
    })?;
    Ok(target)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dirs(root: &Path, names: &[&str]) {
        for name in names {
            std::fs::create_dir_all(root.join("local").join(name)).unwrap();
        }
    }

    #[test]
    fn the_newest_version_with_an_ext_folder_is_used() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(find_ext_dir(dir.path()), None);
        dirs(
            dir.path(),
            &[
                "2025.2.22/ext",
                "2026.1.10/ext",
                "2026.1.12",
                "5.5.2",
                "Launcher/ext",
            ],
        );
        // 2026.1.12 has no ext folder, and Launcher is not a version.
        assert_eq!(
            find_ext_dir(dir.path()),
            Some(dir.path().join("local/2026.1.10/ext"))
        );
        dirs(dir.path(), &["2026.1.12/ext", "2026.1.9/ext"]);
        // Versions are compared by number: 12 is newer than 9 and 10.
        assert_eq!(
            find_ext_dir(dir.path()),
            Some(dir.path().join("local/2026.1.12/ext"))
        );
    }

    fn distribution(dir: &Path, jar: &[u8], sum: &str) {
        std::fs::create_dir_all(dir.join("plugin")).unwrap();
        std::fs::write(dir.join("plugin/jaine.jar"), jar).unwrap();
        std::fs::write(
            dir.join("plugin/jaine.jar.sha256"),
            format!("{sum}  jaine.jar\n"),
        )
        .unwrap();
    }

    #[test]
    fn the_jar_must_match_its_checksum() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(find_jar(dir.path()), None);
        let good = hex(&Sha256::digest(b"jar"));
        distribution(dir.path(), b"jar", &good);
        assert_eq!(
            find_jar(dir.path()),
            Some(dir.path().join("plugin/jaine.jar"))
        );
        distribution(dir.path(), b"changed", &good);
        assert_eq!(find_jar(dir.path()), None);
    }

    #[test]
    fn the_plugin_is_copied_and_replaced_without_leaving_a_partial_file() {
        let dir = tempfile::tempdir().unwrap();
        let ext = dir.path().join("ext");
        std::fs::create_dir(&ext).unwrap();
        let jar = dir.path().join("new.jar");
        std::fs::write(&jar, "new").unwrap();
        std::fs::write(ext.join("jaine.jar"), "old").unwrap();
        let target = install(&jar, &ext).unwrap();
        assert_eq!(target, ext.join("jaine.jar"));
        assert_eq!(std::fs::read_to_string(&target).unwrap(), "new");
        assert_eq!(std::fs::read_dir(&ext).unwrap().count(), 1);
        assert!(install(&dir.path().join("missing.jar"), &ext).is_err());
        assert!(install(&jar, &dir.path().join("no-such-folder")).is_err());
    }
}
