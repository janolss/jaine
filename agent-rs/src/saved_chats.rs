//! Chats the user chose to keep in the simple web view. Each chat is a private
//! plain-text file holding the questions and answers, never tool results. Nothing
//! is kept until the user turns saving on.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{LazyLock, Mutex, MutexGuard};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

use crate::session_disk::{private_exists, read_private, replace_private};
use crate::sessions::{ChatTurn, TurnRole};

const MAX_CHATS: usize = 50;
const MAX_TURNS: usize = 256;
const MAX_FILE_BYTES: u64 = 16 * 1024 * 1024;
const MAX_TITLE_CHARS: usize = 80;
/// Exists while the user wants new chats to be kept.
const ENABLED_FILE: &str = "enabled";
const WITHHELD: &str = "[utelämnat: innehöll en nyckel]";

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
        }
    }

    /// Whether a text holding a key is replaced before it is added.
    fn add(&mut self, turn: &ChatTurn, holds_secret: &HoldsSecret) {
        let content = if holds_secret(&turn.content) {
            WITHHELD.to_owned()
        } else {
            turn.content.clone()
        };
        if self.title.is_empty() && turn.role == TurnRole::User {
            self.title = title_of(&content);
        }
        self.turns.push(ChatTurn {
            role: turn.role.clone(),
            content,
        });
        if self.turns.len() > MAX_TURNS {
            self.turns.remove(0);
        }
        self.updated = now();
    }
}

pub(crate) type HoldsSecret = Box<dyn Fn(&str) -> bool + Send>;

struct Tracked {
    path: PathBuf,
    chat: SavedChat,
    holds_secret: HoldsSecret,
}

/// The sessions whose turns are being saved. Its lock also covers every change
/// of the files, so a deleted chat cannot be written back by a running answer.
static TRACKED: LazyLock<Mutex<HashMap<String, Tracked>>> = LazyLock::new(Default::default);

fn tracked() -> MutexGuard<'static, HashMap<String, Tracked>> {
    TRACKED.lock().expect("saved chats lock poisoned")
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

