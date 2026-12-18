#![allow(dead_code)]
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::sync::{LazyLock, Mutex};
use std::time::{Duration, Instant, SystemTime};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum TurnRole {
    User,
    Assistant,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ChatTurn {
    #[serde(default, rename = "createdAt", skip_serializing_if = "Option::is_none")]
    pub(crate) created_at: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) stats: Option<crate::chat_stats::ChatTurnStats>,
    pub role: TurnRole,
    pub content: String,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Source {
    pub repository_id: String,
    pub kind: SourceKind,
    pub id: String,
    pub title: String,
}
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub enum SourceKind {
    Role,
    Process,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ModelSelection {
    pub provider: String,
    pub model: String,
}

#[derive(Clone, PartialEq)]
pub enum ProviderBinding {
    Server(uuid::Uuid),
    Credential(uuid::Uuid, [u8; 32]),
}
impl std::fmt::Debug for ProviderBinding {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("ProviderBinding([redacted])")
    }
}

impl ModelSelection {
    pub fn validate(&self) -> Result<(), &'static str> {
        if crate::provider::registered_provider(&self.provider).is_none() {
            return Err("Unknown provider");
        }

        if self.model.is_empty()
            || self.model.len() > 512
            || self.model.trim() != self.model
            || self.model.chars().any(char::is_control)
        {
            return Err("Invalid model");
        }
        Ok(())
    }
}

pub fn is_copilot_provider(provider: &str) -> bool {
    matches!(provider, "copilot-chat-only" | "copilot-2c8-grounded")
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct SessionRecord {
    turns: Vec<ChatTurn>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    archived_turns: Vec<ChatTurn>,
    source: Option<Source>,
    pending_role_process: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    repository_id: Option<String>,
    // Missing in legacy snapshots: only newly created, still-empty sessions may bind.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    repository_unbound: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    model_selection: Option<ModelSelection>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    project_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    // Old saved sessions may carry this field. Keep them read-only.
    workflow_binding: Option<serde_json::Value>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    project_binding_frozen: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    model_writes_blocked: bool,
    updated_at: SystemTime,
    #[serde(skip, default = "Instant::now")]
    monotonic_updated_at: Instant,
    #[serde(skip)]
    age_at_load: Duration,
    #[serde(skip, default = "uuid::Uuid::new_v4")]
    generation: uuid::Uuid,
    #[serde(skip)]
    active_chats: usize,
    #[serde(skip)]
    provider_binding: Option<ProviderBinding>,
}
/// The turns of a session that the model is given.
pub(crate) const CONTEXT_TURNS: usize = 16;
const MAX_TURNS: usize = CONTEXT_TURNS;
const MAX_SAVED_TURNS: usize = 256;
const HISTORY_PAGE_SIZE: usize = 16;
const MAX_TURN_CHARS: usize = 6_000;
const SESSION_TTL: Duration = Duration::from_secs(60 * 60);
impl SessionRecord {
    pub(crate) fn has_archived_turns(&self) -> bool {
        !self.archived_turns.is_empty()
    }

    pub(crate) fn valid(&self) -> bool {
        self.turns.len() <= MAX_TURNS
            && self.archived_turns.len().saturating_add(self.turns.len()) <= MAX_SAVED_TURNS
            && (self.archived_turns.is_empty() || self.turns.len() == MAX_TURNS)
            && self.archived_turns.iter().chain(&self.turns).all(|turn| {
                let content = turn
                    .content
                    .strip_suffix("\n…[truncated]")
                    .unwrap_or(&turn.content);
                content.encode_utf16().count() <= MAX_TURN_CHARS
            })
            && self
                .updated_at
                .duration_since(SystemTime::now())
                .unwrap_or_default()
                <= SESSION_TTL
            && self
                .source
                .as_ref()
                .is_none_or(|source| !source.repository_id.is_empty() && !source.id.is_empty())
            && self
                .model_selection
                .as_ref()
                .is_none_or(|s| s.validate().is_ok())
            && self.project_id.as_deref().is_none_or(valid_project_id)
            && self.repository_id.as_deref().is_none_or(|id| {
                uuid::Uuid::parse_str(id).is_ok_and(|parsed| parsed.to_string() == id)
            })
            && !(self.repository_id.is_some() && self.repository_unbound)
    }
    pub(crate) fn new() -> Self {
        Self {
            turns: Vec::new(),
            archived_turns: Vec::new(),
            source: None,
            pending_role_process: false,
            repository_id: None,
            repository_unbound: true,
            model_selection: None,
            project_id: None,
            workflow_binding: None,
            project_binding_frozen: false,
            model_writes_blocked: false,
            updated_at: SystemTime::now(),
            monotonic_updated_at: Instant::now(),
            age_at_load: Duration::ZERO,
            generation: uuid::Uuid::new_v4(),
            active_chats: 0,
            provider_binding: None,
        }
    }
    fn touch(&mut self) {
        self.updated_at = SystemTime::now();
        self.monotonic_updated_at = Instant::now();
        self.age_at_load = Duration::ZERO;
    }
}
struct Sessions {
    map: HashMap<String, SessionRecord>,
    disk: Option<crate::session_disk::Writer>,
    failed: bool,
    extended_history: bool,
}
static SESSIONS: LazyLock<Mutex<Sessions>> = LazyLock::new(|| {
    Mutex::new(Sessions {
        map: HashMap::new(),
        disk: None,
        failed: false,
        extended_history: false,
    })
});
fn sessions() -> std::sync::MutexGuard<'static, Sessions> {
    SESSIONS.lock().expect("sessions mutex poisoned")
}

#[cfg(test)]
pub(crate) fn fail_storage_for_test() {
    sessions().failed = true;
}

pub fn enable_persistence(data: &std::path::Path, extended_history: bool) -> Result<(), String> {
    let (disk, map) = crate::session_disk::Disk::open_mode(data, extended_history)?;
    let mut guard = sessions();
    if guard.disk.is_some() || !guard.map.is_empty() {
        return Err("session store already initialized".into());
    }
    guard.map = map;
    let wall_now = SystemTime::now();
    let mono_now = Instant::now();
    guard.map.retain(|_, record| {
        let age = wall_now
            .duration_since(record.updated_at)
            .unwrap_or_default();
        if age > SESSION_TTL {
            return false;
        }
        record.monotonic_updated_at = mono_now;
        record.age_at_load = age;
        true
    });
    guard.disk = Some(crate::session_disk::Writer::start(disk, &guard.map)?);
    guard.extended_history = extended_history;
    Ok(())
}
fn prune_expired(sessions: &mut Sessions, now: Instant) {
    sessions.map.retain(|_, rec| !expired(rec, now));
}
fn expired(rec: &SessionRecord, now: Instant) -> bool {
    rec.active_chats == 0
        && now
            .duration_since(rec.monotonic_updated_at)
            .saturating_add(rec.age_at_load)
            > SESSION_TTL
}
// Serialize mutations (including lease changes), but allow read-only access
// to the last committed version while the writer syncs the next one.
static MUTATION: Mutex<()> = Mutex::new(());
fn update<T>(id: &str, f: impl FnOnce(&mut Sessions) -> T) -> Result<T, String> {
    let _mutation = MUTATION.lock().expect("session mutation poisoned");
    let mut guard = sessions();
    if guard.failed {
        return Err("session storage unavailable; restart required".into());
    }
    let now = Instant::now();
    let mut removed: Vec<_> = guard
        .map
        .iter()
        .filter(|(_, r)| expired(r, now))
        .map(|(key, _)| key.clone())
        .collect();
    let Some(writer) = guard.disk.clone() else {
        for key in &removed {
            guard.map.remove(key);
        }
        let existed = guard.map.contains_key(id);
        let result = f(&mut guard);
        if existed && !guard.map.contains_key(id) {
            removed.push(id.to_owned());
        }
        crate::saved_chats::forget(&removed);
        return Ok(result);
    };
    let mut staged = Sessions {
        map: HashMap::new(),
        disk: None,
        failed: false,
        extended_history: guard.extended_history,
    };
    if let Some(record) = guard.map.get(id).filter(|r| !expired(r, now)) {
        staged.map.insert(id.to_owned(), record.clone());
    }
    let result = f(&mut staged);
    let next = staged.map.remove(id);
    debug_assert!(staged.map.is_empty());
    let changed = next.as_ref() != guard.map.get(id);
    if !changed && removed.is_empty() {
        return Ok(result);
    }
    if changed && next.is_none() {
        removed.push(id.to_owned());
    }
    drop(guard);
    let put = if changed {
        next.clone().map(|record| (id.to_owned(), record))
    } else {
        None
    };
    let persist = || writer.save(removed.clone(), put);
    let saved = if tokio::runtime::Handle::try_current()
        .is_ok_and(|h| h.runtime_flavor() == tokio::runtime::RuntimeFlavor::MultiThread)
    {
        tokio::task::block_in_place(persist)
    } else {
        persist()
    };
    let mut guard = sessions();
    if let Err(error) = saved {
        guard.failed = error.uncertain;
        return Err(format!("session storage failed: {}", error.message));
    }
    for key in &removed {
        guard.map.remove(key);
    }
    crate::saved_chats::forget(&removed);
    if let Some(record) = next {
        guard.map.insert(id.to_owned(), record);
    }
    Ok(result)
}
/// What a stored turn that was too long ends with.
pub(crate) const TRUNCATED: &str = "\n…[truncated]";

