//! Windows: fails closed until track D fills it in (ACL-based trusted directories and the
//! hash of `copilot.exe`).

use std::path::Path;

pub(crate) fn verified_cli(_: &Path) -> bool {
    false
}

pub(crate) fn private_directory(_: &Path) -> bool {
    false
}

pub(crate) fn trusted_directory(_: &Path, _: bool) -> bool {
    false
}
