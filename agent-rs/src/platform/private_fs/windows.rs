//! Windows implementation: fails closed until track A fills it in.
//! The contract is described in `platform/mod.rs` and section 3.2 of the plan.

use std::fs::File;
use std::path::Path;

const UNSUPPORTED: &str = "private files are not supported on this platform yet";

pub(crate) fn no_extended_acl(_: &File) -> bool {
    false
}

pub(crate) fn no_acl_grants(_: &File) -> bool {
    false
}

pub(crate) fn private(_: &std::fs::Metadata, _: bool) -> bool {
    false
}

pub(crate) fn private_dir(_: &Path) -> Result<(), String> {
    Err(UNSUPPORTED.into())
}

pub(crate) fn create_parents(_: &Path) -> Result<(), String> {
    Err(UNSUPPORTED.into())
}

pub(crate) fn open_private(_: &Path, _: bool) -> Result<File, String> {
    Err(UNSUPPORTED.into())
}

pub(crate) fn read_private(_: &Path, _: u64) -> Option<Vec<u8>> {
    None
}

pub(crate) fn private_exists(_: &Path) -> bool {
    false
}

pub(crate) fn replace_private(_: &Path, _: &[u8]) -> Result<(), String> {
    Err(UNSUPPORTED.into())
}

pub(crate) fn open_private_append(_: &Path) -> Result<File, String> {
    Err(UNSUPPORTED.into())
}

pub(crate) fn create_new_private(_: &Path) -> Result<File, String> {
    Err(UNSUPPORTED.into())
}

pub(crate) fn existing_private_dir(_: &Path) -> Result<bool, String> {
    Err(UNSUPPORTED.into())
}

pub(crate) fn rename_replace(from: &Path, to: &Path) -> std::io::Result<()> {
    std::fs::rename(from, to)
}

pub(crate) fn sync_dir(_: &Path) -> std::io::Result<()> {
    Ok(())
}

pub(crate) fn is_private_file(_: &File) -> bool {
    false
}

pub(crate) fn is_private_dir(_: &File) -> bool {
    false
}

pub(crate) fn link_count(_: &File) -> std::io::Result<u64> {
    Err(std::io::Error::other(UNSUPPORTED))
}

pub(crate) fn file_identity(_: &File) -> std::io::Result<(u64, u64)> {
    Err(std::io::Error::other(UNSUPPORTED))
}
