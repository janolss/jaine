//! Safe import of a chosen folder is not built for this system yet, so it fails
//! closed.

use std::{
    fs,
    path::{Path, PathBuf},
};

const UNSUPPORTED: &str = "Säker IMS-import av lokala filer stöds ännu inte på denna plattform";

pub(crate) struct Root;

impl Root {
    pub(crate) fn open(_: &Path) -> Result<Self, String> {
        Err(UNSUPPORTED.into())
    }

    pub(crate) fn list_files(&self, _: fn(&str) -> bool, _: usize) -> Result<Vec<PathBuf>, String> {
        Err(UNSUPPORTED.into())
    }

    pub(crate) fn open_file(&self, _: &Path) -> Result<fs::File, String> {
        Err(UNSUPPORTED.into())
    }
}

/// Follows links. It only verifies sources that an import has recorded, and no
/// import succeeds on this system.
pub(crate) fn open_unlinked(path: &Path) -> Result<fs::File, String> {
    fs::File::open(path).map_err(|error| error.to_string())
}
