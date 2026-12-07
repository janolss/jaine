//! Extracts text from a folder of source documents.

use std::{
    fs,
    io::Read,
    path::{Path, PathBuf},
};

/// Text kept per file; longer files are truncated and flagged in the inventory.
pub(crate) const MAX_FILE_CHARS: usize = 60_000;
/// Files larger than this are not opened (listed as skipped).
const MAX_FILE_BYTES: u64 = 64 * 1024 * 1024;
const MAX_FILES: usize = 5_000;
const MAX_XLSX_ROWS: usize = 400;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum FileStatus {
    Extracted,
    Truncated,
    Empty,
    Failed(String),
    Skipped(String),
}

#[derive(Clone, Debug)]
pub(crate) struct FileEntry {
    /// Path relative to the folder root, `/`-separated.
    pub rel: String,
    pub ext: String,
    pub status: FileStatus,
    pub text: String,
    pub original_sha256: Option<String>,
}

fn ignored_name(name: &str) -> bool {
    name.starts_with('.') || name.starts_with("~$") || name == "_2c8-work" || name == "Thumbs.db"
}

#[cfg(unix)]
fn secure_paths(root: &Path, root_handle: &fs::File) -> Result<Vec<PathBuf>, String> {
    use std::{ffi::{CStr, CString, OsStr}, os::{fd::{AsRawFd, FromRawFd}, unix::ffi::OsStrExt}};
    struct Directory(*mut libc::DIR);
    impl Drop for Directory {
        fn drop(&mut self) { unsafe { libc::closedir(self.0); } }
    }
    let mut paths = Vec::new();
    let mut stack = vec![(root_handle.try_clone().map_err(|error| error.to_string())?, PathBuf::new())];
    while let Some((parent, rel)) = stack.pop() {
        let fd = unsafe { libc::dup(parent.as_raw_fd()) };
        if fd < 0 { return Err(std::io::Error::last_os_error().to_string()); }
        let raw_dir = unsafe { libc::fdopendir(fd) };
        if raw_dir.is_null() {
            unsafe { libc::close(fd); }
            return Err(std::io::Error::last_os_error().to_string());
        }
        let dir = Directory(raw_dir);
        loop {
            #[cfg(target_os = "macos")]
            unsafe { *libc::__error() = 0; }
            #[cfg(not(target_os = "macos"))]
            unsafe { *libc::__errno_location() = 0; }
            let entry = unsafe { libc::readdir(dir.0) };
            if entry.is_null() {
                let error = std::io::Error::last_os_error();
                if error.raw_os_error() != Some(0) { return Err(error.to_string()); }
                break;
            }
            let name = unsafe { CStr::from_ptr((*entry).d_name.as_ptr()) };
            let name = OsStr::from_bytes(name.to_bytes());
            if name == "." || name == ".." || ignored_name(&name.to_string_lossy()) { continue; }
            let c_name = CString::new(name.as_bytes()).map_err(|error| error.to_string())?;
            let child_fd = unsafe { libc::openat(parent.as_raw_fd(), c_name.as_ptr(),
                libc::O_RDONLY | libc::O_CLOEXEC | libc::O_NOFOLLOW | libc::O_NONBLOCK) };
            if child_fd < 0 {
                let error = std::io::Error::last_os_error();
                if matches!(error.raw_os_error(), Some(libc::ELOOP | libc::ENOENT)) { continue; }
                return Err(error.to_string());
            }
            let child = unsafe { fs::File::from_raw_fd(child_fd) };
            let metadata = child.metadata().map_err(|error| error.to_string())?;
            let child_rel = rel.join(name);
            if metadata.is_dir() {
                stack.push((child, child_rel));
            } else if metadata.is_file() {
                paths.push(root.join(child_rel));
                if paths.len() > MAX_FILES {
                    return Err(format!("Mappen innehåller fler än {MAX_FILES} filer"));
                }
            }
        }
    }
    Ok(paths)
}

pub(crate) fn scan_for_ims(root: &Path, snapshot_dir: &Path) -> Result<Vec<FileEntry>, String> {
    scan_with_limit(root, 4_000_000, Some(snapshot_dir), Some(128 * 1024 * 1024))
}

