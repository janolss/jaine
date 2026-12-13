//! Fingerprints of a model request, so that two attempts can be compared without
//! keeping any prompt text.
//!
//! Equal fingerprints show that the client sent the same input. The provider's
//! template can still render a different token prefix.

use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};

/// The most tool names one list in an overview holds.
const MAX_NAMES: usize = 10;
/// The most parts of each kind written to the diagnostics log.
const MAX_LOGGED_PARTS: usize = 200;

/// One message or tool: its role or name, its size and its SHA-256.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Part {
    pub label: String,
    pub bytes: usize,
    pub digest: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PromptFingerprint {
    /// What was measured, for example the body an adapter sends.
    pub representation: String,
    /// Everything but the messages and tools, such as the thinking setting.
    pub settings_digest: String,
    pub messages: Vec<Part>,
    pub tools: Vec<Part>,
}

fn sha256(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

fn part(label: &Value, value: &Value) -> Part {
    let bytes = value.to_string();
    Part {
        label: label.as_str().unwrap_or("?").chars().take(80).collect(),
        bytes: bytes.len(),
        digest: sha256(bytes.as_bytes()),
    }
}

impl PromptFingerprint {
    /// Reads a request with `messages` and `tools`. Each part is serialized as it
    /// is inside the request body.
    pub fn of(representation: &str, request: &Value) -> Self {
        let items = |key: &str| {
            request[key]
                .as_array()
                .map(Vec::as_slice)
                .unwrap_or_default()
        };
        let mut settings = request.clone();
        if let Some(settings) = settings.as_object_mut() {
            settings.remove("messages");
            settings.remove("tools");
        }
        Self {
            representation: representation.to_owned(),
            settings_digest: sha256(settings.to_string().as_bytes()),
            messages: items("messages")
                .iter()
                .map(|message| part(&message["role"], message))
                .collect(),
            tools: items("tools")
                .iter()
                .map(|tool| part(&tool["function"]["name"], tool))
                .collect(),
        }
    }

    /// The parts for the diagnostics log. A very long list keeps both ends.
    pub fn logged(&self) -> Value {
        let bounded = |parts: &[Part]| {
            let indexed: Vec<Value> = parts
                .iter()
                .enumerate()
                .filter(|(index, _)| {
                    *index < MAX_LOGGED_PARTS / 2 || *index + MAX_LOGGED_PARTS / 2 >= parts.len()
                })
                .map(|(index, part)| {
                    serde_json::json!({"index": index, "label": part.label, "bytes": part.bytes, "digest": part.digest})
                })
                .collect();
            serde_json::json!({"count": parts.len(), "omitted": parts.len() - indexed.len(), "parts": indexed})
        };
        serde_json::json!({
            "representation": self.representation,
            "settingsDigest": self.settings_digest,
            "messages": bounded(&self.messages),
            "tools": bounded(&self.tools),
        })
    }
}

#[derive(Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Difference {
    /// Position of the first earlier message that was not sent again unchanged.
    pub index: usize,
    pub role: String,
    /// `changed` or `removed`.
    pub change: &'static str,
}

#[derive(Debug, Default, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ToolChanges {
    pub changed: bool,
    pub reordered: bool,
    pub added_count: usize,
    pub removed_count: usize,
    pub modified_count: usize,
    pub added: Vec<String>,
    pub removed: Vec<String>,
    pub modified: Vec<String>,
}

#[derive(Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Comparison {
    pub common_prefix_messages: usize,
    pub common_prefix_bytes: usize,
    /// Empty when the earlier messages were all sent again unchanged.
    pub first_difference: Option<Difference>,
    /// Messages after the common prefix in this request and in the earlier one.
    pub added_messages: usize,
    pub removed_messages: usize,
    pub settings_changed: bool,
    pub tools: ToolChanges,
}

fn tool_changes(previous: &[Part], current: &[Part]) -> ToolChanges {
    let find = |parts: &'_ [Part], name: &str| parts.iter().find(|p| p.label == name).cloned();
    let names = |parts: Vec<&Part>| -> (usize, Vec<String>) {
        (
            parts.len(),
            parts
                .iter()
                .take(MAX_NAMES)
                .map(|p| p.label.clone())
                .collect(),
        )
    };
    let (added_count, added) = names(
        current
            .iter()
            .filter(|p| find(previous, &p.label).is_none())
            .collect(),
    );
    let (removed_count, removed) = names(
        previous
            .iter()
            .filter(|p| find(current, &p.label).is_none())
            .collect(),
    );
    let (modified_count, modified) = names(
        current
            .iter()
            .filter(|p| find(previous, &p.label).is_some_and(|old| old.digest != p.digest))
            .collect(),
    );
    let shared = |parts: &[Part], other: &[Part]| -> Vec<String> {
        parts
            .iter()
            .filter(|p| find(other, &p.label).is_some())
            .map(|p| p.label.clone())
            .collect()
    };
    let reordered = shared(previous, current) != shared(current, previous);
    ToolChanges {
        changed: previous != current,
        reordered,
        added_count,
        removed_count,
        modified_count,
        added,
        removed,
        modified,
    }
}

