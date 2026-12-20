//! Chats the user chose to keep in the simple web view. Each chat is a private
//! plain-text file holding the questions and answers, never tool results. Nothing
//! is kept until the user turns saving on.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{LazyLock, Mutex, MutexGuard};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

use crate::session_disk::{private_exists, read_private, replace_private};
use crate::sessions::{ChatTurn, TurnRole, trim_content};

const MAX_CHATS: usize = 50;
const MAX_TURNS: usize = 256;
const MAX_FILE_BYTES: u64 = 16 * 1024 * 1024;
const MAX_TITLE_CHARS: usize = 80;
/// Exists while the user wants new chats to be kept.
const ENABLED_FILE: &str = "enabled";
const WITHHELD: &str = "[borttaget: innehöll en nyckel]";

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct SavedChat {
    pub(crate) version: u8,
    pub(crate) id: String,
    pub(crate) repository_id: String,
    /// The 2c8 address the chat was made against.
    pub(crate) backend: String,
    pub(crate) provider: String,
    pub(crate) model: String,
    pub(crate) title: String,
    /// Seconds since 1970.
    pub(crate) updated: u64,
    pub(crate) turns: Vec<ChatTurn>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) scope: Option<SavedChatScope>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct SavedChatScope {
    pub(crate) project_id: Option<String>,
    // Retained only to recognize old saved chats and restore them read-only.
    pub(crate) workflow_binding: Option<serde_json::Value>,
    pub(crate) model_writes_blocked: bool,
}

impl SavedChat {
    pub(crate) fn new(
        repository_id: String,
        backend: String,
        provider: String,
        model: String,
    ) -> Self {
        Self {
            version: 1,
            id: uuid::Uuid::new_v4().to_string(),
            repository_id,
            backend,
            provider,
            model,
            title: String::new(),
            updated: now(),
            turns: Vec::new(),
            scope: None,
        }
    }

    /// A text holding a key is replaced. It is checked before it is cut, since a
    /// cut could leave part of a key.
    fn add(&mut self, turn: &ChatTurn, holds_secret: &HoldsSecret) {
        let content = if holds_secret(&turn.content) {
            WITHHELD.to_owned()
        } else {
            trim_content(&turn.content)
        };
        if self.title.is_empty() && turn.role == TurnRole::User {
            self.title = title_of(&content);
        }
        self.turns.push(ChatTurn {
            content,
            ..turn.clone()
        });
        if self.turns.len() > MAX_TURNS {
            self.turns.remove(0);
        }
        self.updated = now();
    }
}

pub(crate) type HoldsSecret = Box<dyn Fn(&str) -> bool + Send>;

/// The saved chat of a session. The file is what is true once it is written, so a
/// chat removed meanwhile, also by another agent, is not written back.
struct Tracked {
    store: Store,
    path: PathBuf,
    model: String,
    /// The chat until it has been written for the first time.
    unwritten: Option<SavedChat>,
    holds_secret: HoldsSecret,
}

/// The sessions that have a saved chat. Its lock also covers every change of the
/// files, so a deleted chat cannot be written back by a running answer. Whoever
/// holds it may take the lock of the sessions, never the other way around.
static TRACKED: LazyLock<Mutex<HashMap<String, Tracked>>> = LazyLock::new(Default::default);

// The session lock can be taken inside TRACKED. Queue retirements instead
// of taking the locks in the opposite order during expiry or deletion.
static RETIRED: Mutex<Vec<String>> = Mutex::new(Vec::new());
pub(crate) fn forget(ids: &[String]) {
    if ids.is_empty() {
        return;
    }
    RETIRED.lock().unwrap().extend_from_slice(ids);
    if let Ok(mut map) = TRACKED.try_lock() {
        drain_retired(&mut map);
    }
}
fn drain_retired(map: &mut HashMap<String, Tracked>) {
    for id in RETIRED.lock().unwrap().drain(..) {
        map.remove(&id);
    }
}
fn tracked() -> MutexGuard<'static, HashMap<String, Tracked>> {
    let mut map = TRACKED.lock().expect("saved chats lock poisoned");
    drain_retired(&mut map);
    map
}

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

