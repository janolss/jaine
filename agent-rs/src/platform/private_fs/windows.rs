//! Windows implementation (section 3.2 of the plan).
//!
//! "Private" means: owned by the user of the process token, a DACL with allow entries only
//! for that user, `SYSTEM` and `Administrators`, never a reparse point (symbolic link or
//! junction), and link count 1 for files. New files and directories get a protected DACL in
//! the creating call itself, so there is no window in which they are readable by others.
//! Every open shares read, write and delete, so a file can be removed or replaced while it is
//! open elsewhere. Error texts are identical to the Unix implementation.

use std::ffi::{OsString, c_void};
use std::fs::{self, File};
use std::io::Write;
use std::os::windows::ffi::{OsStrExt, OsStringExt};
use std::os::windows::fs::MetadataExt;
use std::os::windows::io::{AsRawHandle, FromRawHandle};
use std::path::{Component, Path, PathBuf, Prefix};
use std::sync::OnceLock;

use windows_sys::Win32::Foundation::{
    CloseHandle, ERROR_ACCESS_DENIED, ERROR_INVALID_FUNCTION, ERROR_NOT_SUPPORTED, GENERIC_READ,
    GENERIC_WRITE, HANDLE, INVALID_HANDLE_VALUE, LocalFree,
};
use windows_sys::Win32::Security::Authorization::{
    ConvertSidToStringSidW, ConvertStringSecurityDescriptorToSecurityDescriptorW, GetSecurityInfo,
    SDDL_REVISION_1, SE_FILE_OBJECT,
};
use windows_sys::Win32::Security::{
    ACCESS_ALLOWED_ACE, ACE_HEADER, ACL, DACL_SECURITY_INFORMATION, GetAce, GetTokenInformation,
    OWNER_SECURITY_INFORMATION, PSECURITY_DESCRIPTOR, PSID, SECURITY_ATTRIBUTES, TOKEN_QUERY,
    TOKEN_USER, TokenUser,
};
use windows_sys::Win32::Storage::FileSystem::{
    BY_HANDLE_FILE_INFORMATION, CREATE_NEW, CreateDirectoryW, CreateFileW, FILE_APPEND_DATA,
    FILE_ATTRIBUTE_DIRECTORY, FILE_ATTRIBUTE_NORMAL, FILE_ATTRIBUTE_REPARSE_POINT,
    FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_REPARSE_POINT, FILE_GENERIC_READ, FILE_SHARE_DELETE,
    FILE_SHARE_READ, FILE_SHARE_WRITE, FlushFileBuffers, GetFileInformationByHandle, OPEN_ALWAYS,
    OPEN_EXISTING, READ_CONTROL,
};
use windows_sys::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};

const SID_SYSTEM: &str = "S-1-5-18";
const SID_ADMINISTRATORS: &str = "S-1-5-32-544";

const ACCESS_ALLOWED_ACE_TYPE: u8 = 0;
const ACCESS_DENIED_ACE_TYPE: u8 = 1;
const ACCESS_DENIED_OBJECT_ACE_TYPE: u8 = 6;
const ACCESS_DENIED_CALLBACK_ACE_TYPE: u8 = 10;
const ACCESS_DENIED_CALLBACK_OBJECT_ACE_TYPE: u8 = 12;

// ---- Small helpers ----

/// The path as a NUL-terminated UTF-16 string. Absolute paths get the `\\?\` prefix so that
/// they may be longer than 260 characters; anything else is passed on unchanged.
fn wide(path: &Path) -> Vec<u16> {
    let mut text = extended(path).unwrap_or_else(|| path.as_os_str().to_owned());
    text.push("\0");
    text.encode_wide().collect()
}