pub(crate) fn trim_content(text: &str) -> String {
    if text.encode_utf16().count() <= MAX_TURN_CHARS {
        return text.to_string();
    }
    let mut units = 0;
    let end = text
        .char_indices()
        .find_map(|(index, ch)| {
            units += ch.len_utf16();
            (units > MAX_TURN_CHARS).then_some(index)
        })
        .unwrap_or(text.len());
    format!("{}{TRUNCATED}", &text[..end])
}
pub struct ChatLease {
    id: String,
    generation: uuid::Uuid,
}

impl Drop for ChatLease {
    fn drop(&mut self) {
        let _mutation = MUTATION.lock().expect("session mutation poisoned");
        let mut guard = sessions();
        if let Some(record) = guard.map.get_mut(&self.id)
            && record.generation == self.generation
        {
            record.active_chats -= 1;
        }
    }
}

#[derive(Debug)]
pub enum ChatBindingError {
    Conflict,
    Legacy,
    Storage(String),
}

pub fn bind_chat(id: &str, repository_id: &str) -> Result<ChatLease, ChatBindingError> {
    let generation = update(id, |s| -> Result<uuid::Uuid, ChatBindingError> {
        let record = s
            .map
            .entry(id.to_owned())
            .or_insert_with(SessionRecord::new);
        if record
            .model_selection
            .as_ref()
            .and_then(|s| crate::provider::registered_provider(&s.provider))
            .is_some_and(|provider| provider.requires_binding())
            && record.active_chats != 0
        {
            return Err(ChatBindingError::Conflict);
        }
        match record.repository_id.as_deref() {
            Some(existing) if existing != repository_id => {
                return Err(ChatBindingError::Conflict);
            }
            None if !record.repository_unbound
                || !record.turns.is_empty()
                || !record.archived_turns.is_empty()
                || record.source.is_some()
                || record.pending_role_process =>
            {
                return Err(ChatBindingError::Legacy);
            }
            None => {
                record.repository_id = Some(repository_id.to_owned());
                record.repository_unbound = false;
            }
            _ => {}
        }
        if s.extended_history
            && record
                .turns
                .len()
                .saturating_add(record.archived_turns.len())
                .saturating_add(record.active_chats.saturating_add(1).saturating_mul(2))
                > MAX_SAVED_TURNS
        {
            return Err(ChatBindingError::Storage(
                "session history is full; start a new session".into(),
            ));
        }
        record.active_chats = record
            .active_chats
            .checked_add(1)
            .ok_or_else(|| ChatBindingError::Storage("Too many active chats".into()))?;
        record.touch();
        Ok(record.generation)
    })
    .map_err(ChatBindingError::Storage)??;
    Ok(ChatLease {
        id: id.to_owned(),
        generation,
    })
}

pub fn bind_existing_provider_chat(
    id: &str,
    repository_id: &str,
    provider_id: &str,
    binding: &ProviderBinding,
) -> Result<Option<ChatLease>, String> {
    let generation = update(id, |s| {
        let Some(record) = s.map.get_mut(id) else {
            return Ok(None);
        };
        if record.repository_id.as_deref() != Some(repository_id)
            || record.provider_binding.as_ref() != Some(binding)
            || !record
                .model_selection
                .as_ref()
                .is_some_and(|selection| selection.provider == provider_id)
            || record.active_chats != 0
        {
            return Ok(None);
        }
        if s.extended_history
            && record.turns.len() + record.archived_turns.len() + 2 > MAX_SAVED_TURNS
        {
            return Err("session history is full; start a new session".to_string());
        }
        record.active_chats = 1;
        record.touch();
        Ok(Some(record.generation))
    })??;
    Ok(generation.map(|generation| ChatLease {
        id: id.to_owned(),
        generation,
    }))
}

pub fn bind_existing_process_review(
    id: &str,
    repository_id: &str,
) -> Result<Option<ChatLease>, String> {
    let _mutation = MUTATION.lock().expect("session mutation poisoned");
    let mut guard = sessions();
    if guard.failed {
        return Err("session storage unavailable; restart required".into());
    }
    let Some(record) = guard.map.get_mut(id) else {
        return Ok(None);
    };
    if expired(record, Instant::now())
        || record.repository_id.as_deref() != Some(repository_id)
        || record.model_selection.as_ref().is_some_and(|selection| {
            crate::provider::registered_provider(&selection.provider).is_none_or(|provider| {
                provider.requires_binding() && record.provider_binding.is_none()
            })
        })
        || record.active_chats != 0
    {
        return Ok(None);
    }
    record.active_chats = 1;
    let generation = record.generation;
    Ok(Some(ChatLease {
        id: id.to_owned(),
        generation,
    }))
}

pub fn get_session_turns(id: &str) -> Result<Vec<ChatTurn>, String> {
    update(id, |s| {
        s.map.get(id).map(|r| r.turns.clone()).unwrap_or_default()
    })
}

pub fn read_session_turns(id: &str) -> Result<Option<Vec<ChatTurn>>, String> {
    let guard = sessions();
    if guard.failed {
        return Err("session storage unavailable; restart required".into());
    }
    Ok(guard
        .map
        .get(id)
        .filter(|rec| !expired(rec, Instant::now()))
        .map(|rec| rec.turns.clone()))
}

pub fn read_repository_turns(
    id: &str,
    repository_id: &str,
) -> Result<Option<Vec<ChatTurn>>, String> {
    let guard = sessions();
    if guard.failed {
        return Err("session storage unavailable; restart required".into());
    }
    Ok(guard
        .map
        .get(id)
        .filter(|rec| !expired(rec, Instant::now()))
        .filter(|rec| rec.repository_id.as_deref() == Some(repository_id))
        .map(|rec| rec.turns.clone()))
}

pub enum HistoryPage {
    Missing,
    InvalidCursor,
    Page(Vec<ChatTurn>, Option<String>),
}

pub fn read_repository_history_page(
    id: &str,
    repository_id: &str,
    cursor: Option<&str>,
) -> Result<HistoryPage, String> {
    let guard = sessions();
    if guard.failed {
        return Err("session storage unavailable; restart required".into());
    }
    let Some(record) = guard
        .map
        .get(id)
        .filter(|rec| !expired(rec, Instant::now()))
        .filter(|rec| rec.repository_id.as_deref() == Some(repository_id))
    else {
        return Ok(HistoryPage::Missing);
    };
    let total = record.archived_turns.len() + record.turns.len();
    let offset = match cursor {
        None => 0,
        Some(cursor) => {
            let Some((generation, offset_text)) = cursor.split_once(':') else {
                return Ok(HistoryPage::InvalidCursor);
            };
            let Ok(offset) = offset_text.parse::<usize>() else {
                return Ok(HistoryPage::InvalidCursor);
            };
            if generation != record.generation.to_string()
                || offset == 0
                || offset > total
                || offset.to_string() != offset_text
            {
                return Ok(HistoryPage::InvalidCursor);
            }
            offset
        }
    };
    let turns: Vec<_> = record
        .archived_turns
        .iter()
        .chain(&record.turns)
        .skip(offset)
        .take(HISTORY_PAGE_SIZE)
        .cloned()
        .collect();
    let end = offset + turns.len();
    let next = (end < total).then(|| format!("{}:{end}", record.generation));
    Ok(HistoryPage::Page(turns, next))
}

const DISCOVERY_PAGE_SIZE: usize = 100;

pub fn discover_repository_sessions(
    repository_id: &str,
    after: Option<&str>,
) -> Result<(Vec<String>, Option<String>), String> {
    let guard = sessions();
    if guard.failed {
        return Err("session storage unavailable; restart required".into());
    }
    Ok(discovery_page(&guard, repository_id, after, Instant::now()))
}

fn discovery_page(
    store: &Sessions,
    repository_id: &str,
    after: Option<&str>,
    now: Instant,
) -> (Vec<String>, Option<String>) {
    let mut ids = std::collections::BinaryHeap::new();
    for (id, record) in &store.map {
        if record.repository_id.as_deref() != Some(repository_id)
            || expired(record, now)
            || !uuid::Uuid::parse_str(id).is_ok_and(|parsed| parsed.to_string() == *id)
            || after.is_some_and(|cursor| id.as_str() <= cursor)
        {
            continue;
        }
        ids.push(id.as_str());
        if ids.len() > DISCOVERY_PAGE_SIZE + 1 {
            ids.pop();
        }
    }
    let mut ids = ids.into_sorted_vec();
    let more = ids.len() > DISCOVERY_PAGE_SIZE;
    ids.truncate(DISCOVERY_PAGE_SIZE);
    let next = more.then(|| ids.last().unwrap().to_string());
    (ids.into_iter().map(str::to_owned).collect(), next)
}
pub fn get_model_selection(id: &str) -> Result<Option<ModelSelection>, String> {
    update(id, |s| {
        s.map.get(id).and_then(|r| r.model_selection.clone())
    })
}
pub fn read_model_selection(id: &str) -> Result<Option<Option<ModelSelection>>, String> {
    let guard = sessions();
    if guard.failed {
        return Err("session storage unavailable; restart required".into());
    }
    Ok(guard
        .map
        .get(id)
        .filter(|rec| !expired(rec, Instant::now()))
        .map(|rec| rec.model_selection.clone()))
}
fn valid_project_id(id: &str) -> bool {
    uuid::Uuid::parse_str(id).is_ok_and(|parsed| parsed.to_string() == id)
}

pub fn read_project(id: &str) -> Result<Option<(uuid::Uuid, Option<String>)>, String> {
    let guard = sessions();
    if guard.failed {
        return Err("session storage unavailable; restart required".into());
    }
    Ok(guard
        .map
        .get(id)
        .filter(|r| !expired(r, Instant::now()))
        .map(|r| (r.generation, r.project_id.clone())))
}