fn title_of(text: &str) -> String {
    let line = text
        .lines()
        .map(str::trim)
        .find(|line| !line.is_empty())
        .unwrap_or_default();
    match line.char_indices().nth(MAX_TITLE_CHARS) {
        Some((end, _)) => format!("{}…", &line[..end]),
        None => line.to_owned(),
    }
}

fn chat_id(id: &str) -> bool {
    uuid::Uuid::parse_str(id).is_ok_and(|parsed| parsed.to_string() == id)
}

/// Held while a session gets a turn, so that starting to save a session cannot
/// miss the turn or add it twice.
pub(crate) struct Recorder(MutexGuard<'static, HashMap<String, Tracked>>);

pub(crate) fn recorder() -> Recorder {
    Recorder(tracked())
}

impl Recorder {
    /// Adds the turn to the saved chat of the session, if saving is on for it.
    pub(crate) fn record(mut self, session: &str, turn: &ChatTurn) {
        drain_retired(&mut self.0);
        let Some(entry) = self.0.get_mut(session) else {
            return;
        };
        if !entry.path.parent().is_some_and(saving_in) {
            return;
        }
        let first = entry.unwritten.is_some();
        let Some(mut chat) = entry.unwritten.take().or_else(|| read(&entry.path)) else {
            self.0.remove(session);
            return;
        };
        chat.model.clone_from(&entry.model);
        chat.add(turn, &entry.holds_secret);
        if !write(&entry.path, &chat) {
            entry.unwritten = first.then_some(chat);
        } else if first {
            let store = entry.store.clone();
            store.prune(&mut self.0, &chat.id);
        }
    }
}

fn saving_in(dir: &Path) -> bool {
    private_exists(&dir.join(ENABLED_FILE))
}

/// A failure only costs the saved copy, so the chat goes on.
fn write(path: &Path, chat: &SavedChat) -> bool {
    serde_json::to_vec(chat)
        .map_err(|error| error.to_string())
        .and_then(|bytes| replace_private(path, &bytes))
        .inspect_err(
            |error| tracing::warn!(%error, path = %path.display(), "could not save the chat"),
        )
        .is_ok()
}

/// A missing, unreadable or damaged file is not offered as a chat.
fn read(path: &Path) -> Option<SavedChat> {
    let bytes = read_private(path, MAX_FILE_BYTES)?;
    let chat: SavedChat = serde_json::from_slice(&bytes).ok()?;
    let named = path.file_stem().and_then(|name| name.to_str()) == Some(chat.id.as_str());
    (chat.version == 1 && named && chat_id(&chat.id)).then_some(chat)
}

fn files(dir: &Path) -> Vec<PathBuf> {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    entries
        .filter_map(|entry| Some(entry.ok()?.path()))
        .filter(|path| {
            path.extension()
                .is_some_and(|extension| extension == "json")
                && path
                    .file_stem()
                    .and_then(|name| name.to_str())
                    .is_some_and(chat_id)
        })
        .collect()
}

/// Removes a chat and what interrupted writes of it left behind. Whether the
/// chat was there.
fn remove(path: &Path) -> Result<bool, String> {
    let removed = match std::fs::remove_file(path) {
        Ok(()) => true,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => false,
        Err(error) => return Err(error.to_string()),
    };
    let (Some(dir), Some(id)) = (path.parent(), path.file_stem().and_then(|id| id.to_str())) else {
        return Ok(removed);
    };
    for entry in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let left = entry.path();
        let name = left.file_name().and_then(|name| name.to_str());
        if name.is_some_and(|name| name.starts_with(id) && name.ends_with(".new"))
            && let Err(error) = std::fs::remove_file(&left)
        {
            tracing::warn!(%error, path = %left.display(), "could not remove a temporary chat file");
        }
    }
    Ok(removed)
}

#[derive(Clone)]
pub(crate) struct Summary {
    pub id: String,
    pub title: String,
    pub model: String,
    pub provider: String,
    pub updated: u64,
    pub turns: usize,
    repository_id: String,
    backend: String,
}
struct Cached {
    modified: SystemTime,
    length: u64,
    summary: Summary,
}
type Index = HashMap<PathBuf, Cached>;