fn scan_with_limit(root: &Path, max_chars: usize, snapshot_dir: Option<&Path>, max_total: Option<usize>) -> Result<Vec<FileEntry>, String> {
    if !root.is_dir() {
        return Err("Sökvägen är inte en mapp".into());
    }
    #[cfg(unix)]
    let root_handle = if snapshot_dir.is_some() {
        use std::os::unix::fs::OpenOptionsExt;
        Some(fs::OpenOptions::new().read(true)
            .custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW).open(root)
            .map_err(|error| error.to_string())?)
    } else { None };
    #[cfg(not(unix))]
    let root_handle: Option<fs::File> = if snapshot_dir.is_some() {
        return Err("Säker IMS-import av lokala filer stöds ännu inte på denna plattform".into());
    } else { None };
    let mut paths = Vec::new();
    #[cfg(unix)]
    if let Some(handle) = root_handle.as_ref() {
        paths = secure_paths(root, handle)?;
    }
    if root_handle.is_none() {
        let mut stack = vec![root.to_path_buf()];
        while let Some(dir) = stack.pop() {
            let read = fs::read_dir(&dir).map_err(|error| format!("Kan inte läsa källmappen: {error}"))?;
            for item in read {
                let entry = item.map_err(|error| format!("Kan inte läsa källmappen: {error}"))?;
                let name = entry.file_name().to_string_lossy().into_owned();
                if ignored_name(&name) {
                    continue;
                }
                let kind = entry.file_type().map_err(|error| format!("Kan inte läsa källfil: {error}"))?;
                if kind.is_symlink() {
                    continue;
                }
                if kind.is_dir() {
                    stack.push(entry.path());
                } else if kind.is_file() {
                    paths.push(entry.path());
                }
            }
            if paths.len() > MAX_FILES {
                return Err(format!("Mappen innehåller fler än {MAX_FILES} filer"));
            }
        }
    }
    paths.sort();
    let mut files = Vec::new();
    let mut total = 0usize;
    for path in paths {
        let file = read_entry(root, &path, max_chars, snapshot_dir, root_handle.as_ref());
        total = total.checked_add(file.text.len()).ok_or("Källmaterialet är för stort")?;
        if max_total.is_some_and(|max| total > max) {
            return Err("Källmaterialet överskrider tillåten totalstorlek".into());
        }
        files.push(file);
    }
    Ok(files)
}

fn read_entry(root: &Path, path: &Path, max_chars: usize, snapshot_dir: Option<&Path>, root_handle: Option<&fs::File>) -> FileEntry {
    let rel = path
        .strip_prefix(root)
        .unwrap_or(path)
        .components()
        .map(|part| part.as_os_str().to_string_lossy().into_owned())
        .collect::<Vec<_>>()
        .join("/");
    let ext = path
        .extension()
        .map(|ext| ext.to_string_lossy().to_lowercase())
        .unwrap_or_default();
    let bytes = if snapshot_dir.is_some() { 0 } else { fs::metadata(path).map(|meta| meta.len()).unwrap_or(0) };
    let mut entry = FileEntry { rel, ext, status: FileStatus::Empty, text: String::new(), original_sha256: None };
    if bytes > MAX_FILE_BYTES {
        entry.status = FileStatus::Skipped("filen är för stor".into());
        return entry;
    }
    let snapshot = match snapshot_dir {
        Some(dir) => match snapshot_original(root, path, dir, &entry.ext, root_handle) {
            Ok(snapshot) => Some(snapshot),
            Err(error) => {
                entry.status = FileStatus::Failed(error);
                return entry;
            }
        },
        None => None,
    };
    let path = snapshot.as_ref()
        .and_then(|copy| copy.path.as_ref()).cloned().unwrap_or_else(|| path.to_path_buf());
    if snapshot.is_some() {
        match file_sha256(&path) {
            Ok(hash) => entry.original_sha256 = Some(hash),
            Err(error) => { entry.status = FileStatus::Failed(error); return entry; }
        }
    }
    let ext = entry.ext.clone();
    // Parsers of untrusted documents must never take the agent down.
    let result = std::panic::catch_unwind(move || extract(&path, &ext, max_chars));
    match result {
        Ok(Ok(Some(text))) => {
            let (text, truncated) = truncate(normalize(&text), max_chars);
            entry.status = if text.trim().is_empty() {
                FileStatus::Empty
            } else if truncated || (max_chars != MAX_FILE_CHARS
                && matches!(entry.ext.as_str(), "xlsx" | "xltx" | "xlsm")
                && text.contains(" rader till]")) {
                FileStatus::Truncated
            } else {
                FileStatus::Extracted
            };
            entry.text = text;
        }
        Ok(Ok(None)) => entry.status = FileStatus::Skipped("filtypen stöds inte".into()),
        Ok(Err(error)) => entry.status = FileStatus::Failed(error),
        Err(_) => entry.status = FileStatus::Failed("tolkaren avbröts".into()),
    }
    drop(snapshot);
    entry
}

