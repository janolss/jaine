//! Turns a folder of mixed documents (pdf, docx, xlsx, pptx, md, txt, csv, ...) into
//! plain text, an inventory and a draft IMS plan. Pure functions, no HTTP.
//!
//! The draft plan follows modelM8's `Create-2c8-IMS-Plan-Template.md`: the user supplies
//! only the folder, and the agent derives the placeholders from what it finds.

use std::{
    collections::BTreeMap,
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
    pub bytes: u64,
    pub status: FileStatus,
    pub text: String,
    /// Area = first folder level, skipping a lone wrapper folder such as `Dokumentbibliotek/`.
    pub area: String,
}

impl FileEntry {
    pub(crate) fn top_folder(&self) -> &str {
        &self.area
    }
}

fn assign_areas(files: &mut [FileEntry]) {
    let tops: std::collections::BTreeSet<&str> =
        files.iter().filter_map(|f| f.rel.split_once('/').map(|(top, _)| top)).collect();
    let in_folders = files.iter().filter(|f| f.rel.contains('/')).count();
    // One folder holding nearly everything is a wrapper: group by the level below it.
    let wrapper = (tops.len() == 1 && in_folders * 10 >= files.len() * 8)
        .then(|| tops.iter().next().map(|top| (*top).to_owned()))
        .flatten();
    for file in files.iter_mut() {
        let parts: Vec<&str> = file.rel.split('/').collect();
        let skip = usize::from(wrapper.as_deref() == parts.first().copied() && wrapper.is_some());
        file.area = if parts.len() > skip + 1 { parts[skip].to_owned() } else { "(rot)".to_owned() };
    }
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

pub(crate) fn scan(root: &Path) -> Result<Vec<FileEntry>, String> {
    scan_with_limit(root, MAX_FILE_CHARS, None, None)
}

/// IMS sources are read by source ID and offset, not by the legacy extract bundle.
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
        // Run scaffolding that sits next to the sources is not source material.
        let rel = path.strip_prefix(root).unwrap_or(path.as_path());
        let first = rel.components().next().map(|c| c.as_os_str().to_string_lossy().into_owned());
        let top_level_file = rel.components().count() == 1;
        if first.as_deref() == Some("templates")
            || (top_level_file && matches!(first.as_deref(), Some("Create-2c8-IMS.md" | "README.md"))) {
            continue;
        }
        let file = read_entry(root, &path, max_chars, snapshot_dir, root_handle.as_ref());
        total = total.checked_add(file.text.len()).ok_or("Källmaterialet är för stort")?;
        if max_total.is_some_and(|max| total > max) {
            return Err("Källmaterialet överskrider tillåten totalstorlek".into());
        }
        files.push(file);
    }
    assign_areas(&mut files);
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
    let mut entry = FileEntry { rel, ext, bytes, status: FileStatus::Empty, text: String::new(), area: String::new() };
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

// ---------------------------------------------------------------------------
// Corpus bundling
// ---------------------------------------------------------------------------

pub(crate) struct Bundle {
    pub name: String,
    pub text: String,
    /// Relative paths of the files whose text is in this bundle.
    pub files: Vec<String>,
}

/// Groups extracted files into at most `max_bundles` text sources of at most `max_bytes`
/// each. Files from different top-level folders are kept in separate bundles.
pub(crate) fn bundle(files: &[FileEntry], max_bundles: usize, max_bytes: usize) -> Vec<Bundle> {
    let mut limit = (max_bytes / 4).max(64 * 1024);
    loop {
        let bundles = bundle_with_limit(files, limit);
        if bundles.len() <= max_bundles || limit >= max_bytes {
            return bundles;
        }
        limit = (limit * 2).min(max_bytes);
    }
}