#[derive(Clone)]
pub(crate) struct Store {
    dir: PathBuf,
    index: std::sync::Arc<Mutex<Index>>,
}

impl Store {
    pub(crate) fn new(data: &Path) -> Self {
        Self {
            dir: data.join("web-chats"),
            index: Default::default(),
        }
    }

    fn path(&self, id: &str) -> Option<PathBuf> {
        chat_id(id).then(|| self.dir.join(format!("{id}.json")))
    }

    pub(crate) fn enabled(&self) -> bool {
        saving_in(&self.dir)
    }

    /// Turned off, chats in progress get no more turns. They keep their saved
    /// chat, so turning saving on again continues it. Saved chats stay.
    pub(crate) fn set_enabled(&self, enabled: bool) -> Result<(), String> {
        let _tracked = tracked();
        let marker = self.dir.join(ENABLED_FILE);
        if enabled {
            crate::session_disk::private_dir(&self.dir)?;
            return replace_private(&marker, b"");
        }
        match std::fs::remove_file(marker) {
            Err(error) if error.kind() != std::io::ErrorKind::NotFound => Err(error.to_string()),
            _ => Ok(()),
        }
    }

    /// Rebuild on demand from private files. Recheck permissions even on hits.
    /// Writers replace files atomically, so listing can use its own lock.
    fn summary(index: &mut Index, path: &Path) -> Option<Summary> {
        let file = crate::session_disk::open_private(path, false).ok()?;
        let meta = file.metadata().ok()?;
        let modified = meta.modified().ok()?;
        let length = meta.len();
        if let Some(hit) = index.get(path)
            && hit.modified == modified
            && hit.length == length
        {
            return Some(hit.summary.clone());
        }
        let chat = read(path)?;
        let summary = Summary {
            id: chat.id,
            title: chat.title,
            model: chat.model,
            provider: chat.provider,
            updated: chat.updated,
            turns: chat.turns.len(),
            repository_id: chat.repository_id,
            backend: chat.backend,
        };
        if index.len() < MAX_CHATS || index.contains_key(path) {
            index.insert(
                path.to_owned(),
                Cached {
                    modified,
                    length,
                    summary: summary.clone(),
                },
            );
        }
        Some(summary)
    }

    /// Prefer the just-written chat when several timestamps share a second.
    fn prune(&self, tracked: &mut HashMap<String, Tracked>, current: &str) {
        let paths = files(&self.dir);
        if paths.len() <= MAX_CHATS {
            return;
        }
        let mut index = self.index.lock().expect("chat index poisoned");
        let mut chats: Vec<_> = paths
            .into_iter()
            .filter_map(|path| {
                let summary = Self::summary(&mut index, &path)?;
                Some((summary.id == current, summary.updated, path))
            })
            .collect();
        chats.sort_unstable_by(|a, b| b.cmp(a));
        for (_, _, path) in chats.into_iter().skip(MAX_CHATS) {
            if remove(&path).is_ok() {
                index.remove(&path);
                tracked.retain(|_, entry| entry.path != path);
            }
        }
    }

    pub(crate) fn list(&self, repository_id: &str, backend: &str) -> Vec<Summary> {
        let paths = files(&self.dir);
        let mut index = self.index.lock().expect("chat index poisoned");
        index.retain(|path, _| paths.contains(path));
        let mut chats: Vec<_> = paths
            .iter()
            .filter_map(|path| Self::summary(&mut index, path))
            .filter(|chat| chat.repository_id == repository_id && chat.backend == backend)
            .collect();
        chats.sort_by(|a, b| b.updated.cmp(&a.updated).then_with(|| a.id.cmp(&b.id)));
        chats
    }

    pub(crate) fn read(&self, id: &str) -> Option<SavedChat> {
        let _tracked = tracked();
        read(&self.path(id)?)
    }

