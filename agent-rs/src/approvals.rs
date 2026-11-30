//! User confirmation of tool calls that may change 2c8.
//!
//! A chat turn that reaches such a call is suspended: the chat request returns the
//! question, and a later request delivers the answer. No request stays open while
//! the user decides, and every path without an explicit approval denies the call.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde::Serialize;
use serde_json::{Map, Value, json};
use tokio::sync::{mpsc, oneshot, watch};
use tokio::task::{JoinError, JoinHandle};
use uuid::Uuid;

use crate::journal::{self, Journal};

pub(crate) const APPROVAL_TIMEOUT: Duration = Duration::from_secs(10 * 60);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) enum Decision {
    Approved,
    Denied,
    TimedOut,
    /// Nobody is able to answer, for example because the client disconnected.
    Unavailable,
    /// Approved, but the approval could not be written down, so nothing ran.
    NotRecorded,
}

/// What happened to an approved call.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) enum Outcome {
    Ok,
    /// Stopped before anything could change, for example by the write lock.
    NotExecuted,
    /// The call failed in a way that may have left changes behind.
    Unknown,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct Record {
    #[serde(skip)]
    id: Uuid,
    pub tool: String,
    pub decision: Decision,
}

/// The call the user is asked about, exactly as it will be executed.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct PendingCall {
    #[serde(serialize_with = "hyphenated")]
    pub id: Uuid,
    pub tool: String,
    pub arguments: Value,
    pub destructive: bool,
    pub expires_in_seconds: u64,
}

fn hyphenated<S: serde::Serializer>(id: &Uuid, serializer: S) -> Result<S::Ok, S::Error> {
    serializer.collect_str(id)
}

pub(crate) struct Question {
    pub call: PendingCall,
    answer: oneshot::Sender<bool>,
}

#[derive(Debug, Default)]
struct History {
    records: Vec<Record>,
    denied: Vec<(String, Value)>,
    timed_out: bool,
    journal_failed: bool,
    /// Approved calls known to have changed nothing.
    not_executed: Vec<Uuid>,
    /// Set once the turn runs code that acts on a stop request.
    stoppable: bool,
}

/// The decisions made during one turn.
#[derive(Debug, Clone, Default)]
pub(crate) struct DecisionLog(Arc<Mutex<History>>);

impl DecisionLog {
    fn approved(&self) -> usize {
        self.records()
            .iter()
            .filter(|record| record.decision == Decision::Approved)
            .count()
    }

    pub fn records(&self) -> Vec<Record> {
        self.0
            .lock()
            .expect("approval log poisoned")
            .records
            .clone()
    }
}

/// Held by a running turn to ask the user about its tool calls.
#[derive(Debug, Clone)]
pub struct Approver {
    questions: mpsc::Sender<Question>,
    timeout: Duration,
    log: DecisionLog,
    session_id: String,
    journal: Journal,
    stop: watch::Receiver<bool>,
}

impl Approver {
    /// Declares that the turn will act on a stop request from now on. Until
    /// then, [`Suspended::stop`] does not report it as stopping.
    pub(crate) fn accept_stop(&self) {
        self.log.0.lock().expect("approval log poisoned").stoppable = true;
    }

    /// Whether the user has asked the turn to stop.
    pub(crate) fn is_stopped(&self) -> bool {
        *self.stop.borrow()
    }

    /// Resolves when the user asks the turn to stop, and otherwise never.
    pub(crate) async fn stopped(&self) {
        let mut stop = self.stop.clone();
        if stop.wait_for(|stop| *stop).await.is_err() {
            // The turn handle is gone without asking for a stop.
            std::future::pending::<()>().await;
        }
    }

    /// The tools of approved calls that may have changed something.
    pub(crate) fn possibly_executed_tools(&self) -> Vec<String> {
        let history = self.log.0.lock().expect("approval log poisoned");
        history
            .records
            .iter()
            .filter(|record| {
                record.decision == Decision::Approved && !history.not_executed.contains(&record.id)
            })
            .map(|record| record.tool.clone())
            .collect()
    }

    /// The number of calls the user has approved during this turn.
    pub(crate) fn approved(&self) -> usize {
        self.log.approved()
    }