fn bundle_with_limit(files: &[FileEntry], limit: usize) -> Vec<Bundle> {
    let mut bundles: Vec<Bundle> = Vec::new();
    let mut counters: BTreeMap<String, usize> = BTreeMap::new();
    let mut current: Option<(String, String, Vec<String>)> = None;
    let flush = |current: &mut Option<(String, String, Vec<String>)>,
                 bundles: &mut Vec<Bundle>,
                 counters: &mut BTreeMap<String, usize>| {
        if let Some((top, text, files)) = current.take() {
            let n = counters.entry(top.clone()).or_insert(0);
            *n += 1;
            bundles.push(Bundle { name: format!("Underlag {top} ({n})"), text, files });
        }
    };
    for file in files.iter().filter(|file| !file.text.trim().is_empty()) {
        let section = format!("\n\n===== FIL: {} =====\n{}", file.rel, file.text);
        let top = file.top_folder().to_owned();
        let switch = current
            .as_ref()
            .is_some_and(|(cur, text, _)| *cur != top || text.len() + section.len() > limit);
        if switch {
            flush(&mut current, &mut bundles, &mut counters);
        }
        let entry = current.get_or_insert_with(|| (top.clone(), String::new(), Vec::new()));
        // A single file larger than the limit gets a bundle of its own.
        entry.1.push_str(&section);
        entry.2.push(file.rel.clone());
    }
    flush(&mut current, &mut bundles, &mut counters);
    bundles
}

// ---------------------------------------------------------------------------
// Inventory and plan draft
// ---------------------------------------------------------------------------

#[derive(Clone, Debug, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct PlanParameters {
    pub org_name: String,
    pub repo_name: String,
    pub source_dir: String,
    pub process_register: String,
    pub governance_doc: String,
    pub primary_locale: String,
    pub secondary_locale: String,
    pub pilot_area: String,
    pub standards: String,
    pub file_count: usize,
    pub extracted: usize,
    pub notes: Vec<String>,
}

fn org_from_folder(root: &Path) -> String {
    let raw = root.file_name().map(|name| name.to_string_lossy().into_owned()).unwrap_or_default();
    let mut name = raw.replace('_', " ");
    for _ in 0..3 {
        let lower = name.to_lowercase();
        let cut = ["-loop", " loop"]
            .iter()
            .find_map(|marker| lower.rfind(marker))
            .filter(|at| lower[*at + 5..].chars().all(|c| c.is_ascii_digit() || c == '-'));
        if let Some(at) = cut {
            name.truncate(at);
        }
        for suffix in ["-IMS", " IMS", "-ims", " ims", " Dokumentbibliotek", " dokument"] {
            if let Some(stripped) = name.strip_suffix(suffix) {
                name = stripped.to_owned();
            }
        }
    }
    let name = name.trim().to_owned();
    if name.is_empty() { raw } else { name }
}

fn locale_scores(text: &str) -> (usize, usize) {
    const SV: [&str; 14] = [
        "och", "att", "det", "som", "är", "för", "med", "av", "på", "inte", "ska", "den", "till", "ett",
    ];
    const EN: [&str; 14] = [
        "the", "and", "of", "to", "is", "for", "with", "that", "shall", "this", "are", "be", "in", "by",
    ];
    let (mut sv, mut en) = (0, 0);
    for word in text.split(|c: char| !c.is_alphabetic()).filter(|w| w.len() <= 5) {
        let lower = word.to_lowercase();
        if SV.contains(&lower.as_str()) {
            sv += 1;
        }
        if EN.contains(&lower.as_str()) {
            en += 1;
        }
    }
    (sv, en)
}

fn find_by_name<'a>(files: &'a [FileEntry], patterns: &[&str], exts: &[&str]) -> Option<&'a FileEntry> {
    files.iter().find(|file| {
        let name = file.rel.rsplit('/').next().unwrap_or(&file.rel).to_lowercase().replace(['_', '-'], " ");
        exts.contains(&file.ext.as_str()) && patterns.iter().any(|pattern| name.contains(pattern))
    })
}

fn detect_standards(files: &[FileEntry]) -> String {
    const KNOWN: [(&str, &str); 9] = [
        ("9001", "ISO 9001"),
        ("14001", "ISO 14001"),
        ("27001", "ISO 27001"),
        ("45001", "ISO 45001"),
        ("20000", "ISO 20000"),
        ("22301", "ISO 22301"),
        ("13485", "ISO 13485"),
        ("50001", "ISO 50001"),
        ("37001", "ISO 37001"),
    ];
    let mut found = Vec::new();
    for (digits, label) in KNOWN {
        let hits: usize = files
            .iter()
            .map(|file| {
                file.text.matches(digits).count().min(5) + file.rel.matches(digits).count() * 3
            })
            .sum();
        if hits >= 3 {
            found.push((hits, label));
        }
    }
    found.sort_by(|a, b| b.cmp(a));
    found.into_iter().map(|(_, label)| label).collect::<Vec<_>>().join(", ")
}