fn extended(path: &Path) -> Option<OsString> {
    let mut out = OsString::new();
    let mut parts = path.components().peekable();
    match parts.next()? {
        Component::Prefix(prefix) => {
            match prefix.kind() {
                Prefix::Disk(_) => {
                    out.push(r"\\?\");
                    out.push(prefix.as_os_str());
                }
                Prefix::UNC(..) => {
                    out.push(r"\\?\UNC\");
                    let text: Vec<u16> = prefix.as_os_str().encode_wide().skip(2).collect();
                    out.push(OsString::from_wide(&text));
                }
                // Already verbatim or a device path.
                _ => out.push(prefix.as_os_str()),
            }
            if !matches!(parts.peek(), Some(Component::RootDir)) {
                return None;
            }
        }
        _ => return None,
    }
    for part in parts {
        match part {
            Component::RootDir => out.push(r"\"),
            Component::Normal(name) => {
                if out.encode_wide().last() != Some(u16::from(b'\\')) {
                    out.push(r"\");
                }
                out.push(name);
            }
            Component::CurDir => {}
            // `\\?\` turns off the resolution of `..`.
            _ => return None,
        }
    }
    Some(out)
}

fn wide_to_string(mut pointer: *const u16) -> String {
    let mut units = Vec::new();
    unsafe {
        while *pointer != 0 {
            units.push(*pointer);
            pointer = pointer.add(1);
        }
    }
    String::from_utf16_lossy(&units)
}

fn sid_string(sid: PSID) -> Option<String> {
    let mut text = std::ptr::null_mut();
    if unsafe { ConvertSidToStringSidW(sid, &mut text) } == 0 {
        return None;
    }
    let result = wide_to_string(text);
    unsafe { LocalFree(text as *mut c_void) };
    Some(result)
}

/// The SID of the user of the process token, as text, found once.
fn user_sid() -> Option<&'static str> {
    static SID: OnceLock<Option<String>> = OnceLock::new();
    SID.get_or_init(|| {
        let mut token: HANDLE = std::ptr::null_mut();
        if unsafe { OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) } == 0 {
            return None;
        }
        let mut needed = 0u32;
        unsafe { GetTokenInformation(token, TokenUser, std::ptr::null_mut(), 0, &mut needed) };
        // A u64 buffer keeps the TOKEN_USER structure aligned.
        let mut buffer = vec![0u64; (needed as usize).div_ceil(8).max(1)];
        let ok = unsafe {
            GetTokenInformation(
                token,
                TokenUser,
                buffer.as_mut_ptr() as *mut c_void,
                (buffer.len() * 8) as u32,
                &mut needed,
            )
        } != 0;
        let sid = ok.then(|| {
            let user = unsafe { &*(buffer.as_ptr() as *const TOKEN_USER) };
            sid_string(user.User.Sid)
        });
        unsafe { CloseHandle(token) };
        sid.flatten()
    })
    .as_deref()
}

/// A security descriptor allocated by the system, freed with `LocalFree`.
struct Descriptor(PSECURITY_DESCRIPTOR);

impl Drop for Descriptor {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe { LocalFree(self.0) };
        }
    }
}

/// Runs `action` with attributes that give the new object a protected DACL for the user and
/// `SYSTEM` only, owned by the user. Fails closed if the descriptor cannot be built.
fn with_private_attributes<T>(
    action: impl FnOnce(*const SECURITY_ATTRIBUTES) -> T,
) -> std::io::Result<T> {
    let sid = user_sid().ok_or_else(|| std::io::Error::other("no user SID"))?;
    let sddl: Vec<u16> = format!("O:{sid}D:P(A;OICI;FA;;;{sid})(A;OICI;FA;;;SY)\0")
        .encode_utf16()
        .collect();
    let mut raw: PSECURITY_DESCRIPTOR = std::ptr::null_mut();
    if unsafe {
        ConvertStringSecurityDescriptorToSecurityDescriptorW(
            sddl.as_ptr(),
            SDDL_REVISION_1,
            &mut raw,
            std::ptr::null_mut(),
        )
    } == 0
    {
        return Err(std::io::Error::last_os_error());
    }
    let descriptor = Descriptor(raw);
    let attributes = SECURITY_ATTRIBUTES {
        nLength: size_of::<SECURITY_ATTRIBUTES>() as u32,
        lpSecurityDescriptor: descriptor.0,
        bInheritHandle: 0,
    };
    Ok(action(&attributes))
}

/// Opens or creates a file or directory handle without following a reparse point.
fn open_handle(
    path: &Path,
    access: u32,
    disposition: u32,
    directory: bool,
    private_attributes: bool,
) -> std::io::Result<File> {
    let name = wide(path);
    let mut flags = FILE_ATTRIBUTE_NORMAL | FILE_FLAG_OPEN_REPARSE_POINT;
    if directory {
        flags |= FILE_FLAG_BACKUP_SEMANTICS;
    }
    let open = |attributes: *const SECURITY_ATTRIBUTES| -> std::io::Result<File> {
        let handle = unsafe {
            CreateFileW(
                name.as_ptr(),
                access,
                FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
                attributes,
                disposition,
                flags,
                std::ptr::null_mut(),
            )
        };
        if handle == INVALID_HANDLE_VALUE {
            Err(std::io::Error::last_os_error())
        } else {
            Ok(unsafe { File::from_raw_handle(handle) })
        }
    };
    if private_attributes {
        with_private_attributes(open)?
    } else {
        open(std::ptr::null())
    }
}