pub(crate) fn file_sha256(path: &Path) -> Result<String, String> {
    use sha2::{Digest, Sha256};
    #[cfg(unix)]
    let mut file = {
        use std::os::unix::fs::OpenOptionsExt;
        fs::OpenOptions::new().read(true).custom_flags(libc::O_NOFOLLOW).open(path)
            .map_err(|error| error.to_string())?
    };
    #[cfg(not(unix))]
    let mut file = fs::File::open(path).map_err(|error| error.to_string())?;
    let metadata = file.metadata().map_err(|error| error.to_string())?;
    if !metadata.is_file() || metadata.len() > MAX_FILE_BYTES { return Err("Källan är inte en vanlig fil under 64 MB".into()); }
    let mut hash = Sha256::new();
    let mut total = 0u64;
    let mut buffer = [0u8; 64 * 1024];
    loop {
        let count = file.read(&mut buffer).map_err(|error| error.to_string())?;
        if count == 0 { break; }
        total += count as u64;
        if total > MAX_FILE_BYTES { return Err("Källan växte över 64 MB".into()); }
        hash.update(&buffer[..count]);
    }
    Ok(hash.finalize().iter().map(|byte| format!("{byte:02x}")).collect())
}

struct OriginalSnapshot { path: Option<PathBuf> }

impl Drop for OriginalSnapshot {
    fn drop(&mut self) {
        if let Some(path) = self.path.as_ref() {
            let _ = fs::remove_file(path);
        }
    }
}

#[cfg(unix)]
fn snapshot_original(root: &Path, path: &Path, dir: &Path, ext: &str, root_handle: Option<&fs::File>) -> Result<OriginalSnapshot, String> {
    use std::{ffi::CString, os::{fd::{AsRawFd, FromRawFd}, unix::{ffi::OsStrExt, fs::OpenOptionsExt}}};
    let relative = path.strip_prefix(root).map_err(|_| "Källan ligger utanför vald mapp")?;
    let components: Vec<_> = relative.components().collect();
    if components.is_empty() || components.iter().any(|c| !matches!(c, std::path::Component::Normal(_))) {
        return Err("Ogiltig källsökväg".into());
    }
    let mut parent = match root_handle {
        Some(handle) => handle.try_clone().map_err(|error| error.to_string())?,
        None => fs::OpenOptions::new().read(true)
            .custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW)
            .open(root).map_err(|error| error.to_string())?,
    };
    for (index, component) in components.iter().enumerate() {
        let name = match component {
            std::path::Component::Normal(name) => CString::new(name.as_bytes())
                .map_err(|_| "Ogiltigt filnamn".to_owned())?,
            _ => return Err("Ogiltig källsökväg".into()),
        };
        let last = index + 1 == components.len();
        let flags = libc::O_RDONLY | libc::O_CLOEXEC | libc::O_NOFOLLOW
            | if last { 0 } else { libc::O_DIRECTORY };
        let fd = unsafe { libc::openat(parent.as_raw_fd(), name.as_ptr(), flags) };
        if fd < 0 {
            return Err(format!("Källan kunde inte öppnas utan symlänkar: {}", std::io::Error::last_os_error()));
        }
        // SAFETY: openat returned a new owned descriptor.
        parent = unsafe { fs::File::from_raw_fd(fd) };
    }
    let metadata = parent.metadata().map_err(|error| error.to_string())?;
    if !metadata.is_file() || metadata.len() > MAX_FILE_BYTES {
        return Err("Källan är inte en vanlig fil under 64 MB".into());
    }
    let copy_path = dir.join(format!("snapshot-{}.{}", uuid::Uuid::new_v4(), ext));
    let mut snapshot = OriginalSnapshot { path: Some(copy_path) };
    let mut output = crate::platform::private_fs::create_new_private(snapshot.path.as_ref().unwrap())?;
    let copied = std::io::copy(&mut parent.take(MAX_FILE_BYTES + 1), &mut output)
        .map_err(|error| error.to_string())?;
    if copied > MAX_FILE_BYTES {
        return Err("Källan växte över 64 MB under kopiering".into());
    }
    output.sync_all().map_err(|error| error.to_string())?;
    Ok(OriginalSnapshot { path: snapshot.path.take() })
}

#[cfg(not(unix))]
fn snapshot_original(_: &Path, _: &Path, _: &Path, _: &str, _: Option<&fs::File>) -> Result<OriginalSnapshot, String> {
    Err("Säker IMS-import av lokala filer stöds ännu inte på denna plattform".into())
}