    /// Writes down what happened to an approved call. The call has already run,
    /// so a failure here can only be reported.
    pub(crate) async fn record_outcome(&self, id: Uuid, outcome: Outcome) {
        if outcome == Outcome::NotExecuted {
            let mut history = self.log.0.lock().expect("approval log poisoned");
            history.not_executed.push(id);
        }
        let entry = Map::from_iter([
            ("event".to_string(), json!("result")),
            ("approvalId".to_string(), json!(id.to_string())),
            ("outcome".to_string(), json!(outcome)),
        ]);
        if let Err(error) = self.journal.append(entry).await {
            tracing::warn!(approval = %id, error, "could not record the outcome of a change");
        }
    }

    /// Asks about one call and waits for the answer. A call the user has already
    /// denied, or any call after an unanswered one or a journal failure, is not
    /// asked about again.
    /// An approval only counts once it has been written down.
    pub(crate) async fn ask(
        &self,
        repository_id: &str,
        tool: &str,
        arguments: Value,
    ) -> (Uuid, Decision) {
        let id = Uuid::new_v4();
        let settled = {
            let history = self.log.0.lock().expect("approval log poisoned");
            if history.journal_failed {
                Some(Decision::NotRecorded)
            } else if history.timed_out {
                Some(Decision::TimedOut)
            } else if history
                .denied
                .iter()
                .any(|(name, denied)| name == tool && *denied == arguments)
            {
                Some(Decision::Denied)
            } else {
                None
            }
        };
        let (decision, asked) = match settled {
            Some(decision) => (decision, false),
            None => {
                let decision = self.wait_for_answer(id, tool, arguments.clone()).await;
                (decision, decision != Decision::Unavailable)
            }
        };
        let entry = Map::from_iter([
            ("event".to_string(), json!("decision")),
            ("approvalId".to_string(), json!(id.to_string())),
            ("sessionId".to_string(), json!(self.session_id)),
            ("repositoryId".to_string(), json!(repository_id)),
            ("tool".to_string(), json!(tool)),
            (
                "targets".to_string(),
                Value::Object(journal::targets(&arguments)),
            ),
            (
                "argumentsSha256".to_string(),
                json!(journal::digest(&arguments)),
            ),
            ("decision".to_string(), json!(decision)),
            // False when the turn settled the call without showing a question.
            ("asked".to_string(), json!(asked)),
        ]);
        let written = self.journal.append(entry).await;
        let decision = match &written {
            Ok(()) => decision,
            Err(error) => {
                tracing::warn!(approval = %id, error, "could not record a decision");
                if decision == Decision::Approved {
                    Decision::NotRecorded
                } else {
                    decision
                }
            }
        };
        let mut history = self.log.0.lock().expect("approval log poisoned");
        history.journal_failed |= written.is_err();
        match decision {
            Decision::Denied => history.denied.push((tool.to_string(), arguments)),
            Decision::TimedOut => history.timed_out = true,
            Decision::Approved | Decision::Unavailable | Decision::NotRecorded => {}
        }
        history.records.push(Record {
            id,
            tool: tool.to_string(),
            decision,
        });
        (id, decision)
    }

    async fn wait_for_answer(&self, id: Uuid, tool: &str, arguments: Value) -> Decision {
        let (answer, answered) = oneshot::channel();
        let question = Question {
            call: PendingCall {
                id,
                tool: tool.to_string(),
                arguments,
                destructive: is_destructive(tool),
                expires_in_seconds: self.timeout.as_secs(),
            },
            answer,
        };
        if self.questions.send(question).await.is_err() {
            return Decision::Unavailable;
        }
        tokio::select! {
            biased;
            // Stopping the turn denies the open question.
            () = self.stopped() => Decision::Denied,
            answer = tokio::time::timeout(self.timeout, answered) => match answer {
                Ok(Ok(true)) => Decision::Approved,
                Ok(Ok(false)) => Decision::Denied,
                Ok(Err(_)) => Decision::Unavailable,
                Err(_) => Decision::TimedOut,
            },
        }
    }
}

/// Calls that remove something or release a protection get a stronger warning.
fn is_destructive(tool: &str) -> bool {
    ["delete_", "unlink_", "unlock_"]
        .iter()
        .any(|prefix| tool.starts_with(prefix))
}