fn file_info(file: &File) -> std::io::Result<BY_HANDLE_FILE_INFORMATION> {
    let mut info: BY_HANDLE_FILE_INFORMATION = unsafe { std::mem::zeroed() };
    if unsafe { GetFileInformationByHandle(file.as_raw_handle(), &mut info) } == 0 {
        return Err(std::io::Error::last_os_error());
    }
    Ok(info)
}

/// The owner and the DACL entries as `(ACE type, SID text)`. `None` if the descriptor cannot
/// be read or the object has no DACL (which grants everyone full access). The SID text is
/// only filled in for allow entries.
fn security(file: &File) -> Option<(String, Vec<(u8, String)>)> {
    let mut owner: PSID = std::ptr::null_mut();
    let mut dacl: *mut ACL = std::ptr::null_mut();
    let mut descriptor: PSECURITY_DESCRIPTOR = std::ptr::null_mut();
    let status = unsafe {
        GetSecurityInfo(
            file.as_raw_handle(),
            SE_FILE_OBJECT,
            OWNER_SECURITY_INFORMATION | DACL_SECURITY_INFORMATION,
            &mut owner,
            std::ptr::null_mut(),
            &mut dacl,
            std::ptr::null_mut(),
            &mut descriptor,
        )
    };
    if status != 0 {
        return None;
    }
    // Frees the descriptor, which owns the memory that `owner` and `dacl` point into.
    let _guard = Descriptor(descriptor);
    if owner.is_null() || dacl.is_null() {
        return None;
    }
    let owner = sid_string(owner)?;
    let mut entries = Vec::new();
    for index in 0..unsafe { (*dacl).AceCount } {
        let mut ace: *mut c_void = std::ptr::null_mut();
        if unsafe { GetAce(dacl, u32::from(index), &mut ace) } == 0 || ace.is_null() {
            return None;
        }
        let kind = unsafe { (*(ace as *const ACE_HEADER)).AceType };
        let sid = if kind == ACCESS_ALLOWED_ACE_TYPE {
            let allowed = ace as *const ACCESS_ALLOWED_ACE;
            sid_string(unsafe { std::ptr::addr_of!((*allowed).SidStart) } as PSID)?
        } else {
            String::new()
        };
        entries.push((kind, sid));
    }
    Some((owner, entries))
}

fn trusted_sid(sid: &str) -> bool {
    sid == SID_SYSTEM || sid == SID_ADMINISTRATORS || Some(sid) == user_sid()
}

/// Owned by the user and no allow entry for anybody but the user, `SYSTEM` and
/// `Administrators`. Deny entries are accepted; any entry of another kind is not.
fn acl_private(file: &File) -> bool {
    let Some(user) = user_sid() else {
        return false;
    };
    let Some((owner, entries)) = security(file) else {
        return false;
    };
    owner == user
        && entries.iter().all(|(kind, sid)| match *kind {
            ACCESS_ALLOWED_ACE_TYPE => trusted_sid(sid),
            ACCESS_DENIED_ACE_TYPE
            | ACCESS_DENIED_OBJECT_ACE_TYPE
            | ACCESS_DENIED_CALLBACK_ACE_TYPE
            | ACCESS_DENIED_CALLBACK_OBJECT_ACE_TYPE => true,
            _ => false,
        })
}

fn is_reparse(attributes: u32) -> bool {
    attributes & FILE_ATTRIBUTE_REPARSE_POINT != 0
}

fn is_directory(attributes: u32) -> bool {
    attributes & FILE_ATTRIBUTE_DIRECTORY != 0
}

// ---- Meaning of the Unix helper names on Windows ----

/// On Unix: no extended ACL. On Windows this is the whole handle check that `private` cannot
/// do from `std` metadata: not a reparse point, link count 1 for a file, and owner and DACL
/// as for `no_acl_grants`.
pub(crate) fn no_extended_acl(file: &File) -> bool {
    file_info(file).is_ok_and(|info| {
        !is_reparse(info.dwFileAttributes)
            && (is_directory(info.dwFileAttributes) || info.nNumberOfLinks == 1)
    }) && acl_private(file)
}