fn truncate(text: String, max_chars: usize) -> (String, bool) {
    if text.chars().count() <= max_chars {
        return (text, false);
    }
    (text.chars().take(max_chars).collect(), true)
}

fn normalize(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut blank = 0;
    for line in text.lines() {
        let line = line.trim_end();
        if line.trim().is_empty() {
            blank += 1;
            if blank > 1 {
                continue;
            }
        } else {
            blank = 0;
        }
        out.push_str(line);
        out.push('\n');
    }
    out
}

/// `Ok(None)` means the file type is not supported.
fn extract(path: &Path, ext: &str, max_chars: usize) -> Result<Option<String>, String> {
    let text = match ext {
        "md" | "txt" | "csv" | "tsv" | "json" | "yaml" | "yml" | "xml" | "html" | "htm" | "log" => {
            let bytes = fs::read(path).map_err(|error| error.to_string())?;
            String::from_utf8_lossy(&bytes).into_owned()
        }
        "docx" | "dotx" | "docm" => ooxml_text(path, |name| name == "word/document.xml", "w:p", "w:t")?,
        "pptx" | "potx" | "pptm" => ooxml_text(
            path,
            |name| name.starts_with("ppt/slides/slide") && name.ends_with(".xml"),
            "a:p",
            "a:t",
        )?,
        "xlsx" | "xltx" | "xlsm" => xlsx_text(path)?,
        "pdf" => pdf_text(path, max_chars)?,
        "zip" => zip_listing(path)?,
        _ => return Ok(None),
    };
    Ok(Some(text))
}

fn ooxml_text(
    path: &Path,
    wanted: impl Fn(&str) -> bool,
    paragraph: &str,
    run: &str,
) -> Result<String, String> {
    let file = fs::File::open(path).map_err(|error| error.to_string())?;
    let mut archive = zip::ZipArchive::new(file).map_err(|error| error.to_string())?;
    let mut names: Vec<String> = (0..archive.len())
        .filter_map(|index| archive.name_for_index(index).and_then(|name| name.ok()).map(|name| name.into_owned()))
        .filter(|name| wanted(name))
        .collect();
    // slide2 before slide10
    names.sort_by_key(|name| {
        let digits: String = name.chars().filter(char::is_ascii_digit).collect();
        (digits.parse::<u32>().unwrap_or(0), name.clone())
    });
    let mut out = String::new();
    for (index, name) in names.iter().enumerate() {
        let mut xml = String::new();
        archive.by_name(name).map_err(|error| error.to_string())?
            .take(32 * 1024 * 1024 + 1).read_to_string(&mut xml)
            .map_err(|error| error.to_string())?;
        if xml.len() > 32 * 1024 * 1024 {
            return Err("Dokumentdelen överskrider extraktionsgränsen".into());
        }
        if names.len() > 1 {
            out.push_str(&format!("\n[Bild {}]\n", index + 1));
        }
        xml_paragraphs(&xml, paragraph, run, &mut out);
    }
    Ok(out)
}

fn xml_paragraphs(xml: &str, paragraph: &str, run: &str, out: &mut String) {
    use quick_xml::{Reader, events::Event};
    let mut reader = Reader::from_str(xml);
    let mut in_text = false;
    loop {
        match reader.read_event() {
            Ok(Event::Start(tag)) => {
                if tag.name().as_ref() == run {
                    in_text = true;
                }
            }
            Ok(Event::End(tag)) => {
                let name = tag.name();
                if name.as_ref() == run {
                    in_text = false;
                } else if name.as_ref() == paragraph {
                    out.push('\n');
                }
            }
            Ok(Event::Empty(tag)) => {
                if tag.name().as_ref() == "w:tab" {
                    out.push(' ');
                }
            }
            Ok(Event::Text(text)) if in_text => {
                out.push_str(&text);
            }
            Ok(Event::GeneralRef(reference)) if in_text => {
                let name = reference.xml10_content();
                out.push_str(match name.as_ref() {
                    "amp" => "&",
                    "lt" => "<",
                    "gt" => ">",
                    "quot" => "\"",
                    "apos" => "'",
                    _ => "",
                });
            }
            Ok(Event::Eof) | Err(_) => break,
            _ => {}
        }
    }
}