/// A running turn that may stop to ask the user.
pub(crate) struct Turn<T> {
    session_id: String,
    questions: mpsc::Receiver<Question>,
    timeout: Duration,
    log: DecisionLog,
    task: JoinHandle<T>,
    /// Set once an approval has been delivered, before the turn acts on it.
    committed: bool,
    stop: watch::Sender<bool>,
}

impl<T: Send + 'static> Turn<T> {
    /// Starts `work` with an approver for its tool calls.
    pub fn start<F, Fut>(session_id: String, timeout: Duration, journal: Journal, work: F) -> Self
    where
        F: FnOnce(Approver) -> Fut,
        Fut: Future<Output = T> + Send + 'static,
    {
        let (sender, questions) = mpsc::channel(1);
        let log = DecisionLog::default();
        let (stop, stopped) = watch::channel(false);
        let approver = Approver {
            stop: stopped,
            questions: sender,
            timeout,
            log: log.clone(),
            session_id: session_id.clone(),
            journal,
        };
        Self {
            session_id,
            questions,
            timeout,
            log,
            task: tokio::spawn(work(approver)),
            committed: false,
            stop,
        }
    }
}

/// A client that gives up cancels its turn, as long as nothing was approved.
/// After an approval the turn runs on, so its outcome reaches the session history.
impl<T> Drop for Turn<T> {
    fn drop(&mut self) {
        if !self.committed {
            // Also reaches work the task has handed to another task.
            let _ = self.stop.send(true);
            self.task.abort();
        }
    }
}

pub(crate) enum Step<T> {
    Ask {
        session_id: String,
        call: PendingCall,
    },
    Done {
        result: Result<T, JoinError>,
        decisions: Vec<Record>,
    },
}

struct Waiting<T> {
    turn: Turn<T>,
    answer: oneshot::Sender<bool>,
}

/// Turns that wait for the user, and the means to stop running ones.
pub(crate) struct Suspended<T> {
    waiting: Arc<Mutex<HashMap<Uuid, Waiting<T>>>>,
    running: Running,
}

type Running = Arc<Mutex<HashMap<String, Vec<(watch::Sender<bool>, DecisionLog)>>>>;

impl<T> Clone for Suspended<T> {
    fn clone(&self) -> Self {
        Self {
            waiting: self.waiting.clone(),
            running: self.running.clone(),
        }
    }
}

impl<T> Default for Suspended<T> {
    fn default() -> Self {
        Self {
            waiting: Arc::default(),
            running: Arc::default(),
        }
    }
}