pub(crate) fn model_writes_blocked(id: &str) -> Result<bool, String> {
    let guard = sessions();
    if guard.failed {
        return Err("session storage unavailable; restart required".into());
    }
    guard
        .map
        .get(id)
        .filter(|record| !expired(record, Instant::now()))
        .map(|record| record.model_writes_blocked || record.workflow_binding.is_some())
        .ok_or_else(|| "session not found".into())
}

pub(crate) fn block_model_writes(id: &str) -> Result<(), String> {
    update(id, |sessions| {
        let record = sessions.map.get_mut(id).ok_or("session not found")?;
        record.model_writes_blocked = true;
        record.touch();
        Ok(())
    })?
}

type FrozenProjectBinding = (Option<String>, bool);

pub(crate) fn freeze_project_binding(id: &str) -> Result<Option<FrozenProjectBinding>, String> {
    update(id, |sessions| {
        let record = sessions.map.get_mut(id)?;
        record.project_binding_frozen = true;
        record.touch();
        Some((
            record.project_id.clone(),
            record.model_writes_blocked || record.workflow_binding.is_some(),
        ))
    })
}

#[derive(Debug, PartialEq, Eq)]
pub enum BindProject {
    Bound,
    NotFound,
    Conflict,
}

pub fn bind_project(
    id: &str,
    generation: uuid::Uuid,
    project_id: &str,
) -> Result<BindProject, String> {
    if !valid_project_id(project_id) {
        return Err("invalid project ID".into());
    }
    update(id, |s| {
        let Some(record) = s.map.get_mut(id).filter(|r| r.generation == generation) else {
            return BindProject::NotFound;
        };
        if record
            .model_selection
            .as_ref()
            .is_some_and(|s| s.provider == "copilot-chat-only")
        {
            return BindProject::Conflict;
        }
        match record.project_id.as_deref() {
            Some(existing) if existing == project_id => BindProject::Bound,
            Some(_) => BindProject::Conflict,
            None if record.project_binding_frozen => BindProject::Conflict,
            None => {
                record.project_id = Some(project_id.to_owned());
                record.touch();
                BindProject::Bound
            }
        }
    })
}
pub fn model_selection_or_default(
    id: &str,
    default: ModelSelection,
) -> Result<ModelSelection, String> {
    update(id, |s| {
        if let Some(selection) = s.map.get(id).and_then(|rec| rec.model_selection.clone()) {
            return Ok(selection);
        }
        default.validate().map_err(str::to_string)?;
        let rec = s
            .map
            .entry(id.to_string())
            .or_insert_with(SessionRecord::new);
        rec.model_selection = Some(default.clone());
        rec.touch();
        Ok(default)
    })?
}
#[cfg(test)]
pub fn set_model_selection(id: &str, selection: ModelSelection) -> Result<(), String> {
    set_model_selection_authenticated(id, selection, None)
}

pub fn set_model_selection_authenticated(
    id: &str,
    selection: ModelSelection,
    binding: Option<&ProviderBinding>,
) -> Result<(), String> {
    selection.validate().map_err(str::to_string)?;
    let registered =
        crate::provider::registered_provider(&selection.provider).ok_or("Unknown provider")?;
    update(id, |s| {
        if registered.requires_binding() && !s.map.contains_key(id) {
            return Err("Session authentication unavailable".into());
        }
        let rec = s
            .map
            .entry(id.to_string())
            .or_insert_with(SessionRecord::new);
        if rec
            .model_selection
            .as_ref()
            .is_some_and(|s| s.provider != selection.provider)
        {
            return Err("Changing provider requires a new session".into());
        }
        if registered.requires_binding()
            && (binding.is_none() || rec.provider_binding.as_ref() != binding)
        {
            return Err("Session authentication unavailable".into());
        }
        if rec.active_chats != 0 {
            return Err("Session busy".into());
        }
        rec.model_selection = Some(selection);
        rec.touch();
        Ok(())
    })?
}

#[cfg(test)]
pub fn create_copilot_session(
    repository_id: &str,
    model: &str,
    binding: ProviderBinding,
) -> Result<String, String> {
    create_copilot_session_with_provider(repository_id, model, binding, "copilot-chat-only")
}

pub fn create_copilot_session_with_provider(
    repository_id: &str,
    model: &str,
    binding: ProviderBinding,
    provider: &str,
) -> Result<String, String> {
    if !is_copilot_provider(provider) {
        return Err("Invalid Copilot provider".into());
    }
    create_model_session(
        repository_id,
        ModelSelection {
            provider: provider.into(),
            model: model.into(),
        },
        Some(binding),
    )
}

pub fn create_model_session(
    repository_id: &str,
    selection: ModelSelection,
    binding: Option<ProviderBinding>,
) -> Result<String, String> {
    selection.validate().map_err(str::to_string)?;
    let registered =
        crate::provider::registered_provider(&selection.provider).ok_or("Unknown provider")?;
    if registered.requires_binding() != binding.is_some() {
        return Err("Invalid provider authentication".into());
    }
    let id = uuid::Uuid::new_v4().to_string();
    update(&id, |s| {
        if s.map.contains_key(&id) {
            return Err("Session collision".to_string());
        }
        let mut record = SessionRecord::new();
        record.repository_id = Some(repository_id.to_string());
        record.repository_unbound = false;
        record.model_selection = Some(selection);
        record.provider_binding = binding;
        s.map.insert(id.clone(), record);
        Ok(id.clone())
    })?
}
pub fn provider_binding_matches(id: &str, binding: &ProviderBinding) -> Result<bool, String> {
    update(id, |s| {
        s.map
            .get(id)
            .is_some_and(|r| r.provider_binding.as_ref() == Some(binding))
    })
}

pub fn clear_copilot_config(id: &str, repository_id: &str) -> Result<bool, String> {
    update(id, |s| {
        let Some(record) = s.map.get_mut(id) else {
            return Ok(false);
        };
        if record.repository_id.as_deref() != Some(repository_id)
            || !record
                .model_selection
                .as_ref()
                .is_some_and(|v| is_copilot_provider(&v.provider))
        {
            return Ok(false);
        }
        if record.active_chats != 0 {
            return Err("Session busy".to_string());
        }
        record.provider_binding = None;
        Ok(true)
    })?
}
pub fn append_session_turn(id: &str, role: TurnRole, content: &str) -> Result<(), String> {
    let saved = crate::saved_chats::recorder();
    let (created_at, stats) = crate::chat_stats::metadata(&role);
    let turn = ChatTurn {
        created_at,
        stats,
        role,
        content: content.to_owned(),
    };
    update(id, |s| {
        let rec = s
            .map
            .entry(id.to_string())
            .or_insert_with(SessionRecord::new);
        if s.extended_history && rec.turns.len() + rec.archived_turns.len() >= MAX_SAVED_TURNS {
            return Err("session history is full; start a new session".to_string());
        }
        rec.turns.push(ChatTurn {
            content: trim_content(&turn.content),
            ..turn.clone()
        });
        if rec.turns.len() > MAX_TURNS {
            let oldest = rec.turns.remove(0);
            if s.extended_history {
                rec.archived_turns.push(oldest);
            }
        }
        rec.touch();
        Ok::<_, String>(())
    })??;
    saved.record(id, &turn);
    Ok(())
}

/// Gives a new session the latest turns of an earlier chat. They are not saved again.
pub fn seed_session_turns(id: &str, turns: &[ChatTurn]) -> Result<(), String> {
    update(id, |s| {
        let record = s.map.get_mut(id).ok_or("session not found")?;
        record.turns = turns[turns.len().saturating_sub(CONTEXT_TURNS)..]
            .iter()
            .map(|turn| ChatTurn {
                content: trim_content(&turn.content),
                ..turn.clone()
            })
            .collect();
        record.touch();
        Ok::<_, String>(())
    })?
}

