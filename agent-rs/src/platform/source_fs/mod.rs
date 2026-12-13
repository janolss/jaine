//! Reading a folder that the user chose, without being led outside it by links.
//!
//! API (identical on every OS):
//!
//! * `Root::open` – holds the chosen folder open; refuses a link as the folder itself.
//! * `Root::list_files` – every regular file below it, as relative paths. Links are
//!   left out.
//! * `Root::open_file` – opens one of them a level at a time, refusing a link at any
//!   level, also one that replaced a folder after the listing.
//! * `open_unlinked` – opens a single file by path.
//!
//! The error texts are shown to the user.

#[cfg(unix)]
mod unix;
#[cfg(unix)]
pub(crate) use unix::*;

#[cfg(not(unix))]
mod windows;
#[cfg(not(unix))]
pub(crate) use windows::*;