impl<T: Send + 'static> Suspended<T> {
    /// Makes a turn reachable by [`Self::stop`] for as long as it runs.
    pub fn register(&self, turn: &Turn<T>) {
        let mut running = self.running.lock().expect("turn registry poisoned");
        // A sender is closed once its turn has dropped every approver.
        running.retain(|_, turns| {
            turns.retain(|(stop, _)| !stop.is_closed());
            !turns.is_empty()
        });
        running
            .entry(turn.session_id.clone())
            .or_default()
            .push((turn.stop.clone(), turn.log.clone()));
    }

    /// Asks the session's running turns to stop. Returns whether there was one.
    pub fn stop(&self, session_id: &str) -> bool {
        let running = self.running.lock().expect("turn registry poisoned");
        let mut found = false;
        // Every turn of the session is told, not only the first one reached.
        for (stop, log) in running.get(session_id).into_iter().flatten() {
            if log.0.lock().expect("approval log poisoned").stoppable {
                found |= stop.send(true).is_ok();
            }
        }
        found
    }

    /// Waits until the turn either needs an answer or has finished.
    pub async fn advance(&self, mut turn: Turn<T>) -> Step<T> {
        let question = tokio::select! {
            biased;
            question = turn.questions.recv() => question,
            result = &mut turn.task => {
                return Step::Done { result, decisions: turn.log.records() };
            }
        };
        let Some(Question { call, answer }) = question else {
            // The turn has dropped its approver and is about to finish.
            let result = (&mut turn.task).await;
            return Step::Done {
                result,
                decisions: turn.log.records(),
            };
        };
        let id = call.id;
        let session_id = turn.session_id.clone();
        // Kept past the turn's own timeout, so a late answer still gets the outcome.
        let expiry = turn.timeout * 2 + Duration::from_secs(1);
        self.waiting
            .lock()
            .expect("approval registry poisoned")
            .insert(id, Waiting { turn, answer });
        let waiting = self.waiting.clone();
        tokio::spawn(async move {
            tokio::time::sleep(expiry).await;
            waiting
                .lock()
                .expect("approval registry poisoned")
                .remove(&id);
        });
        Step::Ask { session_id, call }
    }

    /// Delivers the user's answer. Returns the turn so the caller can follow it,
    /// or `None` when no such question is open for the session. An answer that
    /// arrives after the timeout changes nothing: the call is already denied.
    pub fn answer(&self, id: Uuid, session_id: &str, approve: bool) -> Option<Turn<T>> {
        let mut waiting = self.waiting.lock().expect("approval registry poisoned");
        if waiting.get(&id)?.turn.session_id != session_id {
            return None;
        }
        let Waiting { mut turn, answer } = waiting.remove(&id)?;
        // Fails only when the turn has stopped waiting.
        if answer.send(approve).is_ok() && approve {
            turn.committed = true;
        }
        Some(turn)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const LONG: Duration = Duration::from_secs(30);

    /// A turn that asks about each call in order and returns the decisions.
    fn turn(timeout: Duration, calls: Vec<(&'static str, Value)>) -> Turn<Vec<Decision>> {
        Turn::start(
            "session".into(),
            timeout,
            Journal::discard(),
            move |approver| async move {
                let mut decisions = Vec::new();
                for (tool, arguments) in calls {
                    decisions.push(approver.ask("repository", tool, arguments).await.1);
                }
                decisions
            },
        )
    }

    fn asked<T>(step: Step<T>) -> PendingCall {
        match step {
            Step::Ask { call, .. } => call,
            Step::Done { .. } => panic!("expected a question"),
        }
    }

    fn done<T>(step: Step<T>) -> T {
        match step {
            Step::Done { result, .. } => result.expect("turn failed"),
            Step::Ask { call, .. } => panic!("unexpected question about {}", call.tool),
        }
    }

    #[tokio::test]
    async fn each_call_waits_for_its_own_answer() {
        let suspended = Suspended::default();
        let calls = vec![
            ("update_titles", json!({"title": "a"})),
            ("delete_model", json!({"modelId": "m"})),
        ];
        let first = asked(suspended.advance(turn(LONG, calls)).await);
        assert_eq!(first.tool, "update_titles");
        assert_eq!(first.arguments, json!({"title": "a"}));
        assert!(!first.destructive);

        let resumed = suspended.answer(first.id, "session", true).unwrap();
        let second = asked(suspended.advance(resumed).await);
        assert!(second.destructive);
        assert!(suspended.answer(first.id, "session", true).is_none());

        let resumed = suspended.answer(second.id, "session", false).unwrap();
        match suspended.advance(resumed).await {
            Step::Done { result, decisions } => {
                assert_eq!(result.unwrap(), [Decision::Approved, Decision::Denied]);
                assert_eq!(
                    decisions
                        .iter()
                        .map(|record| record.decision)
                        .collect::<Vec<_>>(),
                    [Decision::Approved, Decision::Denied]
                );
            }
            Step::Ask { .. } => panic!("the turn should have finished"),
        }
    }

    #[tokio::test]
    async fn another_session_cannot_answer() {
        let suspended = Suspended::default();
        let call = asked(
            suspended
                .advance(turn(LONG, vec![("update_titles", json!({}))]))
                .await,
        );
        assert!(suspended.answer(call.id, "other", true).is_none());
        assert!(suspended.answer(Uuid::new_v4(), "session", true).is_none());
        let resumed = suspended.answer(call.id, "session", false).unwrap();
        assert_eq!(done(suspended.advance(resumed).await), [Decision::Denied]);
    }

    #[tokio::test]
    async fn a_denied_call_is_not_asked_again_but_a_changed_one_is() {
        let suspended = Suspended::default();
        let calls = vec![
            ("update_titles", json!({"title": "a"})),
            ("update_titles", json!({"title": "a"})),
            ("update_titles", json!({"title": "b"})),
        ];
        let first = asked(suspended.advance(turn(LONG, calls)).await);
        let resumed = suspended.answer(first.id, "session", false).unwrap();
        let next = asked(suspended.advance(resumed).await);
        assert_eq!(next.arguments, json!({"title": "b"}));
        let resumed = suspended.answer(next.id, "session", true).unwrap();
        assert_eq!(
            done(suspended.advance(resumed).await),
            [Decision::Denied, Decision::Denied, Decision::Approved]
        );
    }

    #[tokio::test]
    async fn an_unanswered_call_is_denied_and_a_late_answer_gets_the_outcome() {
        let suspended = Suspended::default();
        let calls = vec![("update_titles", json!({})), ("delete_model", json!({}))];
        let call = asked(
            suspended
                .advance(turn(Duration::from_millis(500), calls))
                .await,
        );
        tokio::time::sleep(Duration::from_millis(700)).await;
        let resumed = suspended.answer(call.id, "session", true).unwrap();
        assert_eq!(
            done(suspended.advance(resumed).await),
            [Decision::TimedOut, Decision::TimedOut]
        );
        assert!(suspended.answer(call.id, "session", true).is_none());
    }

    #[tokio::test]
    async fn an_abandoned_question_is_eventually_forgotten() {
        let suspended = Suspended::default();
        let calls = vec![("update_titles", json!({}))];
        let call = asked(
            suspended
                .advance(turn(Duration::from_millis(10), calls))
                .await,
        );
        tokio::time::sleep(Duration::from_millis(1300)).await;
        assert!(suspended.answer(call.id, "session", true).is_none());
    }

    #[tokio::test]
    async fn giving_up_before_any_approval_cancels_the_turn() {
        let (report, reported) = oneshot::channel::<()>();
        let turn = Turn::start(
            "session".into(),
            LONG,
            Journal::discard(),
            move |_approver| async move {
                std::future::pending::<()>().await;
                report.send(()).unwrap();
            },
        );
        drop(turn);
        assert!(reported.await.is_err());
    }

    #[tokio::test]
    async fn after_an_approval_the_turn_finishes_and_nothing_more_can_be_approved() {
        let suspended = Suspended::default();
        let (report, reported) = oneshot::channel();
        let (release, released) = oneshot::channel::<()>();
        let turn = Turn::start(
            "session".into(),
            LONG,
            Journal::discard(),
            move |approver| async move {
                approver.ask("repository", "update_titles", json!({})).await;
                released.await.unwrap();
                let decision = approver
                    .ask("repository", "delete_model", json!({}))
                    .await
                    .1;
                report.send(decision).unwrap();
            },
        );
        let call = asked(suspended.advance(turn).await);
        let resumed = suspended.answer(call.id, "session", true).unwrap();
        // The client goes away while the turn continues.
        drop(resumed);
        release.send(()).unwrap();
        assert_eq!(reported.await.unwrap(), Decision::Unavailable);
    }

    #[tokio::test]
    async fn an_approval_that_cannot_be_recorded_does_not_count() {
        let suspended = Suspended::default();
        let turn = Turn::start(
            "session".into(),
            LONG,
            Journal::in_directory(None),
            move |approver| async move {
                let mut decisions = [Decision::Approved; 2];
                for decision in &mut decisions {
                    *decision = approver
                        .ask("repository", "delete_model", json!({}))
                        .await
                        .1;
                }
                (decisions, approver.approved())
            },
        );
        let call = asked(suspended.advance(turn).await);
        let resumed = suspended.answer(call.id, "session", true).unwrap();
        // The next change is refused without bothering the user again.
        assert_eq!(
            done(suspended.advance(resumed).await),
            ([Decision::NotRecorded; 2], 0)
        );
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn decisions_and_outcomes_are_written_down() {
        let root = std::env::temp_dir()
            .canonicalize()
            .unwrap()
            .join(format!("jaine-approvals-{}", Uuid::new_v4()));
        std::fs::create_dir(&root).unwrap();
        let data = root.join("Data");
        let suspended = Suspended::default();
        let model = "11111111-1111-4111-8111-111111111111";
        let turn = Turn::start(
            "session".into(),
            LONG,
            Journal::in_directory(Some(data.clone())),
            move |approver| async move {
                let arguments = json!({"modelId": model, "body": "private text"});
                let (id, _) = approver.ask("repository", "delete_model", arguments).await;
                approver.record_outcome(id, Outcome::Ok).await;
            },
        );
        let call = asked(suspended.advance(turn).await);
        let resumed = suspended.answer(call.id, "session", true).unwrap();
        done(suspended.advance(resumed).await);
        let text = std::fs::read_to_string(data.join(journal::FILE_NAME)).unwrap();
        std::fs::remove_dir_all(root).unwrap();
        assert!(!text.contains("private text"));
        let entries: Vec<Value> = text
            .lines()
            .map(|line| serde_json::from_str(line).unwrap())
            .collect();
        assert_eq!(entries.len(), 2);
        assert_eq!(entries[0]["event"], "decision");
        assert_eq!(entries[0]["decision"], "approved");
        assert_eq!(entries[0]["sessionId"], "session");
        assert_eq!(entries[0]["repositoryId"], "repository");
        assert_eq!(entries[0]["tool"], "delete_model");
        assert_eq!(entries[0]["targets"], json!({"modelId": [model]}));
        assert_eq!(entries[0]["asked"], true);
        assert_eq!(entries[1]["event"], "result");
        assert_eq!(entries[1]["outcome"], "ok");
        assert_eq!(entries[1]["approvalId"], entries[0]["approvalId"]);
    }

    #[tokio::test]
    async fn stopping_denies_the_open_question_and_signals_the_turn() {
        let suspended = Suspended::default();
        let turn = Turn::start(
            "session".into(),
            LONG,
            Journal::discard(),
            move |approver| async move {
                approver.accept_stop();
                let decision = approver
                    .ask("repository", "delete_model", json!({}))
                    .await
                    .1;
                approver.stopped().await;
                (decision, approver.is_stopped())
            },
        );
        suspended.register(&turn);
        let call = asked(suspended.advance(turn).await);
        assert!(!suspended.stop("another"));
        assert!(suspended.stop("session"));
        // The answer that follows cannot revive the call.
        let resumed = suspended.answer(call.id, "session", true).unwrap();
        assert_eq!(
            done(suspended.advance(resumed).await),
            (Decision::Denied, true)
        );
        assert!(!suspended.stop("session"));
    }

    #[tokio::test]
    async fn a_turn_that_cannot_act_on_a_stop_is_not_reported_as_stopping() {
        let suspended = Suspended::default();
        let calls = vec![("update_titles", json!({}))];
        let turn = turn(LONG, calls);
        suspended.register(&turn);
        let call = asked(suspended.advance(turn).await);
        assert!(!suspended.stop("session"));
        let resumed = suspended.answer(call.id, "session", true).unwrap();
        assert_eq!(done(suspended.advance(resumed).await), [Decision::Approved]);
    }

    #[tokio::test]
    async fn calls_that_never_ran_are_left_out_of_the_change_warning() {
        let suspended = Suspended::default();
        let turn = Turn::start(
            "session".into(),
            LONG,
            Journal::discard(),
            move |approver| async move {
                for (tool, outcome) in [
                    ("delete_model", Outcome::NotExecuted),
                    ("update_titles", Outcome::Unknown),
                ] {
                    let (id, _) = approver.ask("repository", tool, json!({})).await;
                    approver.record_outcome(id, outcome).await;
                }
                approver.possibly_executed_tools()
            },
        );
        let mut step = suspended.advance(turn).await;
        while let Step::Ask { call, .. } = step {
            let resumed = suspended.answer(call.id, "session", true).unwrap();
            step = suspended.advance(resumed).await;
        }
        assert_eq!(done(step), ["update_titles"]);
    }

    #[tokio::test]
    async fn giving_up_also_stops_work_handed_to_another_task() {
        let (report, reported) = oneshot::channel();
        let turn = Turn::start(
            "session".into(),
            LONG,
            Journal::discard(),
            move |approver| async move {
                let _detached = tokio::spawn(async move {
                    approver.stopped().await;
                    report.send(()).unwrap();
                });
                std::future::pending::<()>().await;
            },
        );
        tokio::task::yield_now().await;
        drop(turn);
        reported.await.unwrap();
    }

    #[tokio::test]
    async fn a_turn_without_questions_finishes_directly() {
        let suspended = Suspended::default();
        assert!(done(suspended.advance(turn(LONG, vec![])).await).is_empty());
    }
}
