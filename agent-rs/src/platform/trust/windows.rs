//! Windows: trusted directories by owner and ACL, and the hash of `copilot.exe`
//! (section 3.2 of the plan).
//!
//! A directory is trusted when every component of its path, the root included, is a real
//! directory (no symbolic link, junction or other reparse point), is owned by the current user,
//! Administrators, SYSTEM or TrustedInstaller, and has no allow entry that lets anyone else
//! write, delete, change the permissions or take ownership. The directory that contains the
//! program (the leaf) must also not let anyone else add entries. Ancestors may let others add
//! entries (the root of a drive does for ordinary users), because that does not let them replace
//! an existing entry.

use crate::platform::private_fs;
use std::fs::File;
use std::os::windows::fs::OpenOptionsExt;
use std::os::windows::io::AsRawHandle;
use std::path::{Component, Path, PathBuf};
use std::sync::OnceLock;
use windows_sys::Win32::Foundation::{CloseHandle, GENERIC_ALL, GENERIC_WRITE, HANDLE, LocalFree};
use windows_sys::Win32::Security::Authorization::{
    ConvertStringSidToSidW, GetSecurityInfo, SE_FILE_OBJECT,
};
use windows_sys::Win32::Security::{
    ACE_HEADER, ACL, DACL_SECURITY_INFORMATION, EqualSid, GetAce, GetLengthSid,
    GetTokenInformation, INHERIT_ONLY_ACE, OWNER_SECURITY_INFORMATION, PSECURITY_DESCRIPTOR, PSID,
    TOKEN_QUERY, TOKEN_USER, TokenUser,
};
use windows_sys::Win32::Storage::FileSystem::{
    BY_HANDLE_FILE_INFORMATION, DELETE, FILE_ADD_FILE, FILE_ADD_SUBDIRECTORY, FILE_APPEND_DATA,
    FILE_ATTRIBUTE_DIRECTORY, FILE_ATTRIBUTE_REPARSE_POINT, FILE_DELETE_CHILD,
    FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_REPARSE_POINT, FILE_READ_ATTRIBUTES,
    FILE_SHARE_DELETE, FILE_SHARE_READ, FILE_SHARE_WRITE, FILE_WRITE_DATA,
    GetFileInformationByHandle, READ_CONTROL, WRITE_DAC, WRITE_OWNER,
};
use windows_sys::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};

const ADMINISTRATORS: &str = "S-1-5-32-544";
const SYSTEM: &str = "S-1-5-18";
const TRUSTED_INSTALLER: &str = "S-1-5-80-956008885-3418522649-1831038044-1853292631-2271478464";

/// Rights that let someone replace or change an existing entry of a directory.
const CHANGE_RIGHTS: u32 =
    FILE_DELETE_CHILD | DELETE | WRITE_DAC | WRITE_OWNER | GENERIC_ALL | GENERIC_WRITE;
/// Rights that let someone add entries to a directory (also covered by `GENERIC_WRITE`).
const ADD_RIGHTS: u32 = FILE_ADD_FILE | FILE_ADD_SUBDIRECTORY | FILE_WRITE_DATA | FILE_APPEND_DATA;

/// A SID kept as bytes.
struct Sid(Vec<u8>);

impl Sid {
    fn ptr(&self) -> PSID {
        self.0.as_ptr() as PSID
    }

    fn from_ptr(sid: PSID) -> Option<Self> {
        if sid.is_null() {
            return None;
        }
        // SAFETY: `sid` points to a valid SID, whose length is asked for and then copied.
        let bytes = unsafe {
            let length = GetLengthSid(sid) as usize;
            if length == 0 {
                return None;
            }
            std::slice::from_raw_parts(sid as *const u8, length).to_vec()
        };
        Some(Self(bytes))
    }

    fn parse(text: &str) -> Option<Self> {
        let wide: Vec<u16> = text.encode_utf16().chain(Some(0)).collect();
        let mut sid: PSID = std::ptr::null_mut();
        // SAFETY: `wide` is NUL-terminated; the allocated SID is copied and freed.
        unsafe {
            if ConvertStringSidToSidW(wide.as_ptr(), &mut sid) == 0 {
                return None;
            }
            let copy = Self::from_ptr(sid);
            LocalFree(sid as _);
            copy
        }
    }