/// The repository and model a session that has not expired is bound to.
pub fn read_session_binding(id: &str) -> Result<Option<(String, ModelSelection)>, String> {
    let guard = sessions();
    if guard.failed {
        return Err("session storage unavailable; restart required".into());
    }
    Ok(guard
        .map
        .get(id)
        .filter(|rec| !expired(rec, Instant::now()))
        .and_then(|rec| Some((rec.repository_id.clone()?, rec.model_selection.clone()?))))
}
pub fn get_session_source(id: &str, repository_id: &str) -> Result<Option<Source>, String> {
    update(id, |s| {
        let rec = s.map.get_mut(id)?;
        if rec
            .source
            .as_ref()
            .is_some_and(|source| source.repository_id != repository_id)
        {
            rec.source = None;
            rec.pending_role_process = false;
        }
        rec.source.clone()
    })
}
pub fn set_session_source(id: &str, source: Option<Source>) -> Result<(), String> {
    update(id, |s| {
        let rec = s
            .map
            .entry(id.to_string())
            .or_insert_with(SessionRecord::new);
        rec.source = source;
        rec.pending_role_process = false;
        rec.touch();
    })
}
pub fn pending_role_process(id: &str) -> Result<bool, String> {
    update(id, |s| {
        s.map.get(id).is_some_and(|r| r.pending_role_process)
    })
}
pub fn set_pending_role_process(id: &str, pending: bool) -> Result<(), String> {
    update(id, |s| {
        if let Some(rec) = s.map.get_mut(id) {
            rec.pending_role_process = pending;
            rec.touch();
        }
    })
}
pub fn clear_session(id: &str) -> Result<(), String> {
    update(id, |s| {
        s.map.remove(id);
    })
}
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn old_workflow_chat_remains_readable_but_cannot_write() {
        let id = create_model_session(
            "aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa",
            ModelSelection {
                provider: "ollama".into(),
                model: "test".into(),
            },
            None,
        )
        .unwrap();
        update(&id, |sessions| {
            sessions.map.get_mut(&id).unwrap().workflow_binding =
                Some(serde_json::json!({"runId": "old", "phase": "pilot"}));
        })
        .unwrap();
        assert!(model_writes_blocked(&id).unwrap());
        assert!(freeze_project_binding(&id).unwrap().unwrap().1);
        clear_session(&id).unwrap();
    }

    fn isolated_expiry_test(mode: &str) {
        // Any update in this process can prune another test's expired record.
        let output = std::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "sessions::tests::isolated_expiry_child",
                "--nocapture",
            ])
            .env("JAINE_TEST_SESSION_EXPIRY", mode)
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "isolated session test failed:\n{}\n{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
    }

    #[test]
    fn isolated_expiry_child() {
        match std::env::var("JAINE_TEST_SESSION_EXPIRY").as_deref() {
            Ok("read-selection") => read_selection_expiry_case(),
            Ok("project-binding") => project_binding_expiry_case(),
            Ok("concurrent-prune") => concurrent_prune_case(),
            Err(_) => {}
            Ok(_) => panic!("unknown isolated session test"),
        }
    }

    #[test]
    fn copilot_config_is_process_bound_and_clear_respects_active_chat() {
        let repo = "aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa";
        let identity = uuid::Uuid::new_v4();
        let binding = ProviderBinding::Server(identity);
        let id = create_copilot_session(repo, "synthetic", binding.clone()).unwrap();
        assert!(provider_binding_matches(&id, &binding).unwrap());
        assert!(
            !provider_binding_matches(&id, &ProviderBinding::Server(uuid::Uuid::new_v4())).unwrap()
        );
        let record = sessions().map.get(&id).unwrap().clone();
        let snapshot = serde_json::to_string(&record).unwrap();
        assert!(!snapshot.contains(&identity.to_string()));
        let restored: SessionRecord = serde_json::from_str(&snapshot).unwrap();
        assert_eq!(restored.provider_binding, None);
        assert!(!clear_copilot_config(&id, "bbbbbbbb-bbbb-4bbb-8bbb-bbbbbbbbbbbb").unwrap());
        let lease = bind_chat(&id, repo).unwrap();
        assert!(clear_copilot_config(&id, repo).is_err());
        assert!(provider_binding_matches(&id, &binding).unwrap());
        drop(lease);
        assert!(clear_copilot_config(&id, repo).unwrap());
        assert!(!provider_binding_matches(&id, &binding).unwrap());
        clear_session(&id).unwrap();
    }

    #[test]
    fn pat_binding_is_ephemeral_and_never_serialized() {
        let repo = "aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa";
        let identity = uuid::Uuid::new_v4();
        let binding = ProviderBinding::Credential(
            identity,
            crate::copilot::pat_fingerprint(identity, "fixture-pat-a"),
        );
        let id = create_copilot_session(repo, "synthetic", binding.clone()).unwrap();
        let record = sessions().map.get(&id).unwrap().clone();
        let snapshot = serde_json::to_string(&record).unwrap();
        assert!(!snapshot.contains("fixture-pat-a"));
        assert!(!snapshot.contains(&identity.to_string()));
        assert!(!format!("{record:?}").contains("fixture-pat-a"));
        let restored: SessionRecord = serde_json::from_str(&snapshot).unwrap();
        assert_eq!(restored.provider_binding, None);
        assert!(provider_binding_matches(&id, &binding).unwrap());
        assert!(!provider_binding_matches(&id, &ProviderBinding::Server(identity)).unwrap());
        assert!(
            !provider_binding_matches(
                &id,
                &ProviderBinding::Credential(
                    identity,
                    crate::copilot::pat_fingerprint(identity, "fixture-pat-b")
                )
            )
            .unwrap()
        );
        clear_session(&id).unwrap();
    }

    #[test]
    fn copilot_sessions_are_new_immutable_and_exclusive() {
        let repo = "aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa";
        let id = create_copilot_session(
            repo,
            "synthetic-model",
            ProviderBinding::Server(uuid::Uuid::new_v4()),
        )
        .unwrap();
        assert!(get_session_turns(&id).unwrap().is_empty());
        let (generation, _) = read_project(&id).unwrap().unwrap();
        assert_eq!(
            bind_project(&id, generation, "bbbbbbbb-bbbb-4bbb-8bbb-bbbbbbbbbbbb").unwrap(),
            BindProject::Conflict
        );
        let lease = bind_chat(&id, repo).unwrap();
        assert!(matches!(
            bind_chat(&id, repo),
            Err(ChatBindingError::Conflict)
        ));
        assert!(
            set_model_selection(
                &id,
                ModelSelection {
                    provider: "ollama".into(),
                    model: "synthetic".into()
                }
            )
            .is_err()
        );
        drop(lease);
        assert!(
            set_model_selection(
                &id,
                ModelSelection {
                    provider: "ollama".into(),
                    model: "synthetic".into()
                }
            )
            .is_err()
        );
        let other = uuid::Uuid::new_v4().to_string();
        assert!(
            set_model_selection(
                &other,
                ModelSelection {
                    provider: "copilot-chat-only".into(),
                    model: "synthetic".into()
                }
            )
            .is_err()
        );
        clear_session(&id).unwrap();
    }

    #[test]
    fn discovery_excludes_expired_without_touching_or_pruning() {
        let repo = uuid::Uuid::new_v4().to_string();
        let id = uuid::Uuid::new_v4().to_string();
        let mut record = SessionRecord::new();
        record.repository_id = Some(repo.clone());
        record.repository_unbound = false;
        record.age_at_load = SESSION_TTL + Duration::from_secs(1);
        let updated_at = record.updated_at;
        let mut store = Sessions {
            map: HashMap::from([(id.clone(), record)]),
            disk: None,
            failed: false,
            extended_history: false,
        };
        assert_eq!(
            discovery_page(&store, &repo, None, Instant::now()),
            (vec![], None)
        );
        let record = store.map.get_mut(&id).unwrap();
        assert_eq!(record.updated_at, updated_at);
        assert!(expired(record, Instant::now()));
        record.active_chats = 1;
        assert_eq!(
            discovery_page(&store, &repo, None, Instant::now()),
            (vec![id], None)
        );
    }

    #[test]
    fn repository_history_rejects_legacy_and_expired_without_touching() {
        let repo = "aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa";
        let legacy_id = "history-unit-legacy";
        let bound_id = "history-unit-bound";
        let mut legacy_json = serde_json::to_value(SessionRecord::new()).unwrap();
        legacy_json
            .as_object_mut()
            .unwrap()
            .remove("repository_unbound");
        legacy_json["turns"] = serde_json::json!([{"role":"User","content":"legacy private"}]);
        let legacy: SessionRecord = serde_json::from_value(legacy_json).unwrap();
        let mut bound = SessionRecord::new();
        bound.repository_id = Some(repo.into());
        bound.repository_unbound = false;
        bound.turns.push(ChatTurn {
            created_at: None,
            stats: None,
            role: TurnRole::User,
            content: "private".into(),
        });
        let timestamp = bound.updated_at;
        {
            let mut store = sessions();
            store.map.insert(legacy_id.into(), legacy);
            store.map.insert(bound_id.into(), bound);
        }
        assert_eq!(read_repository_turns(legacy_id, repo).unwrap(), None);
        assert_eq!(
            read_repository_turns(bound_id, repo)
                .unwrap()
                .unwrap()
                .len(),
            1
        );
        {
            let mut store = sessions();
            let bound = store.map.get_mut(bound_id).unwrap();
            assert_eq!(bound.updated_at, timestamp);
            bound.age_at_load = SESSION_TTL + Duration::from_secs(1);
        }
        assert_eq!(read_repository_turns(bound_id, repo).unwrap(), None);
        clear_session(legacy_id).unwrap();
        clear_session(bound_id).unwrap();
    }

    #[test]
    fn repository_binding_is_atomic_and_pinned_until_all_chats_finish() {
        let id = "atomic-repository-binding";
        let a = "aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa";
        let b = "bbbbbbbb-bbbb-4bbb-8bbb-bbbbbbbbbbbb";
        let start = std::sync::Arc::new(std::sync::Barrier::new(16));
        let finish = std::sync::Arc::new(std::sync::Barrier::new(16));
        let workers: Vec<_> = (0..16)
            .map(|i| {
                let start = start.clone();
                let finish = finish.clone();
                std::thread::spawn(move || {
                    let repo = if i % 2 == 0 { a } else { b };
                    start.wait();
                    let lease = bind_chat(id, repo);
                    finish.wait();
                    (repo, lease.is_ok())
                })
            })
            .collect();
        let results: Vec<_> = workers
            .into_iter()
            .map(|worker| worker.join().unwrap())
            .collect();
        let winner = results.iter().find(|(_, ok)| *ok).unwrap().0;
        assert!(results.iter().all(|(repo, ok)| *ok == (*repo == winner)));
        let lease = bind_chat(id, winner).unwrap();
        {
            let mut guard = sessions();
            guard.map.get_mut(id).unwrap().age_at_load = SESSION_TTL + Duration::from_secs(1);
        }
        let other = if winner == a { b } else { a };
        assert!(matches!(
            bind_chat(id, other),
            Err(ChatBindingError::Conflict)
        ));
        drop(lease);
        let replacement = bind_chat(id, other).unwrap();
        drop(replacement);
        clear_session(id).unwrap();
    }

    #[test]
    fn default_model_is_bound_once_even_with_concurrent_requests() {
        let id = "test-default-concurrent";
        let handles: Vec<_> = (0..8)
            .map(|n| {
                std::thread::spawn(move || {
                    model_selection_or_default(
                        id,
                        ModelSelection {
                            provider: "ollama".into(),
                            model: format!("model-{n}"),
                        },
                    )
                    .unwrap()
                })
            })
            .collect();
        let selections: Vec<_> = handles.into_iter().map(|h| h.join().unwrap()).collect();
        assert!(
            selections
                .iter()
                .all(|selection| *selection == selections[0])
        );
        clear_session(id).unwrap();
    }

    #[test]
    fn append_trims_to_max_turns() {
        let id = "test-append-trim";
        for i in 0..20 {
            append_session_turn(id, TurnRole::User, &format!("turn {i}")).unwrap();
        }
        let turns = get_session_turns(id).unwrap();
        assert_eq!(turns.len(), MAX_TURNS);
        assert_eq!(turns.first().unwrap().content, "turn 4");
        clear_session(id).unwrap();
    }

    pub(super) fn history_capacity_reserves_two_turns_for_each_in_flight_chat() {
        let id = "test-history-capacity";
        let repo = "aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa";
        drop(bind_chat(id, repo).unwrap());
        for i in 0..MAX_SAVED_TURNS - 4 {
            append_session_turn(id, TurnRole::User, &format!("turn {i}")).unwrap();
        }
        let a = bind_chat(id, repo).unwrap();
        let b = bind_chat(id, repo).unwrap();
        assert!(matches!(
            bind_chat(id, repo),
            Err(ChatBindingError::Storage(_))
        ));
        for i in 0..4 {
            append_session_turn(id, TurnRole::Assistant, &format!("last {i}")).unwrap();
        }
        drop(a);
        drop(b);
        assert!(append_session_turn(id, TurnRole::User, "overflow").is_err());
        assert!(matches!(
            bind_chat(id, repo),
            Err(ChatBindingError::Storage(_))
        ));
        let guard = sessions();
        let record = &guard.map[id];
        assert_eq!(
            record.archived_turns.len() + record.turns.len(),
            MAX_SAVED_TURNS
        );
        assert_eq!(record.archived_turns[0].content, "turn 0");
        assert_eq!(record.turns.last().unwrap().content, "last 3");
        drop(guard);
        clear_session(id).unwrap();
    }

    pub(super) fn concurrent_capacity_checks_do_not_overbook() {
        let id = "test-history-capacity-race";
        let repo = "aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa";
        drop(bind_chat(id, repo).unwrap());
        for _ in 0..MAX_SAVED_TURNS - 2 {
            append_session_turn(id, TurnRole::User, "synthetic").unwrap();
        }
        let start = std::sync::Arc::new(std::sync::Barrier::new(8));
        let finish = std::sync::Arc::new(std::sync::Barrier::new(8));
        let workers: Vec<_> = (0..8)
            .map(|_| {
                let start = start.clone();
                let finish = finish.clone();
                std::thread::spawn(move || {
                    start.wait();
                    let lease = bind_chat(id, repo);
                    let succeeded = lease.is_ok();
                    finish.wait();
                    drop(lease);
                    succeeded
                })
            })
            .collect();
        assert_eq!(
            workers
                .into_iter()
                .map(|worker| worker.join().unwrap())
                .filter(|succeeded| *succeeded)
                .count(),
            1
        );
        clear_session(id).unwrap();
    }

    #[test]
    fn default_history_evicts_old_turns_and_never_hits_extended_quota() {
        let id = "test-default-history-quota";
        let repo = "aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa";
        drop(bind_chat(id, repo).unwrap());
        for i in 0..300 {
            append_session_turn(id, TurnRole::User, &format!("turn {i}")).unwrap();
        }
        let lease = bind_chat(id, repo).unwrap();
        let turns = get_session_turns(id).unwrap();
        assert_eq!(turns.len(), 16);
        assert_eq!(turns[0].content, "turn 284");
        assert!(sessions().map[id].archived_turns.is_empty());
        drop(lease);
        clear_session(id).unwrap();
    }

    #[test]
    fn append_truncates_long_content() {
        let id = "test-truncate";
        let long = "x".repeat(MAX_TURN_CHARS + 100);
        append_session_turn(id, TurnRole::User, &long).unwrap();
        let turns = get_session_turns(id).unwrap();
        assert_eq!(turns.len(), 1);
        assert!(turns[0].content.ends_with("…[truncated]"));
        assert!(turns[0].content.chars().count() <= MAX_TURN_CHARS + 20);
        clear_session(id).unwrap();
    }

    #[test]
    fn expired_sessions_are_pruned() {
        let id = "test-prune";
        append_session_turn(id, TurnRole::User, "hello").unwrap();
        set_model_selection(
            id,
            ModelSelection {
                provider: "ollama".into(),
                model: "selected".into(),
            },
        )
        .unwrap();
        {
            let mut guard = sessions();
            if let Some(rec) = guard.map.get_mut(id) {
                rec.monotonic_updated_at = Instant::now() - SESSION_TTL - Duration::from_secs(1);
            }
        }
        assert!(get_session_turns(id).unwrap().is_empty());
        assert_eq!(get_model_selection(id).unwrap(), None);
    }

    #[test]
    fn expiry_boundary_matches_node() {
        let now = Instant::now();
        let record = |updated_at| SessionRecord {
            turns: Vec::new(),
            archived_turns: Vec::new(),
            source: None,
            pending_role_process: false,
            repository_id: None,
            repository_unbound: false,
            model_selection: None,
            project_id: None,
            workflow_binding: None,
            project_binding_frozen: false,
            model_writes_blocked: false,
            updated_at: SystemTime::now(),
            monotonic_updated_at: updated_at,
            age_at_load: Duration::ZERO,
            generation: uuid::Uuid::new_v4(),
            active_chats: 0,
            provider_binding: None,
        };
        let mut sessions = Sessions {
            disk: None,
            failed: false,
            extended_history: false,
            map: HashMap::from([
                ("at-limit".into(), record(now - SESSION_TTL)),
                (
                    "expired".into(),
                    record(now - SESSION_TTL - Duration::from_millis(1)),
                ),
                (
                    "expired-after-restart".into(),
                    SessionRecord {
                        age_at_load: Duration::from_secs(30 * 60) + Duration::from_millis(1),
                        ..record(now - Duration::from_secs(30 * 60))
                    },
                ),
            ]),
        };
        prune_expired(&mut sessions, now);
        assert!(sessions.map.contains_key("at-limit"));
        assert!(!sessions.map.contains_key("expired"));
        assert!(!sessions.map.contains_key("expired-after-restart"));
    }

    #[test]
    fn read_selection_does_not_touch_or_prune() {
        isolated_expiry_test("read-selection");
    }

    fn read_selection_expiry_case() {
        let id = "test-read-expiry";
        set_model_selection(
            id,
            ModelSelection {
                provider: "ollama".into(),
                model: "selected".into(),
            },
        )
        .unwrap();
        {
            let mut guard = sessions();
            let record = guard.map.get_mut(id).unwrap();
            record.age_at_load = SESSION_TTL - Duration::from_secs(30);
            record.monotonic_updated_at = Instant::now() - Duration::from_secs(10);
        }
        let before = sessions().map.get(id).unwrap().clone();
        assert_eq!(
            read_model_selection(id).unwrap().unwrap().unwrap().model,
            "selected"
        );
        assert_eq!(read_session_turns(id).unwrap(), Some(vec![]));
        assert_eq!(*sessions().map.get(id).unwrap(), before);
        {
            let mut guard = sessions();
            guard.map.get_mut(id).unwrap().age_at_load = SESSION_TTL;
        }
        assert_eq!(read_model_selection(id).unwrap(), None);
        assert_eq!(read_session_turns(id).unwrap(), None);
        assert!(sessions().map.contains_key(id));
        clear_session(id).unwrap();
    }

    #[test]
    fn project_binding_is_atomic_and_rejects_replaced_or_expired_session() {
        isolated_expiry_test("project-binding");
    }

    fn project_binding_expiry_case() {
        let id = "test-project-concurrent";
        append_session_turn(id, TurnRole::User, "synthetic").unwrap();
        let generation = read_project(id).unwrap().unwrap().0;
        let ids = [
            uuid::Uuid::new_v4().to_string(),
            uuid::Uuid::new_v4().to_string(),
        ];
        let workers: Vec<_> = ids
            .iter()
            .cloned()
            .map(|project| {
                std::thread::spawn(move || bind_project(id, generation, &project).unwrap())
            })
            .collect();
        let results: Vec<_> = workers.into_iter().map(|w| w.join().unwrap()).collect();
        assert_eq!(
            results.iter().filter(|r| **r == BindProject::Bound).count(),
            1
        );
        assert_eq!(
            results
                .iter()
                .filter(|r| **r == BindProject::Conflict)
                .count(),
            1
        );
        let selected = read_project(id).unwrap().unwrap().1.unwrap();
        let before = sessions().map.get(id).unwrap().clone();
        assert_eq!(
            read_project(id).unwrap().unwrap().1.as_deref(),
            Some(selected.as_str())
        );
        assert_eq!(*sessions().map.get(id).unwrap(), before);
        assert_eq!(
            bind_project(id, generation, &selected).unwrap(),
            BindProject::Bound
        );
        assert_eq!(*sessions().map.get(id).unwrap(), before);
        clear_session(id).unwrap();
        append_session_turn(id, TurnRole::User, "replacement").unwrap();
        assert_eq!(
            bind_project(id, generation, &selected).unwrap(),
            BindProject::NotFound
        );
        {
            let mut guard = sessions();
            guard.map.get_mut(id).unwrap().age_at_load = SESSION_TTL + Duration::from_secs(1);
        }
        assert!(read_project(id).unwrap().is_none());
        let new_generation = sessions().map.get(id).unwrap().generation;
        assert_eq!(
            bind_project(id, new_generation, &selected).unwrap(),
            BindProject::NotFound
        );
        clear_session(id).unwrap();
    }

    #[test]
    fn another_update_prunes_expired_sessions() {
        isolated_expiry_test("concurrent-prune");
    }

    fn concurrent_prune_case() {
        let id = "test-prune-by-other-session";
        append_session_turn(id, TurnRole::User, "synthetic").unwrap();
        {
            let mut guard = sessions();
            guard.map.get_mut(id).unwrap().age_at_load = SESSION_TTL + Duration::from_secs(1);
        }
        std::thread::spawn(|| append_session_turn("other-session", TurnRole::User, "synthetic"))
            .join()
            .unwrap()
            .unwrap();
        assert!(!sessions().map.contains_key(id));
        clear_session("other-session").unwrap();
    }

    #[test]
    fn truncation_counts_utf16_units_without_splitting_characters() {
        assert_eq!(
            trim_content(&"😀".repeat(3_001)),
            format!("{}\n…[truncated]", "😀".repeat(3_000))
        );
        assert_eq!(
            trim_content(&format!("{}😀", "a".repeat(5_999))),
            format!("{}\n…[truncated]", "a".repeat(5_999))
        );
    }
}