    /// Saves the session's turns from now on, starting with `chat` and the turns
    /// `earlier` returns. The chat is written once it has a turn. A session that
    /// still has a saved chat keeps it. Returns the chat's ID.
    pub(crate) fn track(
        &self,
        session: &str,
        mut chat: SavedChat,
        earlier: impl FnOnce() -> Vec<ChatTurn>,
        holds_secret: HoldsSecret,
    ) -> Result<String, String> {
        let mut tracked = tracked();
        if !self.enabled() {
            return Err("saving is turned off".into());
        }
        if let Some(entry) = tracked.get(session)
            && entry.path.parent() == Some(&self.dir)
        {
            let current = entry.unwritten.clone().or_else(|| read(&entry.path));
            if let Some(current) = current {
                return Ok(current.id);
            }
        }
        let path = self.path(&chat.id).ok_or("invalid chat ID")?;
        for turn in earlier() {
            chat.add(&turn, &holds_secret);
        }
        let unwritten = chat.turns.is_empty();
        if !unwritten {
            if !write(&path, &chat) {
                return Err("could not save the chat".into());
            }
            self.prune(&mut tracked, &chat.id);
        }
        let id = chat.id.clone();
        drain_retired(&mut tracked);
        tracked.insert(
            session.to_owned(),
            Tracked {
                store: self.clone(),
                path,
                model: chat.model.clone(),
                unwritten: unwritten.then_some(chat),
                holds_secret,
            },
        );
        Ok(id)
    }

    /// Continues a saved chat in a new session, as it is on disk now. Another
    /// session of the same chat stops saving to it. With saving on it counts as
    /// used, so it is not the next one removed. `None` if it is gone.
    pub(crate) fn resume(
        &self,
        session: &str,
        id: &str,
        model: &str,
        holds_secret: HoldsSecret,
    ) -> Option<SavedChat> {
        let mut tracked = tracked();
        let path = self.path(id)?;
        let mut chat = read(&path)?;
        chat.model = model.to_owned();
        if self.enabled() {
            chat.updated = now();
            write(&path, &chat);
        }
        tracked.retain(|_, entry| entry.path != path);
        drain_retired(&mut tracked);
        tracked.insert(
            session.to_owned(),
            Tracked {
                store: self.clone(),
                path,
                model: model.to_owned(),
                unwritten: None,
                holds_secret,
            },
        );
        Some(chat)
    }

    /// Whether a chat was removed.
    pub(crate) fn delete(&self, id: &str) -> Result<bool, String> {
        let mut tracked = tracked();
        let Some(path) = self.path(id) else {
            return Ok(false);
        };
        let removed = remove(&path)?;
        self.index.lock().unwrap().remove(&path);
        tracked.retain(|_, entry| entry.path != path);
        Ok(removed)
    }