    fn is(&self, other: PSID) -> bool {
        // SAFETY: both pointers are valid SIDs.
        !other.is_null() && unsafe { EqualSid(self.ptr(), other) } != 0
    }
}

/// The user of this process and the three system owners that are trusted.
fn owners() -> Option<&'static [Sid]> {
    static OWNERS: OnceLock<Option<Vec<Sid>>> = OnceLock::new();
    OWNERS
        .get_or_init(|| {
            Some(vec![
                current_user()?,
                Sid::parse(ADMINISTRATORS)?,
                Sid::parse(SYSTEM)?,
                Sid::parse(TRUSTED_INSTALLER)?,
            ])
        })
        .as_deref()
}

fn current_user() -> Option<Sid> {
    // SAFETY: standard token query; the token handle is closed before returning.
    unsafe {
        let mut token: HANDLE = std::ptr::null_mut();
        if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) == 0 {
            return None;
        }
        let mut length = 0u32;
        GetTokenInformation(token, TokenUser, std::ptr::null_mut(), 0, &mut length);
        // 8-byte aligned storage for TOKEN_USER.
        let mut buffer = vec![0u64; (length as usize).div_ceil(8).max(1)];
        let ok = GetTokenInformation(
            token,
            TokenUser,
            buffer.as_mut_ptr().cast(),
            length,
            &mut length,
        ) != 0;
        CloseHandle(token);
        if !ok {
            return None;
        }
        Sid::from_ptr((*buffer.as_ptr().cast::<TOKEN_USER>()).User.Sid)
    }
}

/// Opens a file or directory without following a reparse point, for reading its attributes
/// and security descriptor only.
fn open_for_inspection(path: &Path) -> Option<File> {
    std::fs::OpenOptions::new()
        .access_mode(READ_CONTROL | FILE_READ_ATTRIBUTES)
        .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE)
        .custom_flags(FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT)
        .open(path)
        .ok()
}

fn file_information(file: &File) -> Option<BY_HANDLE_FILE_INFORMATION> {
    // SAFETY: an all-zero structure is valid; the handle belongs to `file`.
    unsafe {
        let mut info: BY_HANDLE_FILE_INFORMATION = std::mem::zeroed();
        (GetFileInformationByHandle(file.as_raw_handle() as HANDLE, &mut info) != 0).then_some(info)
    }
}

/// Whether the owner is trusted and the DACL gives no one else the rights in `forbidden`.
fn owner_and_acl_ok(file: &File, forbidden: u32) -> bool {
    let Some(owners) = owners() else {
        return false;
    };
    let mut owner: PSID = std::ptr::null_mut();
    let mut dacl: *mut ACL = std::ptr::null_mut();
    let mut descriptor: PSECURITY_DESCRIPTOR = std::ptr::null_mut();
    // SAFETY: the out pointers are valid; `descriptor` owns the memory that `owner` and `dacl`
    // point into and is freed below, after the last use.
    unsafe {
        if GetSecurityInfo(
            file.as_raw_handle() as HANDLE,
            SE_FILE_OBJECT,
            OWNER_SECURITY_INFORMATION | DACL_SECURITY_INFORMATION,
            &mut owner,
            std::ptr::null_mut(),
            &mut dacl,
            std::ptr::null_mut(),
            &mut descriptor,
        ) != 0
        {
            return false;
        }
        let ok = !owner.is_null()
            && owners.iter().any(|sid| sid.is(owner))
            // A missing DACL gives everyone full access.
            && !dacl.is_null()
            && dacl_ok(dacl, owners, forbidden);
        LocalFree(descriptor as _);
        ok
    }
}