#[cfg(test)]
mod persistence_tests {
    use super::*;
    use std::fs;
    use std::path::PathBuf;
    use std::process::Command;

    fn root() -> PathBuf {
        let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("target")
            .join(format!("session-test-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(&root).unwrap();
        root
    }
    fn child(root: &std::path::Path, mode: &str) {
        let output = Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "sessions::persistence_tests::child_process",
                "--nocapture",
            ])
            .env("JAINE_TEST_DATA", root.join("Data"))
            .env("JAINE_TEST_MODE", mode)
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "child failed: {}\n{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
    }

    #[test]
    fn child_process() {
        let Some(data) = std::env::var_os("JAINE_TEST_DATA") else {
            return;
        };
        let data = PathBuf::from(data);
        let mode = std::env::var("JAINE_TEST_MODE").unwrap();
        if mode == "history-disable" {
            let error = enable_persistence(&data, false).unwrap_err();
            assert!(error.contains("extended session history exists"));
            return;
        }
        if mode == "locked" {
            assert!(enable_persistence(&data, false).is_err());
            return;
        }
        if mode == "memory-write" {
            append_session_turn("memory", TurnRole::User, "transient").unwrap();
            let generation = read_project("memory").unwrap().unwrap().0;
            assert_eq!(
                bind_project("memory", generation, "aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa").unwrap(),
                BindProject::Bound
            );
            return;
        }
        if mode == "memory-read" {
            assert!(get_session_turns("memory").unwrap().is_empty());
            assert!(read_project("memory").unwrap().is_none());
            assert!(!data.exists());
            return;
        }
        let extended = matches!(
            mode.as_str(),
            "history-write"
                | "history-read"
                | "history-upgrade"
                | "history-upgrade-read"
                | "history-capacity"
                | "history-concurrency"
        );
        enable_persistence(&data, extended).unwrap();
        match mode.as_str() {
            "default-history-write" => {
                let repo = "aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa";
                drop(bind_chat("default-history", repo).unwrap());
                for i in 0..300 {
                    append_session_turn("default-history", TurnRole::User, &format!("turn {i}"))
                        .unwrap();
                }
                drop(bind_chat("default-history", repo).unwrap());
            }
            "default-history-read" => {
                let repo = "aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa";
                let turns = get_session_turns("default-history").unwrap();
                assert_eq!(turns.len(), 16);
                assert_eq!(turns[0].content, "turn 284");
                assert!(matches!(
                    read_repository_history_page("default-history", repo, None).unwrap(),
                    HistoryPage::Page(turns, None) if turns.len() == 16 && turns[0].content == "turn 284"
                ));
                drop(bind_chat("default-history", repo).unwrap());
            }
            "history-capacity" => {
                super::tests::history_capacity_reserves_two_turns_for_each_in_flight_chat()
            }
            "history-concurrency" => super::tests::concurrent_capacity_checks_do_not_overbook(),
            "history-write" => {
                let repo = "aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa";
                drop(bind_chat("paged", repo).unwrap());
                for i in 0..40 {
                    append_session_turn("paged", TurnRole::User, &format!("turn {i}")).unwrap();
                }
            }
            "history-read" => {
                let repo = "aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa";
                let mut cursor = None;
                let mut contents = Vec::new();
                loop {
                    match read_repository_history_page("paged", repo, cursor.as_deref()).unwrap() {
                        HistoryPage::Page(turns, next) => {
                            contents.extend(turns.into_iter().map(|turn| turn.content));
                            if next.is_none() {
                                break;
                            }
                            cursor = next;
                        }
                        _ => panic!("missing page"),
                    }
                }
                assert_eq!(
                    contents,
                    (0..40).map(|i| format!("turn {i}")).collect::<Vec<_>>()
                );
                assert_eq!(get_session_turns("paged").unwrap()[0].content, "turn 24");
                assert!(matches!(
                    read_repository_history_page(
                        "paged",
                        "bbbbbbbb-bbbb-4bbb-8bbb-bbbbbbbbbbbb",
                        None
                    )
                    .unwrap(),
                    HistoryPage::Missing
                ));
            }
            "history-upgrade" => {
                let repo = "aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa";
                let lease = bind_chat("legacy-paged", repo).unwrap();
                append_session_turn("legacy-paged", TurnRole::User, "new").unwrap();
                drop(lease);
                assert!(matches!(
                    read_repository_history_page("legacy-paged", repo, None).unwrap(),
                    HistoryPage::Page(turns, Some(_)) if turns.len() == 16 && turns[0].content == "old 0"
                ));
            }
            "history-upgrade-read" => {
                let repo = "aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa";
                let HistoryPage::Page(_, Some(cursor)) =
                    read_repository_history_page("legacy-paged", repo, None).unwrap()
                else {
                    panic!("first page missing");
                };
                assert!(matches!(
                    read_repository_history_page("legacy-paged", repo, Some(&cursor)).unwrap(),
                    HistoryPage::Page(turns, None) if turns.len() == 1 && turns[0].content == "new"
                ));
            }
            "binding-write" => {
                let lease = bind_chat("bound", "aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa").unwrap();
                append_session_turn("bound", TurnRole::User, "original").unwrap();
                drop(lease);
                set_model_selection(
                    "preselected",
                    ModelSelection {
                        provider: "ollama".into(),
                        model: "chosen".into(),
                    },
                )
                .unwrap();
            }
            "binding-read" => {
                let a = "aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa";
                let b = "bbbbbbbb-bbbb-4bbb-8bbb-bbbbbbbbbbbb";
                assert!(matches!(
                    bind_chat("bound", b),
                    Err(ChatBindingError::Conflict)
                ));
                let lease = bind_chat("bound", a).unwrap();
                assert_eq!(get_session_turns("bound").unwrap()[0].content, "original");
                drop(lease);
                let lease = bind_chat("preselected", a).unwrap();
                assert_eq!(
                    get_model_selection("preselected").unwrap().unwrap().model,
                    "chosen"
                );
                drop(lease);
                for id in ["legacy-empty", "legacy-source", "legacy-turn"] {
                    assert!(matches!(bind_chat(id, a), Err(ChatBindingError::Legacy)));
                }
                set_model_selection(
                    "legacy-empty",
                    ModelSelection {
                        provider: "ollama".into(),
                        model: "chosen".into(),
                    },
                )
                .unwrap();
                assert!(matches!(
                    bind_chat("legacy-empty", a),
                    Err(ChatBindingError::Legacy)
                ));
                assert_eq!(get_session_turns("legacy-turn").unwrap()[0].content, "old");
            }
            "binding-fault" => {
                crate::test_support::break_storage(&data.join("sessions"));
                assert!(matches!(
                    bind_chat("new", "aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa"),
                    Err(ChatBindingError::Storage(_))
                ));
                assert!(matches!(
                    bind_chat("new", "bbbbbbbb-bbbb-4bbb-8bbb-bbbbbbbbbbbb"),
                    Err(ChatBindingError::Storage(_))
                ));
            }
            "write" => {
                append_session_turn("../../outside", TurnRole::User, "persisted").unwrap();
                set_model_selection(
                    "../../outside",
                    ModelSelection {
                        provider: "ollama".into(),
                        model: "chosen-model".into(),
                    },
                )
                .unwrap();
                set_session_source(
                    "../../outside",
                    Some(Source {
                        repository_id: "aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa".into(),
                        kind: SourceKind::Role,
                        id: "bbbbbbbb-bbbb-4bbb-8bbb-bbbbbbbbbbbb".into(),
                        title: "role".into(),
                    }),
                )
                .unwrap();
                set_pending_role_process("../../outside", true).unwrap();
                let workers: Vec<_> = (0..8)
                    .map(|i| {
                        std::thread::spawn(move || {
                            append_session_turn(&format!("thread-{i}"), TurnRole::User, "thread")
                                .unwrap();
                        })
                    })
                    .collect();
                for worker in workers {
                    worker.join().unwrap();
                }
                assert_eq!(
                    crate::session_disk::Disk::open(&data).err().as_deref(),
                    Some("session store is already in use or cannot be locked")
                );
            }
            "read" => {
                assert_eq!(
                    get_model_selection("../../outside").unwrap(),
                    Some(ModelSelection {
                        provider: "ollama".into(),
                        model: "chosen-model".into(),
                    })
                );
                assert_eq!(get_model_selection("another").unwrap(), None);
                assert_eq!(
                    get_session_turns("../../outside").unwrap()[0].content,
                    "persisted"
                );
                assert!(get_session_turns("another").unwrap().is_empty());
                assert!(pending_role_process("../../outside").unwrap());
                assert_eq!(
                    get_session_source("../../outside", "aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa")
                        .unwrap()
                        .unwrap()
                        .title,
                    "role"
                );
                assert!(
                    get_session_source("../../outside", "repo-b")
                        .unwrap()
                        .is_none()
                );
                assert!(!pending_role_process("../../outside").unwrap());
                for i in 0..8 {
                    assert_eq!(get_session_turns(&format!("thread-{i}")).unwrap().len(), 1);
                }
            }
            "fault" => {
                append_session_turn("project-fault", TurnRole::User, "synthetic").unwrap();
                let generation = read_project("project-fault").unwrap().unwrap().0;
                crate::test_support::break_storage(&data.join("sessions"));
                assert!(
                    bind_project(
                        "project-fault",
                        generation,
                        &uuid::Uuid::new_v4().to_string()
                    )
                    .is_err()
                );
                assert!(read_project("project-fault").is_err());
                assert!(
                    set_model_selection(
                        "x",
                        ModelSelection {
                            provider: "ollama".into(),
                            model: "model".into(),
                        }
                    )
                    .is_err()
                );
                assert!(get_session_turns("x").is_err());
            }
            "write-expired" => {
                append_session_turn("expired", TurnRole::User, "old").unwrap();
                let generation = read_project("expired").unwrap().unwrap().0;
                assert_eq!(
                    bind_project(
                        "expired",
                        generation,
                        "aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa"
                    )
                    .unwrap(),
                    BindProject::Bound
                );
                let mut guard = sessions();
                guard.map.get_mut("expired").unwrap().updated_at =
                    SystemTime::now() - SESSION_TTL - Duration::from_secs(1);
                guard
                    .disk
                    .as_ref()
                    .unwrap()
                    .save(
                        vec![],
                        Some(("expired".into(), guard.map["expired"].clone())),
                    )
                    .unwrap();
            }
            "read-expired" => {
                assert!(read_project("expired").unwrap().is_none());
                assert!(get_session_turns("expired").unwrap().is_empty());
            }
            "write-non-uuid-source" => {
                set_session_source(
                    "non-uuid",
                    Some(Source {
                        repository_id: "repo-legacy".into(),
                        kind: SourceKind::Process,
                        id: "process-legacy".into(),
                        title: "Process".into(),
                    }),
                )
                .unwrap();
                set_pending_role_process("non-uuid", true).unwrap();
            }
            "read-non-uuid-source" => {
                assert_eq!(
                    get_session_source("non-uuid", "repo-legacy").unwrap(),
                    Some(Source {
                        repository_id: "repo-legacy".into(),
                        kind: SourceKind::Process,
                        id: "process-legacy".into(),
                        title: "Process".into(),
                    })
                );
                assert!(pending_role_process("non-uuid").unwrap());
            }
            "read-legacy" => {
                assert_eq!(get_model_selection("legacy").unwrap(), None);
                assert_eq!(read_project("legacy").unwrap().unwrap().1, None);
                assert_eq!(get_session_turns("legacy").unwrap()[0].content, "old");
                set_model_selection(
                    "legacy",
                    ModelSelection {
                        provider: "ollama".into(),
                        model: "new".into(),
                    },
                )
                .unwrap();
                assert_eq!(get_session_turns("legacy").unwrap()[0].content, "old");
            }
            "write-default" => {
                let selected = model_selection_or_default(
                    "default-session",
                    ModelSelection {
                        provider: "ollama".into(),
                        model: "original".into(),
                    },
                )
                .unwrap();
                assert_eq!(selected.model, "original");
            }
            "read-default" => {
                let selected = model_selection_or_default(
                    "default-session",
                    ModelSelection {
                        provider: "ollama".into(),
                        model: "changed".into(),
                    },
                )
                .unwrap();
                assert_eq!(selected.model, "original");
            }
            _ => panic!("unknown test mode"),
        }
    }