    /// Removes every saved chat, whatever repository or address it belongs to.
    pub(crate) fn delete_all(&self) -> Result<(), String> {
        let mut tracked = tracked();
        let entries = match std::fs::read_dir(&self.dir) {
            Ok(entries) => Some(entries),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
            Err(error) => return Err(error.to_string()),
        };
        for entry in entries.into_iter().flatten() {
            let path = entry.map_err(|error| error.to_string())?.path();
            // Also removes what an interrupted write left behind.
            if path
                .extension()
                .is_some_and(|extension| extension == "json" || extension == "new")
            {
                std::fs::remove_file(path).map_err(|error| error.to_string())?;
            }
        }
        self.index.lock().unwrap().clear();
        // Also chats not written yet. A chat that could not be removed goes on.
        tracked.retain(|_, entry| entry.path.parent() != Some(&self.dir));
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Runs `icacls` on a path. Used only by the Windows variants of the tests.
    #[cfg(windows)]
    fn icacls(path: &Path, args: &[&str]) {
        let status = std::process::Command::new("icacls")
            .arg(path)
            .args(args)
            .status()
            .unwrap();
        assert!(status.success());
    }

    /// Calls `action` for the directory and for each file in it.
    #[cfg(windows)]
    fn for_each_entry(dir: &Path, action: impl Fn(&Path)) {
        action(dir);
        for entry in std::fs::read_dir(dir).unwrap() {
            action(&entry.unwrap().path());
        }
    }

    fn directory(name: &str) -> PathBuf {
        let path = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("target")
            .join(format!("saved-chats-{name}-{}", uuid::Uuid::new_v4()));
        crate::platform::private_fs::private_dir(&path).unwrap();
        path
    }

    fn chat(repository: &str, backend: &str) -> SavedChat {
        SavedChat::new(
            repository.into(),
            backend.into(),
            "ollama".into(),
            "model".into(),
        )
    }

    fn user(content: &str) -> ChatTurn {
        ChatTurn {
            created_at: None,
            stats: None,
            role: TurnRole::User,
            content: content.into(),
        }
    }

    fn record(session: &str, turn: &ChatTurn) {
        recorder().record(session, turn);
    }

    fn nothing_secret() -> HoldsSecret {
        Box::new(|_| false)
    }

    #[test]
    fn nothing_is_saved_until_saving_is_on_and_off_stops_it() {
        let data = directory("opt-in");
        let store = Store::new(&data);
        let session = uuid::Uuid::new_v4().to_string();
        assert!(!store.enabled());
        assert!(
            store
                .track(
                    &session,
                    chat("r", "b"),
                    || vec![user("hej")],
                    nothing_secret()
                )
                .is_err()
        );
        record(&session, &user("hej"));
        assert!(!data.join("web-chats").exists());

        store.set_enabled(true).unwrap();
        assert!(store.enabled());
        let saved = chat("r", "b");
        let id = saved.id.clone();
        store
            .track(&session, saved, Vec::new, nothing_secret())
            .unwrap();
        // A session without a question leaves no chat.
        assert!(store.list("r", "b").is_empty());
        record(&session, &user("\n  Visa roller  \nmer"));
        let listed = store.list("r", "b");
        assert_eq!(listed.len(), 1);
        assert_eq!(listed[0].title, "Visa roller");
        let file = data.join("web-chats").join(format!("{id}.json"));
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(
                std::fs::metadata(&file).unwrap().permissions().mode() & 0o777,
                0o600
            );
        }
        assert!(crate::platform::private_fs::is_private_file(
            &std::fs::File::open(&file).unwrap()
        ));

        store.set_enabled(false).unwrap();
        record(&session, &user("under tiden"));
        assert_eq!(store.read(&id).unwrap().turns.len(), 1);
        store.set_enabled(false).unwrap();

        // Turned on again, the session continues its chat instead of copying it.
        store.set_enabled(true).unwrap();
        let again = store
            .track(
                &session,
                chat("r", "b"),
                || panic!("the session already has a chat"),
                nothing_secret(),
            )
            .unwrap();
        assert_eq!(again, id);
        record(&session, &user("efter"));
        assert_eq!(store.read(&id).unwrap().turns.len(), 2);
        assert_eq!(store.list("r", "b").len(), 1);
        std::fs::remove_dir_all(data).unwrap();
    }

    #[test]
    fn chats_are_kept_apart_withhold_keys_and_can_be_deleted() {
        let data = directory("delete");
        let store = Store::new(&data);
        store.set_enabled(true).unwrap();
        let first = chat("r", "b");
        let id = first.id.clone();
        let session = uuid::Uuid::new_v4().to_string();
        store
            .track(
                &session,
                first,
                || vec![user("nyckeln är HEMLIG"), user(&"å".repeat(200))],
                Box::new(|text| text.contains("HEMLIG")),
            )
            .unwrap();
        record(&session, &user("HEMLIG igen"));
        // A key that a cut would split is found before the cut.
        record(&session, &user(&format!("{}HEMLIG", "a".repeat(5_997))));
        let saved = store.read(&id).unwrap();
        assert_eq!(saved.turns[3].content, WITHHELD);
        assert_eq!(saved.turns[0].content, WITHHELD);
        assert_eq!(saved.turns[2].content, WITHHELD);
        assert_eq!(saved.title, WITHHELD);
        assert!(
            !std::fs::read_to_string(data.join("web-chats").join(format!("{id}.json")))
                .unwrap()
                .contains("HEMLIG")
        );

        for (repository, backend) in [("other", "b"), ("r", "other")] {
            store
                .track(
                    &uuid::Uuid::new_v4().to_string(),
                    chat(repository, backend),
                    || vec![user("x")],
                    nothing_secret(),
                )
                .unwrap();
        }
        assert_eq!(store.list("r", "b").len(), 1);

        // A newer session takes over the chat; the older one stops writing to it.
        let newer = uuid::Uuid::new_v4().to_string();
        let resumed = store
            .resume(&newer, &id, "another-model", nothing_secret())
            .unwrap();
        assert_eq!(resumed.turns.len(), 4);
        record(&session, &user("gammal"));
        record(&newer, &user("ny"));
        let saved = store.read(&id).unwrap();
        assert_eq!(saved.model, "another-model");
        assert_eq!(saved.turns.len(), 5);
        assert_eq!(saved.turns[4].content, "ny");

        let left = data
            .join("web-chats")
            .join(format!("{id}.{}.new", uuid::Uuid::new_v4()));
        std::fs::write(&left, "interrupted").unwrap();
        assert!(store.delete(&id).unwrap());
        assert!(!left.exists());
        assert!(
            store
                .resume(&newer, &id, "model", nothing_secret())
                .is_none()
        );
        assert!(!store.delete(&id).unwrap());
        assert!(!store.delete("../enabled").unwrap());
        record(&newer, &user("kommer inte tillbaka"));
        assert!(store.read(&id).is_none());
        store.delete_all().unwrap();
        assert!(store.list("other", "b").is_empty());
        assert!(store.enabled());
        std::fs::remove_dir_all(data).unwrap();
    }