/// # Safety
/// `dacl` points to a valid ACL.
unsafe fn dacl_ok(dacl: *const ACL, owners: &[Sid], forbidden: u32) -> bool {
    // SAFETY: the caller guarantees a valid ACL; each ACE pointer comes from `GetAce`.
    unsafe {
        for index in 0..u32::from((*dacl).AceCount) {
            let mut ace: *mut core::ffi::c_void = std::ptr::null_mut();
            if GetAce(dacl, index, &mut ace) == 0 || ace.is_null() {
                return false;
            }
            let header = &*(ace as *const ACE_HEADER);
            match header.AceType {
                // ACCESS_ALLOWED_ACE_TYPE and ACCESS_ALLOWED_CALLBACK_ACE_TYPE: header, mask, SID.
                0 | 9 => {
                    if u32::from(header.AceFlags) & INHERIT_ONLY_ACE != 0 {
                        continue;
                    }
                    let mask = *(ace as *const u8).add(4).cast::<u32>();
                    let sid = (ace as *const u8).add(8) as PSID;
                    if mask & forbidden != 0 && !owners.iter().any(|owner| owner.is(sid)) {
                        return false;
                    }
                }
                // Object-specific allow entries do not occur on files; fail closed.
                5 | 11 => return false,
                // Deny, audit and other entries grant nothing.
                _ => {}
            }
        }
        true
    }
}

/// The path from the root down, one prefix per component, or `None` for a path that is not
/// absolute or contains `.` or `..`.
fn prefixes(path: &Path) -> Option<Vec<PathBuf>> {
    if !path.is_absolute() {
        return None;
    }
    let mut result = Vec::new();
    let mut current = PathBuf::new();
    for component in path.components() {
        match component {
            Component::Prefix(_) => current.push(component),
            Component::RootDir => {
                current.push(component);
                result.push(current.clone());
            }
            Component::Normal(_) => {
                current.push(component);
                result.push(current.clone());
            }
            Component::CurDir | Component::ParentDir => return None,
        }
    }
    (!result.is_empty()).then_some(result)
}

/// The leaf is returned open so that the caller can look at it further.
fn walk(path: &Path, no_additions: bool) -> Option<File> {
    let prefixes = prefixes(path)?;
    let last = prefixes.len() - 1;
    let mut leaf = None;
    for (index, prefix) in prefixes.iter().enumerate() {
        let file = open_for_inspection(prefix)?;
        let attributes = file_information(&file)?.dwFileAttributes;
        if attributes & FILE_ATTRIBUTE_REPARSE_POINT != 0
            || attributes & FILE_ATTRIBUTE_DIRECTORY == 0
        {
            return None;
        }
        let forbidden = if index == last && no_additions {
            CHANGE_RIGHTS | ADD_RIGHTS
        } else {
            CHANGE_RIGHTS
        };
        if !owner_and_acl_ok(&file, forbidden) {
            return None;
        }
        leaf = Some(file);
    }
    leaf
}

pub(crate) fn trusted_directory(path: &Path, private_leaf: bool) -> bool {
    match walk(path, true) {
        Some(leaf) => !private_leaf || private_fs::is_private_dir(&leaf),
        None => false,
    }
}

pub(crate) fn private_directory(path: &Path) -> bool {
    trusted_directory(path, true)
}

pub(crate) fn verified_cli(path: &Path) -> bool {
    super::pins::expected_cli_sha256().is_some_and(|expected| verified_binary(path, expected))
}

pub(crate) fn verified_binary(path: &Path, expected: &str) -> bool {
    use sha2::{Digest, Sha256};
    use std::io::Read;
    let Some(parent) = path.parent() else {
        return false;
    };
    if !trusted_directory(parent, false) {
        return false;
    }
    // No FILE_SHARE_WRITE and no FILE_SHARE_DELETE: nobody can change, replace or remove the
    // file while it is hashed.
    let Ok(mut file) = std::fs::OpenOptions::new()
        .read(true)
        .share_mode(FILE_SHARE_READ)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
        .open(path)
    else {
        return false;
    };
    let Some(info) = file_information(&file) else {
        return false;
    };
    if info.dwFileAttributes & (FILE_ATTRIBUTE_REPARSE_POINT | FILE_ATTRIBUTE_DIRECTORY) != 0
        || info.nNumberOfLinks != 1
    {
        return false;
    }
    let mut hash = Sha256::new();
    let mut buffer = [0; 65536];
    loop {
        let Ok(n) = file.read(&mut buffer) else {
            return false;
        };
        if n == 0 {
            break;
        }
        hash.update(&buffer[..n]);
    }
    hash.finalize()
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect::<String>()
        == expected
}

#[cfg(test)]
#[path = "windows_tests.rs"]
mod tests;