/// Adds a turn to the saved chat of the session, if it has one.
pub(crate) fn record(session: &str, turn: &ChatTurn) {
    let mut tracked = tracked();
    let Some(entry) = tracked.get_mut(session) else {
        return;
    };
    let new = entry.chat.turns.is_empty();
    entry.chat.add(turn, &entry.holds_secret);
    if write(&entry.path, &entry.chat) && new {
        prune(entry.path.parent());
    }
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

/// Removes the least recently used chats above the limit.
fn prune(dir: Option<&Path>) {
    let Some(dir) = dir else { return };
    let mut chats: Vec<_> = files(dir)
        .into_iter()
        .filter_map(|path| Some((read(&path)?.updated, path)))
        .collect();
    chats.sort_by_key(|(updated, _)| std::cmp::Reverse(*updated));
    for (_, path) in chats.into_iter().skip(MAX_CHATS) {
        let _ = std::fs::remove_file(path);
    }
}

#[derive(Clone)]
pub(crate) struct Store {
    dir: PathBuf,
}

impl Store {
    pub(crate) fn new(data: &Path) -> Self {
        Self {
            dir: data.join("web-chats"),
        }
    }

    fn path(&self, id: &str) -> Option<PathBuf> {
        chat_id(id).then(|| self.dir.join(format!("{id}.json")))
    }

    pub(crate) fn enabled(&self) -> bool {
        private_exists(&self.dir.join(ENABLED_FILE))
    }

    /// Turning saving off also stops it for chats in progress. Saved chats stay.
    pub(crate) fn set_enabled(&self, enabled: bool) -> Result<(), String> {
        let mut tracked = tracked();
        let marker = self.dir.join(ENABLED_FILE);
        if enabled {
            crate::session_disk::private_dir(&self.dir)?;
            return replace_private(&marker, b"");
        }
        tracked.retain(|_, entry| entry.path.parent() != Some(&self.dir));
        match std::fs::remove_file(marker) {
            Err(error) if error.kind() != std::io::ErrorKind::NotFound => Err(error.to_string()),
            _ => Ok(()),
        }
    }

    /// Saved chats for one repository at one 2c8 address, newest first.
    pub(crate) fn list(&self, repository_id: &str, backend: &str) -> Vec<SavedChat> {
        let _tracked = tracked();
        let mut chats: Vec<_> = files(&self.dir)
            .iter()
            .filter_map(|path| read(path))
            .filter(|chat| chat.repository_id == repository_id && chat.backend == backend)
            .collect();
        chats.sort_by(|a, b| b.updated.cmp(&a.updated).then_with(|| a.id.cmp(&b.id)));
        chats
    }

    pub(crate) fn read(&self, id: &str) -> Option<SavedChat> {
        let _tracked = tracked();
        read(&self.path(id)?)
    }

    /// Saves the session's turns from now on, starting with the ones in `chat`
    /// and `earlier`. The chat is written once it has a turn. Another session
    /// saving to the same chat stops doing so.
    pub(crate) fn track(
        &self,
        session: &str,
        mut chat: SavedChat,
        earlier: &[ChatTurn],
        holds_secret: HoldsSecret,
    ) -> Result<(), String> {
        let mut tracked = tracked();
        if !self.enabled() {
            return Err("saving is turned off".into());
        }
        if tracked
            .get(session)
            .is_some_and(|entry| entry.path.parent() == Some(&self.dir))
        {
            return Ok(());
        }
        let path = self.path(&chat.id).ok_or("invalid chat ID")?;
        tracked.retain(|_, entry| entry.path != path);
        for turn in earlier {
            chat.add(turn, &holds_secret);
        }
        if !chat.turns.is_empty() {
            if !write(&path, &chat) {
                return Err("could not save the chat".into());
            }
            prune(Some(&self.dir));
        }
        tracked.insert(
            session.to_owned(),
            Tracked {
                path,
                chat,
                holds_secret,
            },
        );
        Ok(())
    }

    /// Whether a chat was removed.
    pub(crate) fn delete(&self, id: &str) -> Result<bool, String> {
        let mut tracked = tracked();
        let Some(path) = self.path(id) else {
            return Ok(false);
        };
        tracked.retain(|_, entry| entry.path != path);
        match std::fs::remove_file(path) {
            Ok(()) => Ok(true),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(false),
            Err(error) => Err(error.to_string()),
        }
    }

    /// Removes every saved chat, whatever repository or address it belongs to.
    pub(crate) fn delete_all(&self) -> Result<(), String> {
        let mut tracked = tracked();
        tracked.retain(|_, entry| entry.path.parent() != Some(&self.dir));
        let Ok(entries) = std::fs::read_dir(&self.dir) else {
            return Ok(());
        };
        for entry in entries {
            let path = entry.map_err(|error| error.to_string())?.path();
            // Also removes what an interrupted write left behind.
            if path
                .extension()
                .is_some_and(|extension| extension == "json" || extension == "new")
            {
                std::fs::remove_file(path).map_err(|error| error.to_string())?;
            }
        }
        Ok(())
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    fn directory(name: &str) -> PathBuf {
        let path = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("target")
            .join(format!("saved-chats-{name}-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&path).unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o700)).unwrap();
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
            role: TurnRole::User,
            content: content.into(),
        }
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
                .track(&session, chat("r", "b"), &[user("hej")], nothing_secret())
                .is_err()
        );
        record(&session, &user("hej"));
        assert!(!data.join("web-chats").exists());

        store.set_enabled(true).unwrap();
        assert!(store.enabled());
        let saved = chat("r", "b");
        let id = saved.id.clone();
        store.track(&session, saved, &[], nothing_secret()).unwrap();
        // A session without a question leaves no chat.
        assert!(store.list("r", "b").is_empty());
        record(&session, &user("\n  Visa roller  \nmer"));
        let listed = store.list("r", "b");
        assert_eq!(listed.len(), 1);
        assert_eq!(listed[0].title, "Visa roller");
        let file = data.join("web-chats").join(format!("{id}.json"));
        assert_eq!(
            std::fs::metadata(&file).unwrap().permissions().mode() & 0o777,
            0o600
        );

        store.set_enabled(false).unwrap();
        record(&session, &user("efter"));
        assert_eq!(store.read(&id).unwrap().turns.len(), 1);
        store.set_enabled(false).unwrap();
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
                &[user("nyckeln är HEMLIG"), user(&"å".repeat(200))],
                Box::new(|text| text.contains("HEMLIG")),
            )
            .unwrap();
        record(&session, &user("HEMLIG igen"));
        let saved = store.read(&id).unwrap();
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
                    &[user("x")],
                    nothing_secret(),
                )
                .unwrap();
        }
        assert_eq!(store.list("r", "b").len(), 1);

        // A newer session takes over the chat; the older one stops writing to it.
        let newer = uuid::Uuid::new_v4().to_string();
        store
            .track(&newer, store.read(&id).unwrap(), &[], nothing_secret())
            .unwrap();
        record(&session, &user("gammal"));
        record(&newer, &user("ny"));
        let turns = store.read(&id).unwrap().turns;
        assert_eq!(turns.len(), 4);
        assert_eq!(turns[3].content, "ny");

        assert!(store.delete(&id).unwrap());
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
    fn limits_drop_the_oldest_turns_and_chats_and_skip_damaged_files() {
        let data = directory("limits");
        let store = Store::new(&data);
        store.set_enabled(true).unwrap();
        let session = uuid::Uuid::new_v4().to_string();
        let long = chat("r", "b");
        let id = long.id.clone();
        let turns: Vec<_> = (0..MAX_TURNS + 2).map(|n| user(&n.to_string())).collect();
        store
            .track(&session, long, &turns, nothing_secret())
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
                    &[user("x")],
                    nothing_secret(),
                )
                .unwrap();
        }
        assert_eq!(store.list("r", "b").len(), MAX_CHATS);
        assert!(store.read(&id).is_none());

        // Damaged, renamed and readable-by-others files are ignored.
        let listed = store.list("r", "b");
        let path = |n: usize| dir.join(format!("{}.json", listed[n].id));
        std::fs::write(path(0), "{damaged").unwrap();
        std::fs::rename(path(1), dir.join(format!("{}.json", uuid::Uuid::new_v4()))).unwrap();
        std::fs::set_permissions(path(2), std::fs::Permissions::from_mode(0o644)).unwrap();
        assert_eq!(store.list("r", "b").len(), MAX_CHATS - 3);
        store.delete_all().unwrap();
        assert!(files(&dir).is_empty());
        std::fs::remove_dir_all(data).unwrap();
    }
}