fn pick_pilot_area(files: &[FileEntry]) -> (String, String) {
    for file in files {
        let name = file.rel.rsplit('/').next().unwrap_or("").to_lowercase();
        if file.rel.to_lowercase().contains("practice")
            && ["sales", "sälj", "försälj"].iter().any(|key| name.contains(key))
        {
            let title = name.split(" practice").next().unwrap_or(&name);
            let title = title.trim_end_matches(".docx").to_owned();
            let capital = title.chars().next().map(|c| c.to_uppercase().collect::<String>()).unwrap_or_default()
                + title.chars().skip(1).collect::<String>().as_str();
            return (capital, "namnet på en practice för sälj; kärnflöde med tydlig överlämning".into());
        }
    }
    let mut sizes: BTreeMap<&str, usize> = BTreeMap::new();
    for file in files {
        *sizes.entry(file.top_folder()).or_default() += file.text.len();
    }
    let core = sizes.keys().find(|top| {
        let lower = top.to_lowercase();
        ["leverera", "deliver", "kärn", "core", "sälj", "sales"].iter().any(|key| lower.contains(key))
    });
    let chosen = core.copied().or_else(|| sizes.iter().max_by_key(|(_, size)| **size).map(|(top, _)| *top));
    (
        chosen.unwrap_or("(avgör vid G0)").to_owned(),
        "mapp som verkar höra till kärnverksamheten, annars den mest omfattande".into(),
    )
}

pub(crate) fn derive_parameters(root: &Path, files: &[FileEntry]) -> PlanParameters {
    let mut notes = Vec::new();
    let org_name = org_from_folder(root);
    let usable: Vec<&FileEntry> = files.iter().filter(|file| !file.text.is_empty()).collect();

    let register = find_by_name(files, &["process register", "processregister", "processregister"], &["xlsx", "csv", "docx"]);
    let process_register = match register {
        Some(file) => format!("`{}`", file.rel),
        None => {
            notes.push("Inget processregister hittades; processlistan härleds ur mappstruktur och dokumenttitlar.".into());
            "Mappstruktur + dokumenttitlar (inget processregister funnet)".into()
        }
    };
    let governance = find_by_name(files, &["governance", "oversight", "dokumenthantering", "styrning av", "management system manual"], &["pdf", "docx"]);
    let governance_doc = match governance {
        Some(file) => format!("`{}`", file.rel),
        None => {
            notes.push("Inget uppenbart styrdokument funnet; bekräfta vilket dokument som styr ledningssystemet.".into());
            "(ej funnet — bekräfta vid G0)".into()
        }
    };

    let (mut sv, mut en) = (0, 0);
    for file in usable.iter().take(400) {
        let sample: String = file.text.chars().take(6_000).collect();
        let (s, e) = locale_scores(&sample);
        sv += s;
        en += e;
    }
    let (primary, secondary) = if sv > en {
        ("sv_SE / Svenska", "en_GB / English")
    } else {
        ("en_GB / English", "sv_SE / Svenska")
    };
    if sv > 0 && en > 0 && sv.min(en) * 3 > sv.max(en) {
        notes.push(format!("Blandat språk i källorna (sv {sv}, en {en} ordträffar); primärspråk satt till det vanligaste."));
    }

    let standards = detect_standards(files);
    let standards = if standards.is_empty() {
        notes.push("Ingen standard kunde utläsas ur underlaget.".into());
        "(ingen identifierad — bekräfta vid G0)".into()
    } else {
        standards
    };
    let (pilot, why) = pick_pilot_area(files);
    notes.push(format!("Pilotområde föreslaget: {pilot} ({why})."));

    let abs = root.canonicalize().unwrap_or_else(|_| root.to_path_buf());
    let failed = files.iter().filter(|f| matches!(f.status, FileStatus::Failed(_))).count();
    if failed > 0 {
        notes.push(format!("{failed} filer kunde inte läsas (se inventeringen)."));
    }
    PlanParameters {
        repo_name: format!("{org_name} IMS"),
        org_name,
        source_dir: format!("{}/", abs.display()),
        process_register,
        governance_doc,
        primary_locale: primary.into(),
        secondary_locale: secondary.into(),
        pilot_area: pilot,
        standards,
        file_count: files.len(),
        extracted: usable.len(),
        notes,
    }
}

