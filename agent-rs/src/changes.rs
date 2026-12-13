//! What has been changed in 2c8 through the agent, so that a client can follow along.
//! The changes are kept in memory only: a client that was not listening gets what is
//! left of the latest ones, and a restart of the agent starts the numbering again.

use serde::Serialize;
use serde_json::{Map, Value};
use std::collections::VecDeque;
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use tokio::sync::Notify;

/// The most changes that are kept.
const KEPT: usize = 200;
/// The longest a client is made to wait for a change.
pub(crate) const LONGEST_WAIT: Duration = Duration::from_secs(30);

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Change {
    pub seq: u64,
    pub repository_id: String,
    pub tool: String,
    /// The identifiers the call named, such as `modelId`. Never any content.
    pub targets: Map<String, Value>,
    /// The model the call created, when it created one: the id comes from the answer, not from
    /// the call, so a client can open a model that did not exist before.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub created_model_id: Option<String>,
    pub at_ms: u64,
}

#[derive(Default)]
struct Log {
    last: u64,
    changes: VecDeque<Change>,
}

struct Changes {
    log: Mutex<Log>,
    news: Notify,
}

fn changes() -> &'static Changes {
    static CHANGES: OnceLock<Changes> = OnceLock::new();
    CHANGES.get_or_init(|| Changes {
        log: Mutex::default(),
        news: Notify::new(),
    })
}

/// Whether a changing call can alter what a model looks like. Taking or releasing the write
/// lock cannot, so a client has no reason to read the model again for it.
pub(crate) fn changes_models(tool: &str) -> bool {
    !(tool.starts_with("lock_") || tool.starts_with("unlock_"))
}

/// The model a call created, read from its answer. Only the calls that make a new model count:
/// `create_process_model`, and `create_process_map` when it is not adding to a model.
pub(crate) fn created_model(tool: &str, arguments: &Value, result: &Value) -> Option<String> {
    let creates = match tool {
        "create_process_model" => true,
        "create_process_map" => arguments.get("modelId").is_none_or(Value::is_null),
        _ => false,
    };
    if !creates {
        return None;
    }
    result
        .pointer("/data/uuid")
        .or_else(|| result.pointer("/data/model/uuid"))
        .and_then(Value::as_str)
        .filter(|id| uuid::Uuid::parse_str(id).is_ok())
        .map(str::to_owned)
}

/// Notes that a call has changed, or may have changed, something in the repository, with the
/// model the call created, if it created one.
pub(crate) fn record_created(
    repository_id: &str,
    tool: &str,
    arguments: &Value,
    created: Option<String>,
) {
    let shared = changes();
    {
        let mut log = shared.log.lock().expect("change log poisoned");
        log.last += 1;
        let change = Change {
            seq: log.last,
            repository_id: repository_id.to_string(),
            tool: tool.to_string(),
            targets: crate::journal::targets(arguments),
            created_model_id: created,
            at_ms: SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map_or(0, |since| since.as_millis() as u64),
        };
        log.changes.push_back(change);
        while log.changes.len() > KEPT {
            log.changes.pop_front();
        }
    }
    shared.news.notify_waiters();
}

/// The number of the latest change, 0 if there is none.
pub(crate) fn latest() -> u64 {
    changes().log.lock().expect("change log poisoned").last
}

fn after(shared: &Changes, since: u64) -> (u64, Vec<Change>) {
    let log = shared.log.lock().expect("change log poisoned");
    (
        log.last,
        log.changes
            .iter()
            .filter(|change| change.seq > since)
            .cloned()
            .collect(),
    )
}

/// The changes after `since`; if there are none, waits up to `wait` for one.
/// Returns the number of the latest change too, so that a client that has
/// seen nothing can start from there.
pub(crate) async fn wait_after(since: u64, wait: Duration) -> (u64, Vec<Change>) {
    wait_in(changes(), since, wait).await
}

