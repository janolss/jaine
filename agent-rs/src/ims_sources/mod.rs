//! Immutable, project-bound source snapshots for IMS agents.
use std::{
    io::{Read, Write},
    path::{Path, PathBuf},
};

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use uuid::Uuid;

use crate::{
    folder_extract::{self, FileStatus},
    platform::private_fs,
    projects::{self, ProjectLookup},
};

const MAX_MANIFEST_BYTES: u64 = 2 * 1024 * 1024;
const MAX_MISSION_BYTES: usize = 1024 * 1024;
const MAX_CORPUS_BYTES: usize = 128 * 1024 * 1024;
const MAX_READ_CHARS: usize = 8_000;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Source {
    pub source_id: Uuid,
    pub name: String,
    pub status: String,
    pub sha256: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub original_sha256: Option<String>,
    pub chars: usize,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Manifest {
    pub manifest_id: Uuid,
    pub project_id: Uuid,
    pub mission_text: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_folder: Option<String>,
    pub sources: Vec<Source>,
}

#[derive(Debug, Serialize)]
pub(crate) struct ManifestVerification {
    pub ok: bool,
    pub changed: Vec<String>,
}

#[derive(Debug, Serialize)]
pub(crate) struct AgentContext {
    pub mission_text: String,
    pub manifest_summary: Value,
    pub tool_defs: Value,
}

fn manifest_dir(data: &Path, project_id: Uuid, manifest_id: Uuid) -> PathBuf {
    data.join("ims-sources")
        .join(project_id.to_string())
        .join(manifest_id.to_string())
}

fn read_file(path: &Path, max: u64) -> Result<Vec<u8>, String> {
    let file = private_fs::open_private(path, false)?;
    if file.metadata().map_err(|error| error.to_string())?.len() > max {
        return Err("Källan överskrider tillåten storlek".into());
    }
    let mut bytes = Vec::new();
    file.take(max + 1)
        .read_to_end(&mut bytes)
        .map_err(|error| error.to_string())?;
    if bytes.len() as u64 > max {
        return Err("Källan överskrider tillåten storlek".into());
    }
    Ok(bytes)
}

fn write_new(path: &Path, bytes: &[u8]) -> Result<(), String> {
    let mut file = private_fs::create_new_private(path)?;
    file.write_all(bytes)
        .and_then(|()| file.sync_all())
        .map_err(|error| error.to_string())?;
    private_fs::sync_dir(path.parent().ok_or("Ogiltig källsökväg")?)
        .map_err(|error| error.to_string())
}

pub(crate) fn create_manifest(
    data: &Path,
    project_id: Uuid,
    mission_text: String,
    folder: &str,
) -> Result<Manifest, String> {
    if !matches!(projects::lookup(data, project_id), ProjectLookup::Found) {
        return Err("Projektet är inte tillgängligt".into());
    }
    if mission_text.trim().is_empty() || mission_text.len() > MAX_MISSION_BYTES {
        return Err("Uppdraget måste innehålla text och får vara högst 1 MB".into());
    }
    let root = folder_extract::resolve_folder(folder)?;
    let manifest_id = Uuid::new_v4();
    let dir = manifest_dir(data, project_id, manifest_id);
    private_fs::create_parents(&dir)?;
    private_fs::private_dir(&dir)?;
    let entries = folder_extract::scan_for_ims(&root, &dir)?;
    if entries.is_empty() {
        return Err("Mappen innehåller inga källor".into());
    }
    let mut total = 0usize;
    let mut sources = Vec::with_capacity(entries.len());
    for entry in entries {
        let source_id = Uuid::new_v4();
        let (status, sha256, chars) = match entry.status {
            FileStatus::Extracted if entry.ext == "zip" => (
                "unsupported: arkivlistning är inte källtext".to_owned(),
                None,
                0,
            ),
            FileStatus::Extracted => {
                total = total
                    .checked_add(entry.text.len())
                    .ok_or("Källmaterialet är för stort")?;
                if total > MAX_CORPUS_BYTES {
                    return Err("Källmaterialet överskrider 128 MB; välj ett mindre urval".into());
                }
                let digest = projects::source_digest(&entry.text);
                write_new(&dir.join(format!("{source_id}.txt")), entry.text.as_bytes())?;
                (
                    "readable".to_owned(),
                    Some(digest),
                    entry.text.chars().count(),
                )
            }
            FileStatus::Truncated => (
                "truncated: text exceeds extraction limit".to_owned(),
                None,
                0,
            ),
            FileStatus::Empty => ("empty".to_owned(), None, 0),
            FileStatus::Failed(reason) => (format!("unreadable: {reason}"), None, 0),
            FileStatus::Skipped(reason) => (format!("unsupported: {reason}"), None, 0),
        };
        sources.push(Source {
            source_id,
            name: entry.rel,
            status,
            sha256,
            original_sha256: entry.original_sha256,
            chars,
        });
    }
    let source_folder = Some(root.to_string_lossy().into_owned());
    let manifest = Manifest {
        manifest_id,
        project_id,
        mission_text,
        source_folder,
        sources,
    };
    let bytes = serde_json::to_vec(&manifest).map_err(|error| error.to_string())?;
    if bytes.len() as u64 > MAX_MANIFEST_BYTES {
        return Err("Källförteckningen är för stor".into());
    }
    write_new(&dir.join("manifest.json"), &bytes)?;
    Ok(manifest)
}

pub(crate) fn load_manifest(
    data: &Path,
    project_id: Uuid,
    manifest_id: Uuid,
) -> Result<Manifest, String> {
    if !matches!(projects::lookup(data, project_id), ProjectLookup::Found) {
        return Err("Projektet är inte tillgängligt".into());
    }
    let bytes = read_file(
        &manifest_dir(data, project_id, manifest_id).join("manifest.json"),
        MAX_MANIFEST_BYTES,
    )?;
    let manifest: Manifest = serde_json::from_slice(&bytes).map_err(|error| error.to_string())?;
    if manifest.project_id != project_id || manifest.manifest_id != manifest_id {
        return Err("Källmanifestets projektbindning stämmer inte".into());
    }
    Ok(manifest)
}

fn source_text(data: &Path, manifest: &Manifest, source_id: Uuid) -> Result<String, String> {
    let source = manifest
        .sources
        .iter()
        .find(|source| source.source_id == source_id)
        .ok_or("Källan finns inte i manifestet")?;
    let digest = source
        .sha256
        .as_ref()
        .ok_or_else(|| format!("Källan kan inte läsas: {}", source.status))?;
    let bytes = read_file(
        &manifest_dir(data, manifest.project_id, manifest.manifest_id)
            .join(format!("{source_id}.txt")),
        MAX_CORPUS_BYTES as u64,
    )?;
    let text = String::from_utf8(bytes).map_err(|error| error.to_string())?;
    if &projects::source_digest(&text) != digest {
        return Err("Källans innehåll skiljer sig från manifestet".into());
    }
    Ok(text)
}

pub(crate) fn verify_manifest(
    data: &Path,
    project_id: Uuid,
    manifest_id: Uuid,
) -> Result<ManifestVerification, String> {
    let manifest = load_manifest(data, project_id, manifest_id)?;
    let mut changed = Vec::new();
    for source in &manifest.sources {
        if source.sha256.is_some() && source_text(data, &manifest, source.source_id).is_err() {
            changed.push(source.source_id.to_string());
        }
    }
    Ok(ManifestVerification {
        ok: changed.is_empty(),
        changed,
    })
}

pub(crate) fn agent_context(
    data: &Path,
    project_id: Uuid,
    manifest_id: Uuid,
) -> Result<AgentContext, String> {
    let manifest = load_manifest(data, project_id, manifest_id)?;
    let verification = verify_manifest(data, project_id, manifest_id)?;
    if !verification.ok {
        return Err(format!(
            "Källor har ändrats eller saknas: {}",
            verification.changed.join(", ")
        ));
    }
    Ok(AgentContext {
        mission_text: manifest.mission_text,
        manifest_summary: json!({"sourceManifestId": manifest_id, "sourceFolder": manifest.source_folder, "sources": manifest.sources}),
        tool_defs: json!([
            {"name":"ims_source_list","description":"Lista versionsbundna källor och lässtatus, i sidor; fortsätt med nextOffset","inputSchema":{"type":"object","properties":{"offset":{"type":"integer","minimum":0}},"additionalProperties":false}},
            {"name":"ims_source_search","description":"Sök i alla läsbara källor; använd offset för att läsa träffen","inputSchema":{"type":"object","properties":{"query":{"type":"string"}},"required":["query"],"additionalProperties":false}},
            {"name":"ims_source_read","description":"Läs källtext med teckenoffset; fortsätt med nextOffset","inputSchema":{"type":"object","properties":{"sourceId":{"type":"string"},"offset":{"type":"integer","minimum":0}},"required":["sourceId","offset"],"additionalProperties":false}}
        ]),
    })
}

const LIST_PAGE: usize = 50;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ListArgs {
    #[serde(default)]
    offset: usize,
}

/// One page of the source list: what is needed to choose and read a source. The hashes
/// that bind a source to its version stay with JAIne.
fn list_page(sources: &[Source], offset: usize) -> Value {
    let rows: Vec<Value> = sources
        .iter()
        .skip(offset)
        .take(LIST_PAGE)
        .map(|s| json!({"sourceId":s.source_id,"name":s.name,"status":s.status,"chars":s.chars}))
        .collect();
    let next = offset.saturating_add(rows.len());
    json!({"sources":rows,"total":sources.len(),"nextOffset":(next < sources.len()).then_some(next)})
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SearchArgs {
    query: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct ReadArgs {
    source_id: Uuid,
    offset: usize,
}

pub(crate) fn call_tool(
    data: &Path,
    project_id: Uuid,
    manifest_id: Uuid,
    name: &str,
    args: Value,
) -> Result<Value, String> {
    call_with_budget(data, project_id, manifest_id, name, args, None)
}

pub(crate) fn call_with_budget(
    data: &Path,
    project_id: Uuid,
    manifest_id: Uuid,
    name: &str,
    args: Value,
    inventory_bytes: Option<usize>,
) -> Result<Value, String> {
    let manifest = load_manifest(data, project_id, manifest_id)?;
    match name {
        "ims_source_list" => {
            let ListArgs { offset } =
                serde_json::from_value(args).map_err(|_| "Ogiltiga listargument".to_owned())?;
            Ok(list_page(&manifest.sources, offset))
        }
        "ims_source_search" => {
            let SearchArgs { query } =
                serde_json::from_value(args).map_err(|error| error.to_string())?;
            if query.trim().is_empty() || query.len() > 256 {
                return Err("Söktext måste vara 1–256 tecken".into());
            }
            let needle = query.to_lowercase();
            let mut matches = Vec::new();
            for source in &manifest.sources {
                if source.sha256.is_none() {
                    continue;
                }
                let text = source_text(data, &manifest, source.source_id)?;
                if search_text(source.source_id, &text, &needle, &mut matches) {
                    return Ok(json!({"matches":matches,"more":true}));
                }
            }
            Ok(json!({"matches":matches,"more":false}))
        }
        "ims_source_read" => {
            let ReadArgs { source_id, offset } =
                serde_json::from_value(args).map_err(|error| error.to_string())?;
            let text = source_text(data, &manifest, source_id)?;
            let (chunk, next, has_more) = match inventory_bytes {
                Some(bytes) => inventory_chunk(&text, offset, bytes)?,
                None => read_chunk(&text, offset)?,
            };
            let name = manifest
                .sources
                .iter()
                .find(|source| source.source_id == source_id)
                .map(|source| source.name.as_str());
            Ok(
                json!({"sourceId":source_id,"name":name,"offset":offset,"text":chunk,"nextOffset":next,"hasMore":has_more}),
            )
        }
        _ => Err("Okänt källverktyg".into()),
    }
}

fn search_text(source_id: Uuid, text: &str, needle: &str, matches: &mut Vec<Value>) -> bool {
    let mut line_offset = 0;
    for (line_no, line) in text.split_inclusive('\n').enumerate() {
        let mut folded = String::new();
        let mut char_at_byte = Vec::new();
        for (index, ch) in line.chars().enumerate() {
            for lower in ch.to_lowercase() {
                let before = folded.len();
                folded.push(lower);
                char_at_byte.extend(std::iter::repeat_n(index, folded.len() - before));
            }
        }
        for (byte, _) in folded.match_indices(needle) {
            let position = char_at_byte[byte];
            let start = position.saturating_sub(120);
            let end = (position + needle.chars().count() + 120).min(line.chars().count());
            let excerpt: String = line.chars().skip(start).take(end - start).collect();
            matches.push(json!({
                "sourceId":source_id, "line":line_no + 1,
                "offset":line_offset + position, "excerpt":excerpt
            }));
            if matches.len() == 50 {
                return true;
            }
        }
        line_offset += line.chars().count();
    }
    false
}

// Concatenate adjacent pages from one immutable snapshot. The text is JSON inside
// a tool message, so account for both escaping passes, including control characters.
fn inventory_chunk(
    text: &str,
    offset: usize,
    mut remaining: usize,
) -> Result<(String, usize, bool), String> {
    let mut chars = text.chars();
    if offset > 0 && chars.nth(offset - 1).is_none() {
        return Err("Offset ligger utanför källan".into());
    }
    let mut chunk = String::new();
    let mut next = offset;
    for _ in 0..4 {
        for _ in 0..24_000 {
            let Some(ch) = chars.next() else {
                return Ok((chunk, next, false));
            };
            let cost = match ch {
                '"' | '\\' => 4,
                '\n' | '\r' | '\t' | '\u{8}' | '\u{c}' => 3,
                '\0'..='\u{1f}' => 7,
                _ => ch.len_utf8(),
            };
            if cost > remaining {
                return Ok((chunk, next, true));
            }
            remaining -= cost;
            chunk.push(ch);
            next += 1;
        }
    }
    Ok((chunk, next, !chars.as_str().is_empty()))
}

fn read_chunk(text: &str, offset: usize) -> Result<(String, usize, bool), String> {
    let total = text.chars().count();
    if offset > total {
        return Err("Offset ligger utanför källan".into());
    }
    let chunk: String = text.chars().skip(offset).take(MAX_READ_CHARS).collect();
    let next = offset + chunk.chars().count();
    Ok((chunk, next, next < total))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn inventory_combines_pages_without_utf8_gaps_or_broken_json() {
        let text = "abÖ🙂\n\"\\\u{1}".repeat(18000);
        let mut offset = 0;
        let mut joined = String::new();
        loop {
            let (part, next, more) = inventory_chunk(&text, offset, 96000).unwrap();
            assert!(next > offset);
            if offset == 0 {
                assert!(next > 24000);
            }
            assert!(json!(json!(part).to_string()).to_string().len() <= 96006);
            joined.push_str(&part);
            offset = next;
            if !more {
                break;
            }
        }
        assert_eq!(joined, text);
        assert!(inventory_chunk(&text, offset + 1, 96000).is_err());
        assert_eq!(
            inventory_chunk(&"a".repeat(100000), 0, 96000).unwrap().1,
            96000
        );
    }

    #[test]
    fn the_source_list_is_paged_and_complete() {
        let source = |n: usize| Source {
            source_id: Uuid::new_v4(),
            name: format!("källa {n}"),
            status: "readable".into(),
            sha256: Some("a".repeat(64)),
            original_sha256: None,
            chars: n,
        };
        let sources: Vec<Source> = (0..LIST_PAGE + 3).map(source).collect();
        let first = list_page(&sources, 0);
        assert_eq!(
            (first["total"].as_u64(), first["nextOffset"].as_u64()),
            (Some(53), Some(50))
        );
        assert!(!first.to_string().contains("sha256"));
        let last = list_page(&sources, 50);
        assert_eq!(last["sources"].as_array().unwrap().len(), 3);
        assert!(last["nextOffset"].is_null());
    }

    #[test]
    fn reads_passages_beyond_legacy_extraction_limit() {
        let root = std::env::temp_dir().join(format!("ims-source-test-{}", Uuid::new_v4()));
        std::fs::create_dir(&root).unwrap();
        let text = format!(
            "{}Slutlig pilot: Sälj, språk svenska och engelska.",
            "x".repeat(75_000)
        );
        std::fs::write(root.join("uppdrag.txt"), &text).unwrap();
        let snapshots = std::fs::canonicalize(std::env::temp_dir())
            .unwrap()
            .join(format!("ims-copy-test-{}", Uuid::new_v4()));
        private_fs::create_parents(&snapshots).unwrap();
        let files = folder_extract::scan_for_ims(&root, &snapshots).unwrap();
        assert_eq!(files[0].status, FileStatus::Extracted);
        let (passage, next, has_more) = read_chunk(&files[0].text, 75_000).unwrap();
        assert!(passage.contains("Slutlig pilot: Sälj"));
        assert!(!has_more);
        assert_eq!(next, files[0].text.chars().count());
        std::fs::remove_file(root.join("uppdrag.txt")).unwrap();
        std::fs::remove_dir(root).unwrap();
        std::fs::remove_dir(snapshots).unwrap();
    }

    #[test]
    fn search_locates_late_match_in_long_unicode_line_for_followup_read() {
        let source_id = Uuid::new_v4();
        let text = format!("{}Åtgärd i SÄLJ-piloten", "x".repeat(75_000));
        let mut matches = Vec::new();
        assert!(!search_text(source_id, &text, "sälj", &mut matches));
        assert_eq!(matches[0]["offset"], 75_009);
        assert!(
            matches[0]["excerpt"]
                .as_str()
                .unwrap()
                .contains("SÄLJ-piloten")
        );
        let offset = matches[0]["offset"].as_u64().unwrap() as usize;
        assert!(read_chunk(&text, offset).unwrap().0.starts_with("SÄLJ"));
    }

    #[test]
    fn refuses_changed_private_source_snapshot() {
        let data = std::fs::canonicalize(std::env::temp_dir())
            .unwrap()
            .join(format!("ims-snapshot-test-{}", Uuid::new_v4()));
        let project_id = Uuid::new_v4();
        let manifest_id = Uuid::new_v4();
        let source_id = Uuid::new_v4();
        let dir = manifest_dir(&data, project_id, manifest_id);
        private_fs::create_parents(&dir).unwrap();
        let path = dir.join(format!("{source_id}.txt"));
        write_new(&path, b"Original").unwrap();
        let manifest = Manifest {
            manifest_id,
            project_id,
            mission_text: "Uppdrag".into(),
            source_folder: None,
            sources: vec![Source {
                source_id,
                name: "test.txt".into(),
                status: "readable".into(),
                sha256: Some(projects::source_digest("Original")),
                original_sha256: None,
                chars: 8,
            }],
        };
        assert_eq!(
            source_text(&data, &manifest, source_id).unwrap(),
            "Original"
        );
        std::fs::write(&path, "Ändrat").unwrap();
        assert!(source_text(&data, &manifest, source_id).is_err());
        std::fs::remove_file(path).unwrap();
        std::fs::remove_dir(dir).unwrap();
        std::fs::remove_dir(data.join("ims-sources").join(project_id.to_string())).unwrap();
        std::fs::remove_dir(data.join("ims-sources")).unwrap();
        std::fs::remove_dir(data).unwrap();
    }
}