fn xlsx_text(path: &Path) -> Result<String, String> {
    use calamine::{Data, Reader, open_workbook_auto};
    let mut workbook = open_workbook_auto(path).map_err(|error| error.to_string())?;
    let mut out = String::new();
    for name in workbook.sheet_names() {
        let Ok(range) = workbook.worksheet_range(&name) else { continue };
        out.push_str(&format!("\n## Blad: {name}\n"));
        for row in range.rows().take(MAX_XLSX_ROWS) {
            let cells: Vec<String> = row
                .iter()
                .map(|cell| match cell {
                    Data::Empty => String::new(),
                    other => other.to_string().replace('\n', " "),
                })
                .collect();
            if cells.iter().any(|cell| !cell.trim().is_empty()) {
                out.push_str(&cells.join(" | "));
                out.push('\n');
            }
        }
        if range.height() > MAX_XLSX_ROWS {
            out.push_str(&format!("[… {} rader till]\n", range.height() - MAX_XLSX_ROWS));
        }
    }
    Ok(out)
}

fn pdf_text(path: &Path, max_chars: usize) -> Result<String, String> {
    let document = lopdf::Document::load(path).map_err(|error| error.to_string())?;
    let pages: Vec<u32> = document.get_pages().keys().copied().collect();
    let mut out = String::new();
    for page in pages {
        let text = document.extract_text(&[page]).map_err(|error| error.to_string())?;
        out.push_str(&text);
        out.push('\n');
        if out.chars().count() > max_chars * 2 {
            break;
        }
    }
    Ok(out)
}

fn zip_listing(path: &Path) -> Result<String, String> {
    let file = fs::File::open(path).map_err(|error| error.to_string())?;
    let archive = zip::ZipArchive::new(file).map_err(|error| error.to_string())?;
    let names: Vec<String> = (0..archive.len().min(200))
        .filter_map(|index| archive.name_for_index(index).and_then(|name| name.ok()).map(|name| name.into_owned()))
        .collect();
    Ok(format!("Zip-arkiv, innehåll:\n{}", names.join("\n")))
}

pub(crate) fn resolve_folder(path: &str) -> Result<PathBuf, String> {
    let trimmed = path.trim().trim_matches('"').trim_matches('\'');
    let expanded = match trimmed.strip_prefix("~/") {
        Some(rest) => std::env::var_os("HOME")
            .map(|home| PathBuf::from(home).join(rest))
            .ok_or("HOME saknas")?,
        None => PathBuf::from(trimmed),
    };
    if !expanded.is_absolute() {
        return Err("Ange en absolut sökväg till mappen".into());
    }
    expanded.canonicalize().map_err(|_| "Mappen finns inte".to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(unix)]
    #[test]
    fn ims_snapshot_refuses_replaced_file_and_parent_symlinks() {
        use std::os::unix::fs::symlink;
        let base = std::fs::canonicalize(std::env::temp_dir()).unwrap()
            .join(format!("ims-symlink-test-{}", uuid::Uuid::new_v4()));
        let root = base.join("approved");
        let copies = base.join("copies");
        fs::create_dir_all(root.join("folder")).unwrap();
        fs::create_dir(&copies).unwrap();
        fs::write(base.join("outside.txt"), "outside").unwrap();
        symlink(base.join("outside.txt"), root.join("folder/source.txt")).unwrap();
        assert!(snapshot_original(&root, &root.join("folder/source.txt"), &copies, "txt", None).is_err());
        fs::remove_file(root.join("folder/source.txt")).unwrap();
        fs::remove_dir(root.join("folder")).unwrap();
        symlink(&base, root.join("folder")).unwrap();
        assert!(snapshot_original(&root, &root.join("folder/outside.txt"), &copies, "txt", None).is_err());
        fs::remove_file(root.join("folder")).unwrap();
        fs::remove_file(base.join("outside.txt")).unwrap();
        fs::remove_dir(root).unwrap();
        fs::remove_dir(copies).unwrap();
        fs::remove_dir(base).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn ims_scan_stops_at_total_text_limit() {
        let base = std::fs::canonicalize(std::env::temp_dir()).unwrap()
            .join(format!("ims-size-test-{}", uuid::Uuid::new_v4()));
        let root = base.join("approved");
        let copies = base.join("copies");
        fs::create_dir_all(&root).unwrap();
        fs::create_dir(&copies).unwrap();
        fs::write(root.join("a.txt"), "tio tecken").unwrap();
        fs::write(root.join("b.txt"), "ytterligare text").unwrap();
        let result = scan_with_limit(&root, 4_000_000, Some(&copies), Some(15));
        assert!(result.unwrap_err().contains("totalstorlek"));
        assert_eq!(fs::read_dir(&copies).unwrap().count(), 0, "temporary originals are removed");
        fs::remove_file(root.join("a.txt")).unwrap();
        fs::remove_file(root.join("b.txt")).unwrap();
        fs::remove_dir(root).unwrap();
        fs::remove_dir(copies).unwrap();
        fs::remove_dir(base).unwrap();
    }

}