    #[test]
    fn chat_measurements_survive_reopening_and_old_turns_are_still_readable() {
        let data = directory("metrics");
        let store = Store::new(&data);
        store.set_enabled(true).unwrap();
        let session = uuid::Uuid::new_v4().to_string();
        let saved = chat("r", "b");
        let id = saved.id.clone();
        let old: ChatTurn = serde_json::from_str(r#"{"role":"User","content":"Hej"}"#).unwrap();
        assert_eq!(old.created_at, None);
        let answer = ChatTurn {
            role: TurnRole::Assistant,
            content: "Hej!".into(),
            created_at: Some(123),
            stats: Some(Default::default()),
        };
        let turns = vec![old, answer];
        store
            .track(&session, saved, || turns.clone(), nothing_secret())
            .unwrap();
        assert_eq!(Store::new(&data).read(&id).unwrap().turns, turns);
        std::fs::remove_dir_all(data).unwrap();
    }

    #[test]
    fn a_removed_chat_stays_removed_and_a_failed_removal_keeps_saving() {
        // A read-only directory does not stop root, so the failure cannot be provoked.
        #[cfg(unix)]
        if unsafe { libc::geteuid() } == 0 {
            return;
        }
        let data = directory("removed");
        let store = Store::new(&data);
        store.set_enabled(true).unwrap();
        let session = uuid::Uuid::new_v4().to_string();
        let first = chat("r", "b");
        let id = first.id.clone();
        store
            .track(&session, first, || vec![user("ett")], nothing_secret())
            .unwrap();
        let dir = data.join("web-chats");

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o500)).unwrap();
        }
        // Denies deleting the directory's files. The files have their own protected ACLs, so each
        // one gets the entry (deleting needs DELETE on the file or DELETE_CHILD on the directory).
        #[cfg(windows)]
        for_each_entry(&dir, |path| icacls(path, &["/deny", "*S-1-1-0:(DE,DC)"]));
        assert!(store.delete(&id).is_err());
        assert!(store.delete_all().is_err());
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700)).unwrap();
        }
        #[cfg(windows)]
        for_each_entry(&dir, |path| icacls(path, &["/remove:d", "*S-1-1-0"]));
        record(&session, &user("två"));
        assert_eq!(store.read(&id).unwrap().turns.len(), 2);

        // Removed by another agent or by the limit.
        std::fs::remove_file(dir.join(format!("{id}.json"))).unwrap();
        record(&session, &user("tre"));
        assert!(store.read(&id).is_none());
        let again = store
            .track(
                &session,
                chat("r", "b"),
                || vec![user("fyra")],
                nothing_secret(),
            )
            .unwrap();
        assert_ne!(again, id);

        // An opened chat counts as used.
        let mut old = store.read(&again).unwrap();
        old.updated = 1;
        assert!(write(&dir.join(format!("{again}.json")), &old));
        store
            .resume(&session, &again, "model", nothing_secret())
            .unwrap();
        assert!(store.read(&again).unwrap().updated > 1);
        store.delete_all().unwrap();
        std::fs::remove_dir_all(data).unwrap();
    }

    #[test]
    fn retired_sessions_do_not_keep_saving() {
        let data = directory("retired");
        let store = Store::new(&data);
        store.set_enabled(true).unwrap();
        let session = uuid::Uuid::new_v4().to_string();
        crate::sessions::append_session_turn(&session, TurnRole::User, "first").unwrap();
        let id = store
            .track(
                &session,
                chat("r", "b"),
                || vec![user("first")],
                nothing_secret(),
            )
            .unwrap();
        crate::sessions::clear_session(&session).unwrap();
        assert!(!tracked().contains_key(&session));
        record(&session, &user("second"));
        assert_eq!(store.read(&id).unwrap().turns.len(), 1);
        store.delete_all().unwrap();
        std::fs::remove_dir_all(data).unwrap();
    }

    #[test]
    fn limits_drop_the_oldest_turns_and_chats_and_skip_damaged_files() {
        let data = directory("limits");
        let store = Store::new(&data);
        store.set_enabled(true).unwrap();
        let session = uuid::Uuid::new_v4().to_string();
        let long = chat("r", "b");
        let id = long.id.clone();
        let turns: Vec<_> = (0..MAX_TURNS + 2).map(|n| user(&n.to_string())).collect();
        store
            .track(&session, long, || turns, nothing_secret())
            .unwrap();
        let saved = store.read(&id).unwrap();
        assert_eq!(saved.turns.len(), MAX_TURNS);
        assert_eq!(saved.turns[0].content, "2");
        assert_eq!(saved.title, "0");

        // Older than everything saved below.
        let dir = data.join("web-chats");
        let mut old = saved;
        old.updated = 1;
        assert!(write(&dir.join(format!("{id}.json")), &old));
        for _ in 0..MAX_CHATS {
            store
                .track(
                    &uuid::Uuid::new_v4().to_string(),
                    chat("r", "b"),
                    || vec![user("x")],
                    nothing_secret(),
                )
                .unwrap();
        }
        assert_eq!(store.list("r", "b").len(), MAX_CHATS);
        assert!(store.read(&id).is_none());
        assert!(
            tracked()
                .values()
                .filter(|entry| entry.path.parent() == Some(&dir))
                .count()
                <= MAX_CHATS
        );

        // Damaged, renamed and readable-by-others files are ignored.
        let listed = store.list("r", "b");
        let path = |n: usize| dir.join(format!("{}.json", listed[n].id));
        std::fs::write(path(0), "{damaged").unwrap();
        std::fs::rename(path(1), dir.join(format!("{}.json", uuid::Uuid::new_v4()))).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(path(2), std::fs::Permissions::from_mode(0o644)).unwrap();
        }
        // Unrun: gives "Everyone" read access.
        #[cfg(windows)]
        icacls(&path(2), &["/grant", "*S-1-1-0:(R)"]);
        assert_eq!(store.list("r", "b").len(), MAX_CHATS - 3);
        store.delete_all().unwrap();
        assert!(files(&dir).is_empty());
        std::fs::remove_dir_all(data).unwrap();
    }
    #[test]
    #[ignore = "local storage timings"]
    fn measure_storage_web_history() {
        let data = directory("timing");
        let store = Store::new(&data);
        store.set_enabled(true).unwrap();
        for n in 1..=500 {
            let session = uuid::Uuid::new_v4().to_string();
            store
                .track(
                    &session,
                    chat("r", "b"),
                    || vec![user("sample"); 256],
                    nothing_secret(),
                )
                .unwrap();
            if n == 1 || n == 50 || n == 500 {
                crate::test_support::sample_storage(
                    &format!("web history after {n} chats"),
                    || {
                        assert_eq!(store.list("r", "b").len(), n.min(MAX_CHATS));
                    },
                );
            }
        }
        assert_eq!(
            tracked()
                .values()
                .filter(|entry| entry.path.parent() == Some(&store.dir))
                .count(),
            MAX_CHATS
        );
        store.delete_all().unwrap();
        std::fs::remove_dir_all(data).unwrap();
    }
}