async fn wait_in(shared: &Changes, since: u64, wait: Duration) -> (u64, Vec<Change>) {
    // Registered before looking, so that a change in between is not missed.
    let mut notified = std::pin::pin!(shared.news.notified());
    notified.as_mut().enable();
    let found = after(shared, since);
    if !found.1.is_empty() || wait.is_zero() {
        return found;
    }
    let _ = tokio::time::timeout(wait, notified).await;
    after(shared, since)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[tokio::test]
    async fn a_change_is_found_by_number_and_wakes_a_waiting_client() {
        let start = latest();
        let waiting = tokio::spawn(wait_after(start, Duration::from_secs(5)));
        tokio::time::sleep(Duration::from_millis(50)).await;
        record_created(
            "repo-1",
            "update_titles",
            &json!({"modelId": "6f1d7b0e-2c8a-4a53-9a39-0d3a1f5e7c11", "body": "secret"}),
            None,
        );
        let (last, changes) = waiting.await.unwrap();
        assert!(last > start);
        let mine: Vec<_> = changes
            .iter()
            .filter(|c| c.repository_id == "repo-1")
            .collect();
        assert_eq!(mine.len(), 1);
        assert_eq!(
            mine[0].targets["modelId"],
            json!(["6f1d7b0e-2c8a-4a53-9a39-0d3a1f5e7c11"])
        );
        assert!(!serde_json::to_string(&changes).unwrap().contains("secret"));
        let (_, none) = wait_after(last, Duration::ZERO).await;
        assert!(none.iter().all(|c| c.repository_id != "repo-1"));
    }

    #[test]
    fn taking_or_releasing_the_write_lock_changes_no_model() {
        for tool in [
            "lock_write_repository",
            "unlock_write_repository",
            "unlock_repository",
        ] {
            assert!(!changes_models(tool), "{tool}");
        }
        assert!(changes_models("update_titles") && changes_models("move_canvas_vertices"));
    }

    #[tokio::test]
    async fn waiting_ends_without_news() {
        // A log of its own: the shared one also takes the changes of every other test that
        // runs at the same time.
        let own = Changes {
            log: Mutex::default(),
            news: Notify::new(),
        };
        let (last, changes) = wait_in(&own, 0, Duration::from_millis(30)).await;
        assert!(changes.is_empty());
        assert_eq!(last, 0);
    }

    #[test]
    fn a_created_model_is_read_from_the_answer_and_only_for_calls_that_create_one() {
        let id = "6f1d7b0e-2c8a-4a53-9a39-0d3a1f5e7c11";
        let answer = json!({"data": {"uuid": id}});
        assert_eq!(
            created_model("create_process_model", &json!({}), &answer).as_deref(),
            Some(id)
        );
        assert_eq!(
            created_model(
                "create_process_map",
                &json!({}),
                &json!({"data": {"model": {"uuid": id}}})
            )
            .as_deref(),
            Some(id)
        );
        assert_eq!(
            created_model("create_process_map", &json!({"modelId": id}), &answer),
            None,
            "adding to a model creates none"
        );
        assert_eq!(created_model("update_titles", &json!({}), &answer), None);
        assert_eq!(
            created_model(
                "create_process_model",
                &json!({}),
                &json!({"data": {"uuid": "not an id"}})
            ),
            None
        );
    }

    #[test]
    fn the_created_model_is_in_the_change_a_client_reads_and_absent_otherwise() {
        let id = "0b1d7b0e-2c8a-4a53-9a39-0d3a1f5e7c22";
        let change = |created: Option<String>| Change {
            seq: 1,
            repository_id: "r".into(),
            tool: "create_process_model".into(),
            targets: Map::new(),
            created_model_id: created,
            at_ms: 0,
        };
        assert_eq!(
            serde_json::to_value(change(Some(id.into()))).unwrap()["createdModelId"],
            json!(id)
        );
        assert!(
            serde_json::to_value(change(None))
                .unwrap()
                .get("createdModelId")
                .is_none()
        );
    }
}
