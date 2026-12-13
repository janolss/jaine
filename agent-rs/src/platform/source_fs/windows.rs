//! Links here are symbolic links and junctions. Other reparse points, such as a cloud
//! provider's files, are ordinary files and folders.
//!
//! A folder is held open without sharing delete access, so it cannot be renamed or
//! replaced by a link while something below it is read.

use std::{
    fs,
    os::windows::fs::{MetadataExt, OpenOptionsExt},
    path::{Component, Path, PathBuf},
};
use windows_sys::Win32::Storage::FileSystem::{
    FILE_ATTRIBUTE_REPARSE_POINT, FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_REPARSE_POINT,
    FILE_SHARE_READ, FILE_SHARE_WRITE,
};

pub(crate) struct Root {
    path: PathBuf,
    _held: fs::File,
}

/// Opens what the path names, without following a link there, and lets nobody delete or
/// rename it meanwhile. Writing is shared: a document may be open in its editor.
fn hold(path: &Path, flags: u32) -> Result<fs::File, String> {
    fs::OpenOptions::new()
        .read(true)
        .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT | flags)
        .open(path)
        .map_err(|error| error.to_string())
}

fn hold_folder(path: &Path) -> Result<fs::File, String> {
    let folder = hold(path, FILE_FLAG_BACKUP_SEMANTICS)?;
    let metadata = folder.metadata().map_err(|error| error.to_string())?;
    // False for a link, also one to a folder.
    if !metadata.file_type().is_dir() {
        return Err("Sökvägen är inte en mapp utan länk".into());
    }
    Ok(folder)
}

impl Root {
    pub(crate) fn open(path: &Path) -> Result<Self, String> {
        Ok(Self {
            path: path.to_path_buf(),
            _held: hold_folder(path)?,
        })
    }

    /// Fails as soon as there are more than `max` files. Names that `skip` rejects
    /// are neither listed nor entered.
    pub(crate) fn list_files(
        &self,
        skip: fn(&str) -> bool,
        max: usize,
    ) -> Result<Vec<PathBuf>, String> {
        let mut paths = Vec::new();
        list(&self.path, Path::new(""), skip, max, &mut paths)?;
        Ok(paths)
    }

    /// `relative` may only hold plain names. The result is a file; a folder is refused.
    pub(crate) fn open_file(&self, relative: &Path) -> Result<fs::File, String> {
        let components: Vec<_> = relative.components().collect();
        // A colon would name another data stream of a file.
        if components.is_empty()
            || components.iter().any(
                |c| !matches!(c, Component::Normal(name) if !name.to_string_lossy().contains(':')),
            )
        {
            return Err("Ogiltig källsökväg".into());
        }
        let mut path = self.path.clone();
        // Every folder on the way stays held until the file is open.
        let mut folders = Vec::new();
        for component in &components[..components.len() - 1] {
            path.push(component);
            folders.push(hold_folder(&path)?);
        }
        path.push(components[components.len() - 1]);
        open_unlinked(&path)
    }
}

/// The caller holds `folder` and every folder above it up to the chosen one.
fn list(
    folder: &Path,
    relative: &Path,
    skip: fn(&str) -> bool,
    max: usize,
    paths: &mut Vec<PathBuf>,
) -> Result<(), String> {
    for entry in fs::read_dir(folder).map_err(|error| error.to_string())? {
        let entry = entry.map_err(|error| error.to_string())?;
        let name = entry.file_name();
        if skip(&name.to_string_lossy()) {
            continue;
        }
        let kind = entry.file_type().map_err(|error| error.to_string())?;
        let child = relative.join(&name);
        if kind.is_dir() {
            let path = entry.path();
            let _held = hold_folder(&path)?;
            list(&path, &child, skip, max, paths)?;
        } else if kind.is_file() {
            paths.push(child);
            if paths.len() > max {
                return Err(format!("Mappen innehåller fler än {max} filer"));
            }
        }
    }
    Ok(())
}

/// Refuses a link as the file itself. Links among its folders are followed.
pub(crate) fn open_unlinked(path: &Path) -> Result<fs::File, String> {
    let file = hold(path, 0)?;
    let metadata = file.metadata().map_err(|error| error.to_string())?;
    if metadata.file_type().is_symlink() {
        return Err("Källan kunde inte öppnas utan länkar".into());
    }
    if metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
        // Not a link: let its provider serve the content. `file` keeps it in place meanwhile.
        return fs::File::open(path).map_err(|error| error.to_string());
    }
    Ok(file)
}

#[cfg(test)]
mod tests {
    use std::{io::Read, process::Command};

    use super::*;

    fn junction(link: &Path, target: &Path) {
        let made = Command::new("cmd")
            .args(["/C", "mklink", "/J"])
            .arg(link)
            .arg(target)
            .output()
            .unwrap();
        assert!(made.status.success(), "{made:?}");
    }

    #[test]
    fn a_folder_replaced_by_a_junction_after_the_listing_is_refused() {
        let base = std::env::temp_dir().join(format!("source-fs-test-{}", uuid::Uuid::new_v4()));
        let (chosen, outside) = (base.join("chosen"), base.join("outside"));
        fs::create_dir_all(chosen.join("folder")).unwrap();
        fs::create_dir(&outside).unwrap();
        fs::write(chosen.join("folder").join("source.txt"), "inside").unwrap();
        fs::write(outside.join("source.txt"), "outside").unwrap();

        let root = Root::open(&chosen).unwrap();
        let listed = root.list_files(|_| false, 10).unwrap();
        assert_eq!(listed, [Path::new("folder").join("source.txt")]);
        let mut text = String::new();
        root.open_file(&listed[0])
            .unwrap()
            .read_to_string(&mut text)
            .unwrap();
        assert_eq!(text, "inside");
        // The chosen folder is held: nobody can swap it for a link.
        assert!(fs::rename(&chosen, base.join("elsewhere")).is_err());

        fs::rename(chosen.join("folder"), chosen.join("moved")).unwrap();
        junction(&chosen.join("folder"), &outside);
        assert!(root.open_file(&listed[0]).is_err());
        for path in ["", r"..\outside\source.txt", r"C:\Windows", "moved:stream"] {
            assert!(root.open_file(Path::new(path)).is_err(), "{path}");
        }
        assert_eq!(
            root.list_files(|_| false, 10).unwrap(),
            [Path::new("moved").join("source.txt")]
        );
        assert!(
            root.list_files(|_| false, 0)
                .unwrap_err()
                .contains("fler än 0")
        );
        assert!(Root::open(&chosen.join("folder")).is_err());
        drop(root);
        fs::remove_dir(chosen.join("folder")).unwrap();
        fs::remove_dir_all(base).unwrap();
    }
}