pub(crate) fn status_text(status: &FileStatus) -> String {
    status_label(status)
}

fn status_label(status: &FileStatus) -> String {
    match status {
        FileStatus::Extracted => "läst".into(),
        FileStatus::Truncated => "läst (förkortad)".into(),
        FileStatus::Empty => "ingen text".into(),
        FileStatus::Failed(reason) => format!("misslyckades: {reason}"),
        FileStatus::Skipped(reason) => format!("hoppad: {reason}"),
    }
}

pub(crate) fn inventory_markdown(root_name: &str, files: &[FileEntry]) -> String {
    let mut out = format!("# Inventering — {root_name}\n\n| Fil | Typ | Storlek | Status |\n|---|---|---|---|\n");
    for file in files {
        out.push_str(&format!(
            "| {} | {} | {} KB | {} |\n",
            file.rel.replace('|', "\\|"),
            file.ext,
            file.bytes.div_ceil(1024),
            status_label(&file.status)
        ));
    }
    out
}

/// A complete, placeholder-free plan in the shape of modelM8's plan template.
pub(crate) fn plan_markdown(p: &PlanParameters, files: &[FileEntry]) -> String {
    let mut folders: BTreeMap<&str, (usize, usize)> = BTreeMap::new();
    for file in files {
        let entry = folders.entry(file.top_folder()).or_default();
        entry.0 += 1;
        if !file.text.is_empty() {
            entry.1 += 1;
        }
    }
    let areas: String = folders
        .iter()
        .map(|(name, (all, read))| format!("| {name} | {all} | {read} |\n"))
        .collect();
    let notes: String = p.notes.iter().map(|note| format!("- {note}\n")).collect();
    let work_dir = format!("{}_2c8-work/", p.source_dir);
    format!(
        "# Create-2c8-IMS — {org}s visuella ledningssystem i 2c8\n\n\
> **Genererad av JAIne** ur den uppladdade mappen. Parametrarna nedan är agentens förslag och ska bekräftas vid G0.\n\
> **Läsare:** AI-agent med modelM8 MCP, filsystem och shell. modelM8 är verktyget; modeller och repon finns i 2c8.\n\
> **Arbetsflöde:** modelM8:s IMS-from-plan (G0–G3, pilot, expansion, L0, konsolidering, Q4/Q5).\n\n\
## 0. Parametrar\n\n\
| Nyckel | Värde |\n|---|---|\n\
| ORG_NAME | {org} |\n\
| REPO_NAME | {repo} |\n\
| SOURCE_DIR | {src} |\n\
| WORK_DIR | {work} |\n\
| PROCESS_REGISTER | {reg} |\n\
| GOVERNANCE_DOC | {gov} |\n\
| PRIMARY_LOCALE | {pl} |\n\
| SECONDARY_LOCALE | {sl} |\n\
| PILOT_AREA | {pilot} |\n\
| DOC_BASE_URL | (tom) — dokumentrot = `file://` till SOURCE_DIR |\n\
| STANDARDS | {std} |\n\
| STOP_AFTER_PILOT | Ja |\n\
| MCP_DEBUG | Nej |\n\n\
## 1. Uppdrag\n\n\
Omvandla {org}s dokumentbaserade ledningssystem ({std}) till ett visuellt ledningssystem i 2c8 Modeling Tool: L0 huvudprocesskarta, L1 översikt per område, L2 detaljprocesser (aktiviteter, RACI, affärsobjekt in/ut, IT, stegspecifika dokument), L3 vid behov.\n\n\
**Klart när:** målrepot `{repo}` har en modell per process, alla nås från L0 via nedbrytningar, `review_process_model`, `verify_handoffs`, `verify_process_coverage` och `verify_document_links` är godkända, sekundärspråket är översatt och källa ↔ modell är spårbar. Inget påhittat utan `ANTAGANDE` i GAPS.\n\n\
## 2. Regler för det här projektet\n\n\
- Skriv endast till målrepot `{repo}` (write scope låst). Anropa 2c8 endast via modelM8.\n\
- Översätt sekundärspråket i samma batch som primärspråket.\n\
- Practices utan rad i processregistret modelleras och loggas i GAPS.\n\n\
{method}\n\
## 3. Underlag ({count} filer, {read} lästa)\n\n\
| Mapp | Filer | Lästa |\n|---|---|---|\n{areas}\n\
Full filförteckning: källan *Inventering*. Texten finns som källor *Underlag …* i baslinjen.\n\n\
## 4. Agentens antaganden och öppna frågor\n\n{notes}",
        org = p.org_name,
        repo = p.repo_name,
        src = p.source_dir,
        work = work_dir,
        reg = p.process_register,
        gov = p.governance_doc,
        pl = p.primary_locale,
        sl = p.secondary_locale,
        pilot = p.pilot_area,
        std = p.standards,
        count = p.file_count,
        read = p.extracted,
        areas = areas,
        notes = notes,
        method = crate::method::METHOD,
    )
}