/// The owner is the user and the DACL grants nothing to anybody else.
pub(crate) fn no_acl_grants(file: &File) -> bool {
    acl_private(file)
}

/// The part of "private" that `std` metadata can tell: the right kind and not a reparse
/// point. Ownership, DACL and link count need the handle; callers always pair this with
/// `no_extended_acl`, which checks them.
pub(crate) fn private(metadata: &fs::Metadata, directory: bool) -> bool {
    let kind = if directory {
        metadata.is_dir()
    } else {
        metadata.is_file()
    };
    kind && !is_reparse(metadata.file_attributes())
}

// ---- Directories ----

fn sync_parent(path: &Path) -> Result<(), String> {
    let parent = path.parent().ok_or("invalid session directory")?;
    sync_dir(parent).map_err(|_| "cannot sync session directory parent".into())
}

fn create_private_directory(path: &Path) -> std::io::Result<()> {
    let name = wide(path);
    with_private_attributes(|attributes| {
        if unsafe { CreateDirectoryW(name.as_ptr(), attributes) } == 0 {
            Err(std::io::Error::last_os_error())
        } else {
            Ok(())
        }
    })?
}

pub(crate) fn private_dir(path: &Path) -> Result<(), String> {
    match fs::symlink_metadata(path) {
        Ok(m) if private(&m, true) => {
            let dir = open_handle(path, READ_CONTROL, OPEN_EXISTING, true, false)
                .map_err(|_| "cannot inspect session directory")?;
            let Ok(info) = file_info(&dir) else {
                return Err("cannot inspect session directory".into());
            };
            if is_reparse(info.dwFileAttributes) || !is_directory(info.dwFileAttributes) {
                return Err("session directory is not private or is a symlink".into());
            }
            if acl_private(&dir) {
                Ok(())
            } else {
                Err("session directory has an unsafe ACL".into())
            }
        }
        Ok(_) => Err("session directory is not private or is a symlink".into()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            match create_private_directory(path) {
                Ok(()) => {}
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
                Err(_) => return Err("cannot create session directory".into()),
            }
            sync_parent(path)?;
            private_dir(path)
        }
        Err(_) => Err("cannot inspect session directory".into()),
    }
}

pub(crate) fn create_parents(path: &Path) -> Result<(), String> {
    let mut current = PathBuf::new();
    for component in path.components() {
        match component {
            Component::Prefix(_) => {
                // A drive or share has nothing to check or create on its own.
                current.push(component);
                continue;
            }
            Component::RootDir | Component::Normal(_) => current.push(component),
            _ => return Err("invalid OS data path".into()),
        }
        let is_plain_dir = |m: &fs::Metadata| m.is_dir() && !is_reparse(m.file_attributes());
        match fs::symlink_metadata(&current) {
            Ok(m) if is_plain_dir(&m) => {}
            Ok(_) => return Err("OS data path contains a symlink or non-directory".into()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                match create_private_directory(&current) {
                    Ok(()) => {}
                    Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
                        let m = fs::symlink_metadata(&current)
                            .map_err(|_| "cannot inspect OS data path")?;
                        if !is_plain_dir(&m) {
                            return Err("OS data path contains a symlink or non-directory".into());
                        }
                    }
                    Err(_) => return Err("cannot create OS data directory".into()),
                }
                sync_parent(&current)?;
            }
            Err(_) => return Err("cannot inspect OS data path".into()),
        }
    }
    Ok(())
}

/// Whether the directory exists and is private; `Ok(false)` if it does not exist.
pub(crate) fn existing_private_dir(path: &Path) -> Result<bool, String> {
    match fs::symlink_metadata(path) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(_) => Err("cannot inspect session directory".into()),
        Ok(_) => private_dir(path).map(|()| true),
    }
}

// ---- Files ----

pub(crate) fn open_private(path: &Path, create: bool) -> Result<File, String> {
    let disposition = if create { OPEN_ALWAYS } else { OPEN_EXISTING };
    open_checked(path, GENERIC_READ | GENERIC_WRITE, disposition)
}

/// Opens, creating if needed, a private file whose writes always go to its end.
pub(crate) fn open_private_append(path: &Path) -> Result<File, String> {
    open_checked(path, FILE_GENERIC_READ | FILE_APPEND_DATA, OPEN_ALWAYS)
}

