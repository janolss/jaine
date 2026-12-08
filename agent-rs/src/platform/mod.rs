//! Everything that depends on the operating system lives here.
//!
//! The rest of the agent must not use `libc`, `std::os::unix`, `std::os::windows` or
//! `#[cfg(unix|windows)]` in production code; it calls the functions below, which have the
//! same signature and the same meaning on every supported OS (macOS and Windows; the Unix
//! implementations also build on Linux, which is only a CI check).
//!
//! What the words mean on each OS:
//!
//! * **private** – a file or directory that only the current user (and, on Windows, `SYSTEM`
//!   and `Administrators`) can read and change: Unix owner = effective user and no group or
//!   world permission bits, no extended ACL on macOS, link count 1 for files, never a symbolic
//!   link. Windows owner = the user's SID, a DACL with allow entries only for the user, `SYSTEM`
//!   and `Administrators`, and never a reparse point (symbolic link or junction), link count 1
//!   for files.
//! * **trusted directory** – every directory on the path is owned by the user, an administrator
//!   or `root`/`SYSTEM`/`TrustedInstaller` and nobody else can write to it.
//! * **atomic replace** – the new content is written to a temporary private file, synced and
//!   renamed over the old file; the directory is synced afterwards where the OS supports it.
//!
//! Windows implementations are filled in by the platform work tracks; until then they fail
//! closed (an error or `false`), never open.

// The tracks that follow phase 0 use the parts that are not used yet.
#![allow(dead_code)]

pub(crate) mod layout;
pub(crate) mod private_fs;
pub(crate) mod process;
pub(crate) mod shell;
pub(crate) mod source_fs;
pub(crate) mod trust;