// ---------------------------------------------------------------------------
// G1 draft: process register, planned areas and design text, all marked as proposals
// ---------------------------------------------------------------------------

#[derive(Debug, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct G1Draft {
    /// Facts the handoff and G2 steps need, derived from the folder so nobody retypes them.
    pub setup: DraftSetup,
    pub design: String,
    pub pilot_area: String,
    pub pilot_process: String,
    pub planned_areas: Vec<String>,
    pub process_register: Vec<RegisterEntry>,
    /// Documents that are not descriptions of how the business works (requirements such as
    /// standards, support material), with the reason. The analysis can add to the list when a
    /// reading shows that a document was sorted wrongly.
    pub other_sources: Vec<OtherSource>,
}

#[derive(Debug, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct DraftSetup {
    pub repository_name: String,
    /// Language codes such as `sv_SE`, primary first.
    pub primary_locale: String,
    pub secondary_locale: String,
    pub document_root_key: String,
    pub document_root_value: String,
}

fn locale_code(label: &str) -> String {
    label.split('/').next().unwrap_or(label).trim().to_owned()
}

fn document_root_key(org: &str) -> String {
    let slug: String = org
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c.to_ascii_lowercase() } else { '-' })
        .collect();
    let slug = slug.split('-').filter(|part| !part.is_empty()).collect::<Vec<_>>().join("-");
    let key = if slug.is_empty() { "ims".to_owned() } else { slug };
    format!("{}-docs", key.chars().take(50).collect::<String>())
}

fn document_root_value(source_dir: &str) -> String {
    let path = source_dir.replace('\\', "/");
    if path.starts_with('/') { format!("file://{path}") } else { format!("file:///{path}") }
}

#[derive(Debug, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct RegisterEntry {
    pub title: String,
    pub source_id: String,
    /// Relative path of the document, so the analysis can find its text in the bundle.
    pub file: String,
}

#[derive(Debug, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct OtherSource {
    pub file: String,
    pub source_id: String,
    /// `krav` | `stöd` | `övrigt`
    pub kind: String,
    pub reason: String,
    /// `förslag` (sorted from name and opening text) or `genomläsning` (changed when read).
    pub decided_by: String,
}