fn open_checked(path: &Path, access: u32, disposition: u32) -> Result<File, String> {
    let file = open_handle(path, access, disposition, false, true)
        .map_err(|_| "cannot open session file")?;
    let info = file_info(&file).map_err(|_| "cannot inspect session file")?;
    if is_reparse(info.dwFileAttributes)
        || is_directory(info.dwFileAttributes)
        || info.nNumberOfLinks != 1
        || !acl_private(&file)
    {
        return Err("session file is not private or is not a regular file".into());
    }
    Ok(file)
}

/// The first `limit` bytes of a private file, or nothing if it cannot be trusted.
pub(crate) fn read_private(path: &Path, limit: u64) -> Option<Vec<u8>> {
    use std::io::Read;
    let mut bytes = Vec::new();
    open_private(path, false)
        .ok()?
        .take(limit)
        .read_to_end(&mut bytes)
        .ok()?;
    Some(bytes)
}

pub(crate) fn private_exists(path: &Path) -> bool {
    open_private(path, false).is_ok()
}

/// Replaces the whole file, so an interrupted write leaves the earlier content.
pub(crate) fn replace_private(path: &Path, bytes: &[u8]) -> Result<(), String> {
    let new = path.with_extension(format!("{}.new", uuid::Uuid::new_v4()));
    let written = open_private(&new, true).and_then(|mut file| {
        file.write_all(bytes)
            .and_then(|()| file.sync_all())
            .map_err(|error| error.to_string())
    });
    // The temporary file is closed at this point, before it is renamed.
    let written = written.and_then(|()| fs::rename(&new, path).map_err(|e| e.to_string()));
    if written.is_err() {
        let _ = fs::remove_file(&new);
    }
    written
}

/// Creates a new private file; fails if it exists. Never follows a reparse point.
pub(crate) fn create_new_private(path: &Path) -> Result<File, String> {
    let file = open_handle(path, GENERIC_WRITE | READ_CONTROL, CREATE_NEW, false, true)
        .map_err(|_| "cannot create session data")?;
    if !is_private_file(&file) {
        return Err("new session data is not private".into());
    }
    Ok(file)
}

/// Renames over an existing file; the old content is replaced.
pub(crate) fn rename_replace(from: &Path, to: &Path) -> std::io::Result<()> {
    fs::rename(from, to)
}

/// Makes a change in the directory durable where Windows allows it. A directory that cannot
/// be opened for flushing (access denied, or a file system without support) counts as
/// success: NTFS journals its metadata.
pub(crate) fn sync_dir(path: &Path) -> std::io::Result<()> {
    let unsupported = |error: &std::io::Error| {
        matches!(
            error.raw_os_error().map(|code| code as u32),
            Some(ERROR_ACCESS_DENIED | ERROR_INVALID_FUNCTION | ERROR_NOT_SUPPORTED)
        )
    };
    let dir = match open_handle(path, GENERIC_WRITE, OPEN_EXISTING, true, false) {
        Ok(dir) => dir,
        Err(error) if unsupported(&error) => return Ok(()),
        Err(error) => return Err(error),
    };
    if unsafe { FlushFileBuffers(dir.as_raw_handle()) } == 0 {
        let error = std::io::Error::last_os_error();
        if !unsupported(&error) {
            return Err(error);
        }
    }
    Ok(())
}

/// Owned by the user, DACL only for the user, `SYSTEM` and `Administrators`, a regular file
/// with one link.
pub(crate) fn is_private_file(file: &File) -> bool {
    file_info(file).is_ok_and(|info| {
        !is_reparse(info.dwFileAttributes)
            && !is_directory(info.dwFileAttributes)
            && info.nNumberOfLinks == 1
    }) && acl_private(file)
}

/// Owned by the user, DACL only for the user, `SYSTEM` and `Administrators`, a directory.
pub(crate) fn is_private_dir(file: &File) -> bool {
    file_info(file)
        .is_ok_and(|info| !is_reparse(info.dwFileAttributes) && is_directory(info.dwFileAttributes))
        && acl_private(file)
}

pub(crate) fn link_count(file: &File) -> std::io::Result<u64> {
    file_info(file).map(|info| u64::from(info.nNumberOfLinks))
}

/// What identifies a file on its volume: (volume serial number, file index).
pub(crate) fn file_identity(file: &File) -> std::io::Result<(u64, u64)> {
    file_info(file).map(|info| {
        (
            u64::from(info.dwVolumeSerialNumber),
            u64::from(info.nFileIndexHigh) << 32 | u64::from(info.nFileIndexLow),
        )
    })
}

#[cfg(test)]
#[path = "windows_tests.rs"]
mod tests;
