#![allow(dead_code)]
use std::collections::HashMap;
use std::sync::{LazyLock, Mutex};
use std::time::{Duration, Instant};

#[derive(Debug, Clone, PartialEq)]
pub enum TurnRole {
    User,
    Assistant,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ChatTurn {
    pub role: TurnRole,
    pub content: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Source {
    pub repository_id: String,
    pub kind: SourceKind,
    pub id: String,
    pub title: String,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum SourceKind {
    Role,
    Process,
}

#[derive(Debug, Clone)]
struct SessionRecord {
    turns: Vec<ChatTurn>,
    source: Option<Source>,
    pending_role_process: bool,
    updated_at: Instant,
}

const MAX_TURNS: usize = 16;
const MAX_TURN_CHARS: usize = 6_000;
const SESSION_TTL: Duration = Duration::from_secs(60 * 60);

struct Sessions {
    map: HashMap<String, SessionRecord>,
}

static SESSIONS: LazyLock<Mutex<Sessions>> = LazyLock::new(|| {
    Mutex::new(Sessions {
        map: HashMap::new(),
    })
});

fn sessions() -> std::sync::MutexGuard<'static, Sessions> {
    SESSIONS.lock().expect("sessions mutex poisoned")
}

fn prune_expired(sessions: &mut Sessions, now: Instant) {
    sessions
        .map
        .retain(|_, rec| now.duration_since(rec.updated_at) <= SESSION_TTL);
}

fn trim_content(text: &str) -> String {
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
    format!("{}\n…[truncated]", &text[..end])
}

pub fn get_session_turns(session_id: &str) -> Vec<ChatTurn> {
    let mut guard = sessions();
    prune_expired(&mut guard, Instant::now());
    guard
        .map
        .get(session_id)
        .map(|r| r.turns.clone())
        .unwrap_or_default()
}

pub fn append_session_turn(session_id: &str, role: TurnRole, content: &str) {
    let mut guard = sessions();
    prune_expired(&mut guard, Instant::now());
    let rec = guard
        .map
        .entry(session_id.to_string())
        .or_insert_with(|| SessionRecord {
            turns: Vec::new(),
            source: None,
            pending_role_process: false,
            updated_at: Instant::now(),
        });
    rec.turns.push(ChatTurn {
        role,
        content: trim_content(content),
    });
    if rec.turns.len() > MAX_TURNS {
        let overflow = rec.turns.len() - MAX_TURNS;
        rec.turns.drain(0..overflow);
    }
    rec.updated_at = Instant::now();
}

pub fn get_session_source(session_id: &str, repository_id: &str) -> Option<Source> {
    let mut guard = sessions();
    prune_expired(&mut guard, Instant::now());
    let rec = guard.map.get_mut(session_id)?;
    if rec
        .source
        .as_ref()
        .is_some_and(|source| source.repository_id != repository_id)
    {
        rec.source = None;
        rec.pending_role_process = false;
    }
    rec.source.clone()
}

pub fn set_session_source(session_id: &str, source: Option<Source>) {
    let mut guard = sessions();
    prune_expired(&mut guard, Instant::now());
    let rec = guard
        .map
        .entry(session_id.to_string())
        .or_insert_with(|| SessionRecord {
            turns: Vec::new(),
            source: None,
            pending_role_process: false,
            updated_at: Instant::now(),
        });
    rec.source = source;
    rec.pending_role_process = false;
    rec.updated_at = Instant::now();
}

pub fn pending_role_process(session_id: &str) -> bool {
    let mut guard = sessions();
    prune_expired(&mut guard, Instant::now());
    guard
        .map
        .get(session_id)
        .is_some_and(|rec| rec.pending_role_process)
}

pub fn set_pending_role_process(session_id: &str, pending: bool) {
    let mut guard = sessions();
    prune_expired(&mut guard, Instant::now());
    if let Some(rec) = guard.map.get_mut(session_id) {
        rec.pending_role_process = pending;
        rec.updated_at = Instant::now();
    }
}

pub fn clear_session(session_id: &str) {
    sessions().map.remove(session_id);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn append_trims_to_max_turns() {
        let id = "test-append-trim";
        for i in 0..20 {
            append_session_turn(id, TurnRole::User, &format!("turn {i}"));
        }
        let turns = get_session_turns(id);
        assert_eq!(turns.len(), MAX_TURNS);
        assert_eq!(turns.first().unwrap().content, "turn 4");
        clear_session(id);
    }

    #[test]
    fn append_truncates_long_content() {
        let id = "test-truncate";
        let long = "x".repeat(MAX_TURN_CHARS + 100);
        append_session_turn(id, TurnRole::User, &long);
        let turns = get_session_turns(id);
        assert_eq!(turns.len(), 1);
        assert!(turns[0].content.ends_with("…[truncated]"));
        assert!(turns[0].content.chars().count() <= MAX_TURN_CHARS + 20);
        clear_session(id);
    }

    #[test]
    fn expired_sessions_are_pruned() {
        let id = "test-prune";
        append_session_turn(id, TurnRole::User, "hello");
        {
            let mut guard = sessions();
            if let Some(rec) = guard.map.get_mut(id) {
                rec.updated_at = Instant::now() - SESSION_TTL - Duration::from_secs(1);
            }
        }
        assert!(get_session_turns(id).is_empty());
    }

    #[test]
    fn expiry_boundary_matches_node() {
        let now = Instant::now();
        let record = |updated_at| SessionRecord {
            turns: Vec::new(),
            source: None,
            pending_role_process: false,
            updated_at,
        };
        let mut sessions = Sessions {
            map: HashMap::from([
                ("at-limit".into(), record(now - SESSION_TTL)),
                (
                    "expired".into(),
                    record(now - SESSION_TTL - Duration::from_millis(1)),
                ),
            ]),
        };
        prune_expired(&mut sessions, now);
        assert!(sessions.map.contains_key("at-limit"));
        assert!(!sessions.map.contains_key("expired"));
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