/// Sorts out documents that cannot be processes: standards, laws and other requirements to
/// comply with. Returns the kind and why, or `None` when the document may describe a process.
/// This is a first guess from the file name and the opening text; the reading of the document
/// can overrule it either way.
pub(crate) fn not_a_process(rel: &str, text: &str) -> Option<(&'static str, String)> {
    let name = rel.rsplit('/').next().unwrap_or(rel).to_lowercase().replace(['_', '-', '.'], " ");
    let tokens: Vec<&str> = name.split_whitespace().collect();
    let numbered_standard = tokens.iter().enumerate().any(|(i, token)| {
        let rest = token.strip_prefix("iso").or_else(|| token.strip_prefix("sis")).or_else(|| token.strip_prefix("iec"));
        match rest {
            Some("") => tokens.get(i + 1).is_some_and(|next| next.chars().next().is_some_and(|c| c.is_ascii_digit())),
            Some(rest) => rest.chars().next().is_some_and(|c| c.is_ascii_digit() || c == '/'),
            None => false,
        }
    }) || name.contains("ss en ") || name.starts_with("en iso");
    if numbered_standard {
        return Some(("krav", "Filnamnet är en standard (ISO/IEC/SIS) som ska efterlevas.".into()));
    }
    if ["förordning", "gdpr", "regulation", "lagtext"].iter().any(|key| name.contains(key)) {
        return Some(("krav", "Filnamnet pekar på en lag eller förordning.".into()));
    }
    let opening: String = text.chars().take(4_000).collect::<String>().to_lowercase();
    if ["international standard", "internationell standard", "svensk standard", "iso/iec", "specifies requirements for", "anger krav för"]
        .iter()
        .any(|key| opening.contains(key))
    {
        return Some(("krav", "Inledningen beskriver en standard eller ett kravdokument.".into()));
    }
    None
}

fn process_title(rel: &str) -> String {
    let name = rel.rsplit('/').next().unwrap_or(rel);
    let stem = name.rsplit_once('.').map_or(name, |(stem, _)| stem);
    let stem = stem.trim_end_matches(".docx").trim_end_matches(".pdf");
    // drop trailing version/date tokens such as "v2.0 2025-11-13" or "ver 1.1 20250227"
    let words: Vec<&str> = stem.split_whitespace().collect();
    let cut = words
        .iter()
        .position(|w| {
            let lw = w.to_lowercase();
            let has_digit = w.chars().any(|c| c.is_ascii_digit());
            ((lw.starts_with('v') || lw == "ver" || lw == "veer" || lw == "version") && (has_digit || lw == "ver" || lw == "version"))
                || (has_digit && w.chars().filter(|c| c.is_ascii_digit()).count() >= 4)
        })
        .unwrap_or(words.len());
    let mut kept: Vec<&str> = words[..cut].to_vec();
    while let Some(last) = kept.last() {
        let numeric = last.chars().all(|c| c.is_ascii_digit() || c == '.');
        let open_paren = last.starts_with('(') && !last.ends_with(')');
        if numeric || open_paren || matches!(*last, "-" | "–" | "—") || last.eq_ignore_ascii_case("veer") {
            kept.pop();
        } else {
            break;
        }
    }
    let title = kept.join(" ").replace('|', "/");
    if title.trim().is_empty() { stem.replace('|', "/") } else { title }
}

fn is_process_document(rel: &str) -> bool {
    let name = rel.rsplit('/').next().unwrap_or(rel).to_lowercase();
    let wanted = ["practice", "anvisning", "instruktion", "rutin", "procedure", "process", "riktlinje", "directive", "direktiv", "standard"];
    let unwanted = ["mall ", "template", "bilaga", "register", "record", "log", "minutes", "plan.", "draft", "old", "archive", "formulär", "form."];
    wanted.iter().any(|key| name.contains(key)) && !unwanted.iter().any(|key| name.contains(key) || rel.to_lowercase().contains(&format!("/{key}")))
}