pub fn compare(previous: &PromptFingerprint, current: &PromptFingerprint) -> Comparison {
    let common = previous
        .messages
        .iter()
        .zip(&current.messages)
        .take_while(|(old, new)| old.digest == new.digest)
        .count();
    let first_difference = previous.messages.get(common).map(|old| Difference {
        index: common,
        role: old.label.clone(),
        change: if common < current.messages.len() {
            "changed"
        } else {
            "removed"
        },
    });
    Comparison {
        common_prefix_messages: common,
        common_prefix_bytes: current.messages[..common].iter().map(|p| p.bytes).sum(),
        first_difference,
        added_messages: current.messages.len() - common,
        removed_messages: previous.messages.len() - common,
        settings_changed: previous.settings_digest != current.settings_digest,
        tools: tool_changes(&previous.tools, &current.tools),
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn tool(name: &str, description: &str) -> Value {
        json!({"type": "function", "function": {"name": name, "description": description}})
    }

    fn base() -> Value {
        json!({
            "model": "m",
            "messages": [
                {"role": "system", "content": "regler"},
                {"role": "user", "content": "uppdrag ett"},
                {"role": "assistant", "content": "", "thinking": "fundering",
                 "tool_calls": [{"function": {"name": "read", "arguments": {"id": 1}}}]},
                {"role": "tool", "tool_name": "read", "content": "svar"},
            ],
            "tools": [tool("read", "Läs"), tool("write", "Skriv")],
        })
    }

    fn compared(change: impl FnOnce(&mut Value)) -> Comparison {
        let mut next = base();
        change(&mut next);
        compare(
            &PromptFingerprint::of("test", &base()),
            &PromptFingerprint::of("test", &next),
        )
    }

    #[test]
    fn identical_and_appended_requests_keep_every_earlier_message() {
        let same = compared(|_| {});
        assert_eq!(same.common_prefix_messages, 4);
        assert_eq!((same.added_messages, same.removed_messages), (0, 0));
        assert_eq!(same.first_difference, None);
        assert!(!same.tools.changed && !same.settings_changed);

        let appended = compared(|r| {
            let messages = r["messages"].as_array_mut().unwrap();
            messages.push(json!({"role": "user", "content": "en kommentar"}));
        });
        assert_eq!(appended.common_prefix_messages, 4);
        assert_eq!(appended.added_messages, 1);
        assert_eq!(appended.first_difference, None);
    }

    #[test]
    fn a_change_of_the_same_size_is_found_where_it_is() {
        for (index, field, value) in [
            (0, "content", json!("reglor")),
            (1, "content", json!("uppdrag två")),
            (2, "thinking", json!("funderinx")),
            (
                2,
                "tool_calls",
                json!([{"function": {"name": "read", "arguments": {"id": 2}}}]),
            ),
            (3, "tool_name", json!("reap")),
        ] {
            let changed = compared(|r| r["messages"][index][field] = value);
            let difference = changed.first_difference.expect(field);
            assert_eq!((difference.index, difference.change), (index, "changed"));
            assert_eq!(changed.common_prefix_messages, index);
        }
        let removed = compared(|r| {
            r["messages"].as_array_mut().unwrap().pop();
        });
        assert_eq!(removed.first_difference.unwrap().change, "removed");
    }

    #[test]
    fn tool_and_setting_changes_are_reported_apart_from_messages() {
        let reordered = compared(|r| r["tools"].as_array_mut().unwrap().reverse());
        assert!(reordered.tools.changed && reordered.tools.reordered);
        assert_eq!(reordered.tools.modified_count, 0);
        assert_eq!(reordered.common_prefix_messages, 4);

        let swapped =
            compared(|r| r["tools"] = json!([tool("read", "Läsa"), tool("list", "Lista")]));
        assert_eq!(swapped.tools.modified, ["read"]);
        assert_eq!(swapped.tools.added, ["list"]);
        assert_eq!(swapped.tools.removed, ["write"]);
        assert!(!swapped.tools.reordered);

        assert!(compared(|r| r["think"] = json!(true)).settings_changed);
    }

    #[test]
    fn fingerprints_hold_no_text_and_the_log_is_bounded() {
        let mut request = base();
        request["messages"] = Value::Array(vec![
            json!({"role": "user", "content": "hemlig källtext"});
            500
        ]);
        let print = PromptFingerprint::of("test", &request);
        let logged = print.logged();
        assert!(!logged.to_string().contains("hemlig"));
        assert!(!serde_json::to_string(&print).unwrap().contains("hemlig"));
        assert_eq!(logged["messages"]["count"], 500);
        assert_eq!(logged["messages"]["omitted"], 300);
        assert_eq!(logged["messages"]["parts"][199]["index"], 499);
    }
}