    #[test]
    fn paged_history_survives_restart() {
        let root = root();
        child(&root, "history-write");
        let data = root.join("Data");
        let path = data.join("sessions/sessions.json");
        let before = fs::read(&path).unwrap();
        let stale = data
            .join("sessions")
            .join(format!(".{}.new", uuid::Uuid::new_v4()));
        crate::platform::private_fs::create_new_private(&stale).unwrap();
        child(&root, "history-disable");
        assert!(enable_persistence_disabled_for_test(&data));
        assert_eq!(fs::read(&path).unwrap(), before);
        assert!(stale.exists());
        child(&root, "history-read");
        assert!(!stale.exists());
        fs::remove_dir_all(root).unwrap();
    }

    fn enable_persistence_disabled_for_test(data: &std::path::Path) -> bool {
        crate::session_disk::Disk::open_mode(data, false)
            .err()
            .is_some_and(|error| error.contains("extended session history exists"))
    }

    #[test]
    fn default_persistent_history_keeps_only_sixteen_across_restart() {
        let root = root();
        child(&root, "default-history-write");
        let snapshot = fs::read_to_string(root.join("Data/sessions/sessions.json")).unwrap();
        assert!(!snapshot.contains("extended_history"));
        assert!(!snapshot.contains("archived_turns"));
        child(&root, "default-history-read");
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn disabled_retention_rejects_marker_even_when_empty_or_expired_and_unmarked_archives() {
        let root = root();
        let data = root.join("Data");
        let path = data.join("sessions/sessions.json");
        for marker in [true, false] {
            let (disk, _) = crate::session_disk::Disk::open_mode(&data, marker).unwrap();
            let mut record = SessionRecord::new();
            record.updated_at = SystemTime::now() - SESSION_TTL - Duration::from_secs(1);
            if !marker {
                for _ in 0..16 {
                    record.turns.push(ChatTurn {
                        created_at: None,
                        stats: None,
                        role: TurnRole::User,
                        content: "synthetic".into(),
                    });
                }
                record.archived_turns.push(ChatTurn {
                    created_at: None,
                    stats: None,
                    role: TurnRole::User,
                    content: "older".into(),
                });
            }
            disk.save(&HashMap::from([("session".into(), record)]))
                .unwrap();
            drop(disk);
            let before = fs::read(&path).unwrap();
            assert!(enable_persistence_disabled_for_test(&data));
            assert_eq!(fs::read(&path).unwrap(), before);
            fs::remove_file(&path).unwrap();
        }
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn extended_quota_and_concurrency() {
        let root = root();
        child(&root, "history-capacity");
        child(&root, "history-concurrency");
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn legacy_snapshot_extends_without_discarding_turns() {
        let root = root();
        let data = root.join("Data");
        let (disk, _) = crate::session_disk::Disk::open(&data).unwrap();
        let mut record = SessionRecord::new();
        record.repository_id = Some("aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa".into());
        record.repository_unbound = false;
        for i in 0..16 {
            record.turns.push(ChatTurn {
                created_at: None,
                stats: None,
                role: TurnRole::User,
                content: format!("old {i}"),
            });
        }
        disk.save(&HashMap::from([("legacy-paged".into(), record)]))
            .unwrap();
        drop(disk);
        assert!(
            !fs::read_to_string(data.join("sessions/sessions.json"))
                .unwrap()
                .contains("archived_turns")
        );
        child(&root, "history-upgrade");
        child(&root, "history-upgrade-read");
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn repository_binding_and_unproven_legacy_survive_restart() {
        let root = root();
        let data = root.join("Data");
        let (disk, _) = crate::session_disk::Disk::open(&data).unwrap();
        let mut empty = SessionRecord::new();
        empty.repository_unbound = false;
        let mut source = empty.clone();
        source.source = Some(Source {
            repository_id: "aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa".into(),
            kind: SourceKind::Role,
            id: "role".into(),
            title: "Role".into(),
        });
        let mut turn = empty.clone();
        turn.turns.push(ChatTurn {
            created_at: None,
            stats: None,
            role: TurnRole::User,
            content: "old".into(),
        });
        disk.save(&HashMap::from([
            ("legacy-empty".into(), empty),
            ("legacy-source".into(), source),
            ("legacy-turn".into(), turn),
        ]))
        .unwrap();
        drop(disk);
        child(&root, "binding-write");
        child(&root, "binding-read");
        child(&root, "binding-read");
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn repository_binding_fails_closed_on_uncertain_disk_write() {
        let root = root();
        child(&root, "binding-fault");
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn default_model_survives_restart_and_configuration_change() {
        let root = root();
        child(&root, "write-default");
        child(&root, "read-default");
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn legacy_snapshot_without_selection_is_readable() {
        let root = root();
        let data = root.join("Data");
        let (disk, _) = crate::session_disk::Disk::open(&data).unwrap();
        let mut record = SessionRecord::new();
        record.turns.push(ChatTurn {
            created_at: None,
            stats: None,
            role: TurnRole::User,
            content: "old".into(),
        });
        disk.save(&HashMap::from([("legacy".into(), record)]))
            .unwrap();
        drop(disk);
        let snapshot = fs::read_to_string(data.join("sessions/sessions.json")).unwrap();
        assert!(!snapshot.contains("model_selection"));
        assert!(!snapshot.contains("project_id"));
        assert!(!snapshot.contains("archived_turns"));
        child(&root, "read-legacy");
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn invalid_archived_history_is_rejected_without_rewriting() {
        let root = root();
        let data = root.join("Data");
        let (disk, _) = crate::session_disk::Disk::open(&data).unwrap();
        let mut record = SessionRecord::new();
        record.archived_turns.push(ChatTurn {
            created_at: None,
            stats: None,
            role: TurnRole::User,
            content: "synthetic".into(),
        });
        disk.save(&HashMap::from([("session".into(), record)]))
            .unwrap();
        drop(disk);
        let path = data.join("sessions/sessions.json");
        let before = fs::read(&path).unwrap();
        assert_eq!(
            crate::session_disk::Disk::open(&data).err().as_deref(),
            Some("invalid session data")
        );
        assert_eq!(fs::read(path).unwrap(), before);
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn invalid_persisted_selection_is_rejected() {
        let root = root();
        let data = root.join("Data");
        for (provider, model) in [("unknown", "model"), ("ollama", ""), ("ollama", " model ")] {
            let (disk, _) = crate::session_disk::Disk::open(&data).unwrap();
            let mut record = SessionRecord::new();
            record.model_selection = Some(ModelSelection {
                provider: provider.into(),
                model: model.into(),
            });
            disk.save(&HashMap::from([("session".into(), record)]))
                .unwrap();
            drop(disk);
            assert_eq!(
                crate::session_disk::Disk::open(&data).err().as_deref(),
                Some("invalid session data")
            );
            fs::remove_file(data.join("sessions/sessions.json")).unwrap();
        }
        fs::remove_dir_all(root).unwrap();
    }

    /// A child process that lives until its standard input is closed.
    fn lingering_child() -> std::process::Child {
        use std::process::Stdio;
        Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "sessions::persistence_tests::lingering_child_process",
                "--nocapture",
            ])
            .env("JAINE_TEST_LINGERING_CHILD", "1")
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap()
    }

    fn finish(mut child: std::process::Child) -> bool {
        drop(child.stdin.take());
        child.wait().unwrap().success()
    }

    #[test]
    fn lingering_child_process() {
        if std::env::var_os("JAINE_TEST_LINGERING_CHILD").is_none() {
            return;
        }
        let mut sink = Vec::new();
        let _ = std::io::Read::read_to_end(&mut std::io::stdin(), &mut sink);
    }

    #[test]
    fn lock_release_is_not_delayed_by_a_child_process() {
        let root = root();
        let data = root.join("Data");
        let (disk, _) = crate::session_disk::Disk::open(&data).unwrap();
        disk.save(&HashMap::new()).unwrap();
        let child = lingering_child();
        let conflict = crate::session_disk::Disk::open(&data).err();
        drop(disk);
        let reopened = crate::session_disk::Disk::open(&data);
        let error = reopened.as_ref().err().cloned();
        drop(reopened);
        let first_child_ok = finish(child);

        assert_eq!(
            conflict.as_deref(),
            Some("session store is already in use or cannot be locked")
        );
        assert!(error.is_none(), "released lock remained held: {error:?}");
        assert!(first_child_ok);

        fs::write(data.join("sessions/sessions.json"), b"{broken").unwrap();
        let mut child = None;
        let invalid = crate::session_disk::Disk::open_with_lock_hook(&data, |_| {
            child = Some(lingering_child());
        })
        .err();
        let child = child.unwrap();
        let invalid_again = crate::session_disk::Disk::open(&data).err();
        fs::remove_file(data.join("sessions/sessions.json")).unwrap();
        let recovered = crate::session_disk::Disk::open(&data);
        let recovery_error = recovered.as_ref().err().cloned();
        drop(recovered);
        let second_child_ok = finish(child);
        fs::remove_dir_all(root).unwrap();
        assert_eq!(invalid.as_deref(), Some("invalid session data"));
        assert_eq!(invalid_again.as_deref(), Some("invalid session data"));
        assert!(
            recovery_error.is_none(),
            "error path retained lock: {recovery_error:?}"
        );
        assert!(second_child_ok);
    }

    #[test]
    fn invalid_persisted_project_ids_are_rejected() {
        let root = root();
        let data = root.join("Data");
        for id in ["not-a-uuid", "AAAAAAAA-AAAA-4AAA-8AAA-AAAAAAAAAAAA"] {
            let (disk, _) = crate::session_disk::Disk::open(&data).unwrap();
            let mut record = SessionRecord::new();
            record.project_id = Some(id.into());
            disk.save(&HashMap::from([("session".into(), record)]))
                .unwrap();
            drop(disk);
            assert!(crate::session_disk::Disk::open(&data).is_err());
            fs::remove_file(data.join("sessions/sessions.json")).unwrap();
        }
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn non_uuid_source_survives_process_restart() {
        let root = root();
        child(&root, "write-non-uuid-source");
        child(&root, "read-non-uuid-source");
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn empty_source_ids_are_rejected_on_reload() {
        let root = root();
        let data = root.join("Data");
        for (repository_id, id) in [("", "process"), ("repo", "")] {
            let (disk, _) = crate::session_disk::Disk::open(&data).unwrap();
            let mut record = SessionRecord::new();
            record.source = Some(Source {
                repository_id: repository_id.into(),
                kind: SourceKind::Process,
                id: id.into(),
                title: "Process".into(),
            });
            disk.save(&HashMap::from([("session".into(), record)]))
                .unwrap();
            drop(disk);
            assert!(crate::session_disk::Disk::open(&data).is_err());
            fs::remove_file(data.join("sessions/sessions.json")).unwrap();
        }
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn restart_isolation_concurrency_and_write_error() {
        let root = root();
        child(&root, "memory-write");
        child(&root, "memory-read");
        child(&root, "write");
        {
            let (disk, _) = crate::session_disk::Disk::open(&root.join("Data")).unwrap();
            child(&root, "locked");
            drop(disk);
        }
        child(&root, "read");
        let data = root.join("Data/sessions");
        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt;
            assert_eq!(fs::metadata(&data).unwrap().mode() & 0o777, 0o700);
            assert_eq!(
                fs::metadata(data.join("sessions.json")).unwrap().mode() & 0o777,
                0o600
            );
        }
        assert!(crate::platform::private_fs::existing_private_dir(&data).unwrap());
        assert!(crate::platform::private_fs::is_private_file(
            &fs::File::open(data.join("sessions.json")).unwrap()
        ));
        assert!(!root.join("outside").exists());
        child(&root, "write-expired");
        child(&root, "read-expired");
        child(&root, "fault");
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn rejects_corruption_symlinks_and_insecure_files() {
        let root = root();
        let data = root.join("Data");
        let (disk, _) = crate::session_disk::Disk::open(&data).unwrap();
        disk.save(&HashMap::new()).unwrap();
        drop(disk);
        let path = data.join("sessions/sessions.json");
        #[cfg(target_os = "macos")]
        {
            assert!(
                Command::new("chmod")
                    .args(["+a", "everyone allow read"])
                    .arg(&path)
                    .status()
                    .unwrap()
                    .success()
            );
            assert!(crate::session_disk::Disk::open(&data).is_err());
            assert!(
                Command::new("chmod")
                    .arg("-N")
                    .arg(&path)
                    .status()
                    .unwrap()
                    .success()
            );
        }
        fs::write(&path, b"{broken").unwrap();
        assert!(crate::session_disk::Disk::open(&data).is_err());
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&path, fs::Permissions::from_mode(0o644)).unwrap();
            assert!(crate::session_disk::Disk::open(&data).is_err());
        }
        #[cfg(windows)]
        {
            // Unrun: grants "Everyone" read access, which a private file must not have.
            let run = |args: &[&str]| {
                Command::new("icacls")
                    .arg(&path)
                    .args(args)
                    .status()
                    .unwrap()
                    .success()
            };
            assert!(run(&["/grant", "*S-1-1-0:(R)"]));
            assert!(crate::session_disk::Disk::open(&data).is_err());
            assert!(run(&["/remove", "*S-1-1-0"]));
        }
        fs::remove_file(&path).unwrap();
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(root.join("elsewhere"), &path).unwrap();
            assert!(crate::session_disk::Disk::open(&data).is_err());
            assert!(!root.join("elsewhere").exists());
        }
        #[cfg(windows)]
        if std::os::windows::fs::symlink_file(root.join("elsewhere"), &path).is_ok() {
            // Unrun: creating symbolic links needs a privilege that may be missing.
            assert!(crate::session_disk::Disk::open(&data).is_err());
            assert!(!root.join("elsewhere").exists());
        }
        fs::remove_dir_all(root).unwrap();
    }
}

#[test]
#[ignore = "local storage timings"]
fn measure_storage_session_write() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("target")
        .join(format!("storage-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&root).unwrap();
    // Use a standalone store to avoid changing other tests' global sessions.
    let (disk, _) = crate::session_disk::Disk::open(&root.join("Data")).unwrap();
    let writer = crate::session_disk::Writer::start(disk, &HashMap::new()).unwrap();
    let mut previous = 0;
    for size in [1, 16, 48] {
        for n in previous..size {
            let mut record = SessionRecord::new();
            record.source = Some(Source {
                repository_id: "r".into(),
                kind: SourceKind::Role,
                id: "s".into(),
                title: "x".repeat(1024 * 1024),
            });
            writer.save(vec![], Some((n.to_string(), record))).unwrap();
        }
        previous = size;
        crate::test_support::sample_storage(
            &format!("small session write alongside {size} MiB"),
            || {
                writer
                    .save(vec![], Some(("current".into(), SessionRecord::new())))
                    .unwrap();
            },
        );
    }
    drop(writer);
    std::fs::remove_dir_all(root).unwrap();
}