/// `source_of` maps a relative file path to the baseline source holding its text.
pub(crate) fn g1_draft(
    p: &PlanParameters,
    files: &[FileEntry],
    source_of: &BTreeMap<String, String>,
) -> G1Draft {
    let mut areas: Vec<String> = Vec::new();
    for file in files {
        if file.area != "(rot)" && !areas.contains(&file.area) {
            areas.push(file.area.clone());
        }
    }
    areas.sort_by_key(|area| (area != &p.pilot_area, area.clone()));
    if !areas.contains(&p.pilot_area) {
        // The pilot can be a process family inside an area (e.g. Sales); it still has to be planned.
        areas.insert(0, p.pilot_area.clone());
    }
    areas.truncate(32);

    let mut register: Vec<RegisterEntry> = Vec::new();
    let mut seen = std::collections::BTreeSet::new();
    let mut entries_by_area: BTreeMap<String, Vec<String>> = BTreeMap::new();
    let pilot_key = p.pilot_area.to_lowercase();
    let mut pilot_process = String::new();
    let mut other_sources: Vec<OtherSource> = Vec::new();
    for file in files.iter().filter(|f| is_process_document(&f.rel)) {
        let Some(source_id) = source_of.get(&file.rel) else { continue };
        if let Some((kind, reason)) = not_a_process(&file.rel, &file.text) {
            other_sources.push(OtherSource {
                file: file.rel.clone(),
                source_id: source_id.clone(),
                kind: kind.into(),
                reason,
                decided_by: "förslag".into(),
            });
            continue;
        }
        let title = process_title(&file.rel);
        if register.len() >= 256 || !seen.insert(title.to_lowercase()) {
            continue;
        }
        if pilot_process.is_empty()
            && (file.area == p.pilot_area || title.to_lowercase().contains(&pilot_key))
        {
            pilot_process = title.clone();
        }
        entries_by_area.entry(file.area.clone()).or_default().push(title.clone());
        register.push(RegisterEntry { title, source_id: source_id.clone(), file: file.rel.clone() });
    }
    // Requirements that no process document name points to are still listed, so that nobody
    // wonders where the standards went.
    for file in files.iter().filter(|f| !is_process_document(&f.rel)) {
        let Some(source_id) = source_of.get(&file.rel) else { continue };
        if other_sources.len() >= 64 {
            break;
        }
        if let Some((kind, reason)) = not_a_process(&file.rel, &file.text) {
            other_sources.push(OtherSource {
                file: file.rel.clone(),
                source_id: source_id.clone(),
                kind: kind.into(),
                reason,
                decided_by: "förslag".into(),
            });
        }
    }
    if pilot_process.is_empty() {
        if let Some(first) = register.first() {
            pilot_process = first.title.clone();
        }
    }

    let mut design = String::from(
        "# G1-designunderlag — FÖRSLAG genererat av JAIne

Allt nedan är härlett ur mappstruktur och filnamn och är märkt FÖRSLAG tills en verksamhetsspecialist har granskat det. Innehållet i dokumenten har ännu inte tolkats till steg, roller eller flöden.

## Processkort (FÖRSLAG)

",
    );
    for (area, titles) in &entries_by_area {
        design.push_str(&format!("### {area}
"));
        for title in titles {
            design.push_str(&format!("- {title} — FÖRSLAG, steg/RACI/handoffs BEHÖVER BEKRÄFTAS
"));
        }
        design.push_str("\n");
    }
    design.push_str("## CATALOG.md (skelett)

| Område | Dokument | Föreslagen process |
|---|---|---|
");
    for area in &areas {
        let docs = files.iter().filter(|f| &f.area == area).count();
        let procs = entries_by_area.get(area).map_or(0, Vec::len);
        design.push_str(&format!("| {area} | {docs} | {procs} |
"));
    }
    design.push_str("
## SOURCE-MAP.md (skelett)

| Källfil | Status |
|---|---|
");
    for file in files.iter().filter(|f| source_of.contains_key(&f.rel)).take(300) {
        design.push_str(&format!("| {} | extracted |
", file.rel.replace('|', "/")));
    }
    if !other_sources.is_empty() {
        design.push_str("
## Dokument som inte blev processer (FÖRSLAG)

Krav och stöd beskriver inte hur verksamheten arbetar. De används som kravkälla och stöd, inte som processer.

| Dokument | Typ | Varför |
|---|---|---|
");
        for other in &other_sources {
            design.push_str(&format!("| {} | {} | {} |
", other.file.replace('|', "/"), other.kind, other.reason));
        }
    }
    design.push_str(&format!(
        "
## Föreslagen dokumentrot

`file://{}` (DOC_BASE_URL tom).

## Öppna frågor (BEHÖVER BEKRÄFTAS)

",
        p.source_dir
    ));
    for note in &p.notes {
        design.push_str(&format!("- {note}\n"));
    }
    design.push_str(
        "- Är processlistan komplett och rätt avgränsad? Dokument som inte är processer kan ha tagits med, och processer kan saknas.\n",
    );

    G1Draft {
        setup: DraftSetup {
            repository_name: p.repo_name.clone(),
            primary_locale: locale_code(&p.primary_locale),
            secondary_locale: locale_code(&p.secondary_locale),
            document_root_key: document_root_key(&p.org_name),
            document_root_value: document_root_value(&p.source_dir),
        },
        design,
        pilot_area: p.pilot_area.clone(),
        pilot_process,
        planned_areas: areas,
        process_register: register,
        other_sources,
    }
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

    #[test]
    fn org_name_strips_run_suffixes() {
        assert_eq!(org_from_folder(Path::new("/x/TechSeed-IMS-loop4")), "TechSeed");
        assert_eq!(org_from_folder(Path::new("/x/Inera-loop4")), "Inera");
        assert_eq!(org_from_folder(Path::new("/x/Acme")), "Acme");
    }

    #[test]
    fn language_detection_separates_swedish_and_english() {
        let (sv, en) = locale_scores("Det är viktigt att vi ska arbeta med det som är rätt för alla");
        assert!(sv > en);
        let (sv, en) = locale_scores("The process shall be followed and this is the rule for all of us");
        assert!(en > sv);
    }

    #[test]
    fn bundling_respects_top_folder_and_limits() {
        let file = |rel: &str, len: usize| FileEntry {
            rel: rel.into(),
            ext: "txt".into(),
            bytes: 1,
            status: FileStatus::Extracted,
            text: "x".repeat(len),
            area: rel.split('/').next().unwrap().into(),
        };
        let files = vec![file("A/1.txt", 100), file("A/2.txt", 100), file("B/1.txt", 100)];
        let bundles = bundle(&files, 10, 1 << 20);
        assert_eq!(bundles.len(), 2);
        assert!(bundles[0].name.contains('A') && bundles[1].name.contains('B'));
    }

    #[test]
    fn handoff_setup_is_derived_from_the_folder() {
        assert_eq!(document_root_key("Tech Seed AB"), "tech-seed-ab-docs");
        assert_eq!(document_root_key("Åäö"), "ims-docs");
        assert_eq!(document_root_value("/Users/x/Acme/"), "file:///Users/x/Acme/");
        assert_eq!(document_root_value("C:\\Docs\\Acme\\"), "file:///C:/Docs/Acme/");
        assert_eq!(locale_code("sv_SE / Svenska"), "sv_SE");
    }

    #[test]
    fn plan_has_no_placeholders() {
        let files = vec![];
        let params = derive_parameters(Path::new("/tmp"), &files);
        let plan = plan_markdown(&params, &files);
        assert!(!plan.contains("{{"));
    }

    /// Run with `IMS_SAMPLE_DIR=/path cargo test sample_folder -- --nocapture`.
    #[test]
    fn sample_folder() {
        let Some(dir) = std::env::var_os("IMS_SAMPLE_DIR") else { return };
        let root = PathBuf::from(dir);
        let files = scan(&root).unwrap();
        let params = derive_parameters(&root, &files);
        println!("{}", plan_markdown(&params, &files));
        let failed: Vec<_> = files.iter().filter(|f| !matches!(f.status, FileStatus::Extracted | FileStatus::Truncated)).collect();
        for f in failed {
            println!("NOT READ: {} -> {}", f.rel, status_label(&f.status));
        }
        let bundles = bundle(&files, 60, 3 << 20);
        println!("bundles: {} sizes {:?}", bundles.len(), bundles.iter().map(|b| b.text.len()).collect::<Vec<_>>());
    }

    #[test]
    fn standards_are_requirements_and_practices_are_not() {
        for name in ["Krav/ISO 9001 2015.pdf", "Standarder/ISO27001-Information security.pdf", "SS-EN ISO 14001.pdf", "sis_iso 45001.pdf"] {
            assert_eq!(not_a_process(name, "").map(|(kind, _)| kind), Some("krav"), "{name}");
        }
        assert_eq!(not_a_process("Sales/Sales Practice.docx", "Så arbetar vi med försäljning").map(|(k, _)| k), None);
        assert_eq!(
            not_a_process("Leverans/Delivery Standard.pdf", "This International Standard specifies requirements for").map(|(k, _)| k),
            Some("krav")
        );
        // A practice that merely mentions a standard stays a candidate process.
        assert_eq!(not_a_process("Rutin avvikelse.docx", "Enligt ISO 9001 hanterar vi avvikelser så här").map(|(k, _)| k), None);
    }
}
