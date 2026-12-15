//! User confirmation of tool calls that may change 2c8.
//!
//! A chat turn that reaches such a call is suspended: the chat request returns the
//! question, and a later request delivers the answer. No request stays open while
//! the user decides, and every path without an explicit approval denies the call.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde::Serialize;
use serde_json::{Map, Value, json};
use tokio::sync::{mpsc, oneshot, watch};
use tokio::task::{JoinError, JoinHandle};
use uuid::Uuid;

use crate::journal::{self, Journal};
use crate::tools;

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
    /// Approved in advance for the chat, so no question was shown.
    #[serde(rename = "bySession", skip_serializing_if = "std::ops::Not::not")]
    pub by_session: bool,
}

/// The answer as the waiting turn receives it.
#[derive(Debug, Clone, Copy)]
enum Delivered {
    Deny,
    Once,
    Session,
}

/// The user's answer to one question.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Answer {
    Deny,
    Once,
    /// Approves this call and the later changes of the chat that allow it.
    Session,
}

impl From<bool> for Answer {
    fn from(approve: bool) -> Self {
        if approve { Self::Once } else { Self::Deny }
    }
}

/// Why an answer was not delivered.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Rejected {
    /// No such question is open for the session.
    Unknown,
    /// The call can only be approved on its own.
    OnlyOnce,
}

/// Chats whose user has approved further changes in advance, each for the
/// repository it was approved in. Kept in memory only.
#[derive(Debug, Clone, Default)]
pub(crate) struct Grants(Arc<Mutex<HashMap<String, Grant>>>);

#[derive(Debug, Default)]
struct Grant {
    repository: Option<String>,
    /// An answer that grants it has been delivered but not yet recorded.
    offered: bool,
    revocations: u64,
}

impl Grants {
    fn with<T>(&self, session_id: &str, change: impl FnOnce(&mut Grant) -> T) -> T {
        let mut grants = self.0.lock().expect("approval grants poisoned");
        change(grants.entry(session_id.to_string()).or_default())
    }

    /// Called before a question is shown. [`Self::allow`] installs a grant from
    /// its answer only if nothing has been revoked after the returned point, so a
    /// revocation also wins when it overtakes the answer on the way.
    fn asking(&self, session_id: &str) -> u64 {
        self.with(session_id, |grant| grant.revocations)
    }

    /// Notes that an answer asking for a grant has been delivered.
    fn offer(&self, session_id: &str) {
        self.with(session_id, |grant| grant.offered = true);
    }

    /// Installs a grant asked for and says whether it did.
    fn allow(&self, session_id: &str, repository_id: &str, asked_at: u64) -> bool {
        self.with(session_id, |grant| {
            grant.offered = false;
            let kept = grant.revocations == asked_at;
            if kept {
                grant.repository = Some(repository_id.to_string());
            }
            kept
        })
    }

    /// Drops an offer that will not be installed.
    fn withdraw(&self, session_id: &str) {
        self.with(session_id, |grant| grant.offered = false);
    }

    /// The grant covering the repository, as the number of revocations before it.
    /// A later call with another number means it has been revoked in between.
    fn covers(&self, session_id: &str, repository_id: &str) -> Option<u64> {
        self.0
            .lock()
            .expect("approval grants poisoned")
            .get(session_id)
            .filter(|grant| grant.repository.as_deref() == Some(repository_id))
            .map(|grant| grant.revocations)
    }

    pub fn is_active(&self, session_id: &str) -> bool {
        self.0
            .lock()
            .expect("approval grants poisoned")
            .get(session_id)
            .is_some_and(|grant| grant.repository.is_some())
    }

    /// Makes the chat ask again, also about a grant on its way. Returns whether
    /// there was anything to revoke.
    pub fn revoke(&self, session_id: &str) -> bool {
        let mut grants = self.0.lock().expect("approval grants poisoned");
        let Some(grant) = grants.get_mut(session_id) else {
            return false;
        };
        grant.revocations += 1;
        let offered = std::mem::take(&mut grant.offered);
        grant.repository.take().is_some() || offered
    }
}

/// What the turn and its client know about each other.
#[derive(Debug, Default)]
struct Presence {
    /// Set once something has been approved, before the turn acts on it.
    committed: bool,
    /// The client has given up on the turn.
    gone: bool,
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
    /// Whether the answer may cover later changes in the chat.
    pub session_approvable: bool,
    pub expires_in_seconds: u64,
    /// The title of the model the call changes, when it names one and the title is known.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub model_title: Option<String>,
    /// Plain names for the ids in the arguments (id → name), for the ones that could be looked up.
    #[serde(skip_serializing_if = "Map::is_empty")]
    pub names: Map<String, Value>,
}

fn hyphenated<S: serde::Serializer>(id: &Uuid, serializer: S) -> Result<S::Ok, S::Error> {
    serializer.collect_str(id)
}

pub(crate) struct Question {
    pub call: PendingCall,
    answer: oneshot::Sender<Delivered>,
}

/// What a turn is busy with.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) enum Phase {
    Model,
    Tool,
    Approval,
}

/// One call that has returned.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct CallStep {
    pub tool: String,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub failed: bool,
}

/// The most recent calls a progress report lists.
const REPORTED_STEPS: usize = 20;

/// How far a running turn has come. Of the calls only the names are given, since
/// arguments and results can hold model content. `draft` is model content, already
/// checked for known keys: it is for the user and must not be logged.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct Progress {
    pub phase: Option<Phase>,
    pub tool: Option<String>,
    /// Time spent in the current phase.
    pub seconds: u64,
    /// The number of calls that have returned.
    pub count: usize,
    /// The latest of them, oldest first.
    pub steps: Vec<CallStep>,
    /// Whether the model is reasoning and has not begun an answer.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub thinking: bool,
    /// The answer the model is writing, as far as it has come.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub draft: String,
}

/// The most of an unfinished answer's end that a progress report carries, in bytes.
const REPORTED_DRAFT: usize = 20_000;

#[derive(Debug, Default)]
struct History {
    activity: Option<(Phase, Option<String>, Instant)>,
    /// Both belong to the model request in progress.
    thinking: bool,
    draft: String,
    steps: Vec<CallStep>,
    records: Vec<Record>,
    denied: Vec<(String, Value)>,
    timed_out: bool,
    journal_failed: bool,
    /// Approved calls known to have changed nothing.
    not_executed: Vec<Uuid>,
    /// Set once the turn runs code that acts on a stop request.
    stoppable: bool,
}

impl History {
    fn forget_draft(&mut self) {
        self.thinking = false;
        self.draft.clear();
    }
}

/// The decisions made during one turn, and what it is doing.
#[derive(Debug, Clone, Default)]
pub(crate) struct DecisionLog(Arc<Mutex<History>>);

impl DecisionLog {
    fn approved(&self) -> usize {
        self.records()
            .iter()
            .filter(|record| record.decision == Decision::Approved)
            .count()
    }

    fn begin(&self, phase: Phase, tool: Option<&str>) {
        let mut history = self.0.lock().expect("approval log poisoned");
        history.activity = Some((phase, tool.map(str::to_owned), Instant::now()));
        history.forget_draft();
    }

    fn idle(&self) {
        let mut history = self.0.lock().expect("approval log poisoned");
        history.activity = None;
        history.forget_draft();
    }

    pub fn records(&self) -> Vec<Record> {
        self.0
            .lock()
            .expect("approval log poisoned")
            .records
            .clone()
    }
}

tokio::task_local! {
    static REPORTER: Approver;
}

/// Reports a model request, if the turn is one whose progress is shown.
pub(crate) async fn waiting_for_model<F: Future>(request: F) -> F::Output {
    let _ = REPORTER.try_with(Approver::asking_model);
    let reply = request.await;
    let _ = REPORTER.try_with(|approver| approver.log.idle());
    reply
}

/// Reports a tool call, if the turn is one whose progress is shown.
pub(crate) async fn running<T, E>(
    tool: &str,
    call: impl Future<Output = Result<T, E>>,
) -> Result<T, E> {
    let _ = REPORTER.try_with(|approver| approver.running_tool(tool));
    let result = call.await;
    let _ = REPORTER.try_with(|approver| approver.tool_done(tool, result.is_ok()));
    result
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
    grants: Grants,
    presence: Arc<Mutex<Presence>>,
}

impl Approver {
    /// Declares that the turn will act on a stop request from now on. Until
    /// then, [`Suspended::stop`] does not report it as stopping.
    pub(crate) fn accept_stop(&self) {
        self.log.0.lock().expect("approval log poisoned").stoppable = true;
    }

    /// Reports that the turn waits for the model.
    pub(crate) fn asking_model(&self) {
        self.log.begin(Phase::Model, None);
    }

    /// Reports that the model is reasoning before it answers.
    pub(crate) fn model_thinking(&self) {
        self.log.0.lock().expect("approval log poisoned").thinking = true;
    }

    /// Reports the answer the model has written so far. The caller leaves out
    /// whatever must not be shown.
    pub(crate) fn drafting(&self, answer: &str) {
        let mut start = answer.len().saturating_sub(REPORTED_DRAFT);
        while !answer.is_char_boundary(start) {
            start += 1;
        }
        let mut history = self.log.0.lock().expect("approval log poisoned");
        history.thinking = false;
        history.draft.clear();
        // A long answer is followed at its newest words.
        if start > 0 {
            history.draft.push('…');
        }
        history.draft.push_str(&answer[start..]);
    }

    /// Reports that a tool call is on its way.
    pub(crate) fn running_tool(&self, tool: &str) {
        self.log.begin(Phase::Tool, Some(tool));
    }

    /// Reports that the call has returned, and whether it succeeded.
    pub(crate) fn tool_done(&self, tool: &str, succeeded: bool) {
        let mut history = self.log.0.lock().expect("approval log poisoned");
        history.steps.push(CallStep {
            tool: tool.to_owned(),
            failed: !succeeded,
        });
        history.activity = None;
        history.forget_draft();
    }

    /// Runs a turn whose code reports through [`waiting_for_model`] and
    /// [`running`] without holding the approver.
    pub(crate) fn reporting<F: Future>(&self, turn: F) -> impl Future<Output = F::Output> {
        // A turn's future is large; unboxed, these layers overflow the stack.
        REPORTER.scope(self.clone(), Box::pin(turn))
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

    /// Marks the turn as acting on an approval nobody was asked for, unless its
    /// client has gone: then no further change may start.
    fn commit_without_asking(&self) -> bool {
        let mut presence = self.presence.lock().expect("turn presence poisoned");
        if presence.gone {
            return false;
        }
        presence.committed = true;
        true
    }

    /// Asks about one call and waits for the answer. A call the user has already
    /// denied, or any call after an unanswered one or a journal failure, is not
    /// asked about again. Nor is a change the user has approved for the chat.
    /// An approval only counts once it has been written down.
    #[cfg(test)]
    pub(crate) async fn ask(
        &self,
        repository_id: &str,
        tool: &str,
        arguments: Value,
    ) -> (Uuid, Decision) {
        self.ask_about(repository_id, tool, arguments, None, Map::new(), true)
            .await
    }

    /// As [`Self::ask`], telling the user the title of the model the call is about.
    pub(crate) async fn ask_about(
        &self,
        repository_id: &str,
        tool: &str,
        arguments: Value,
        model_title: Option<String>,
        names: Map<String, Value>,
        allow_session: bool,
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
        let session_approvable = allow_session && tools::is_session_approvable_tool(tool);
        let covered = (settled.is_none() && session_approvable)
            .then(|| self.grants.covers(&self.session_id, repository_id))
            .flatten()
            .filter(|_| !self.is_stopped() && self.commit_without_asking());
        // Set when the answer also covers the rest of the chat.
        let mut grant_from = None;
        // `session` tells how the approval relates to the rest of the chat.
        let (decision, asked, session) = match settled {
            Some(decision) => (decision, false, None),
            None if covered.is_some() => (Decision::Approved, false, Some("used")),
            None => {
                let (decision, grant) = self
                    .wait_for_answer(
                        id,
                        tool,
                        arguments.clone(),
                        model_title,
                        names,
                        session_approvable,
                    )
                    .await;
                grant_from = grant;
                let session = grant.map(|_| "granted");
                (decision, decision != Decision::Unavailable, session)
            }
        };
        let mut entry = Map::from_iter([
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
        if let Some(session) = session {
            entry.insert("sessionApproval".to_string(), json!(session));
        }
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
        let client_gone = self.presence.lock().expect("turn presence poisoned").gone;
        // Only a recorded approval covers later calls, and only if the turn was
        // neither stopped nor left, nor the grant revoked, while it was written.
        if let Some(asked_at) = grant_from {
            let installed = decision == Decision::Approved
                && !self.is_stopped()
                && !client_gone
                && self.grants.allow(&self.session_id, repository_id, asked_at);
            if !installed {
                self.grants.withdraw(&self.session_id);
                // The decision says "granted", so say that nothing came of it.
                let entry = Map::from_iter([
                    ("event".to_string(), json!("sessionApprovalCancelled")),
                    ("approvalId".to_string(), json!(id.to_string())),
                    ("sessionId".to_string(), json!(self.session_id)),
                ]);
                if let Err(error) = self.journal.append(entry).await {
                    tracing::warn!(approval = %id, error, "could not record a cancelled approval");
                }
            }
        } else if asked {
            // A stop can end the wait after an answer has already offered a grant.
            self.grants.withdraw(&self.session_id);
        }
        // An approval used without asking must still hold once it is written down.
        let revoked = covered.is_some()
            && decision == Decision::Approved
            && (client_gone || self.grants.covers(&self.session_id, repository_id) != covered);
        let decision = if revoked {
            self.record_outcome(id, Outcome::NotExecuted).await;
            if client_gone {
                Decision::Unavailable
            } else {
                Decision::Denied
            }
        } else {
            decision
        };
        let mut history = self.log.0.lock().expect("approval log poisoned");
        history.journal_failed |= written.is_err();
        match decision {
            // After a revocation the user may be asked about the same call.
            Decision::Denied if revoked => {}
            Decision::Denied => history.denied.push((tool.to_string(), arguments)),
            Decision::TimedOut => history.timed_out = true,
            Decision::Approved | Decision::Unavailable | Decision::NotRecorded => {}
        }
        history.records.push(Record {
            id,
            tool: tool.to_string(),
            decision,
            by_session: decision == Decision::Approved && session == Some("used"),
        });
        (id, decision)
    }

    /// The decision, and for one that also covers the rest of the chat, the point
    /// before the question after which a revocation cancels that.
    async fn wait_for_answer(
        &self,
        id: Uuid,
        tool: &str,
        arguments: Value,
        model_title: Option<String>,
        names: Map<String, Value>,
        session_approvable: bool,
    ) -> (Decision, Option<u64>) {
        let (answer, answered) = oneshot::channel();
        let asked_at = self.grants.asking(&self.session_id);
        let question = Question {
            call: PendingCall {
                id,
                tool: tool.to_string(),
                arguments,
                destructive: is_destructive(tool),
                session_approvable,
                expires_in_seconds: self.timeout.as_secs(),
                model_title,
                names,
            },
            answer,
        };
        if self.questions.send(question).await.is_err() {
            return (Decision::Unavailable, None);
        }
        self.log.begin(Phase::Approval, Some(tool));
        let answer = tokio::select! {
            biased;
            // Stopping the turn denies the open question.
            () = self.stopped() => (Decision::Denied, None),
            answer = tokio::time::timeout(self.timeout, answered) => match answer {
                Ok(Ok(Delivered::Once)) => (Decision::Approved, None),
                Ok(Ok(Delivered::Session)) => (Decision::Approved, Some(asked_at)),
                Ok(Ok(Delivered::Deny)) => (Decision::Denied, None),
                Ok(Err(_)) => (Decision::Unavailable, None),
                Err(_) => (Decision::TimedOut, None),
            },
        };
        self.log.idle();
        answer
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
    presence: Arc<Mutex<Presence>>,
    stop: watch::Sender<bool>,
}

impl<T: Send + 'static> Turn<T> {
    /// Starts a turn of a chat in which nothing is approved in advance.
    #[cfg(test)]
    pub fn start<F, Fut>(session_id: String, timeout: Duration, journal: Journal, work: F) -> Self
    where
        F: FnOnce(Approver) -> Fut,
        Fut: Future<Output = T> + Send + 'static,
    {
        Self::with_grants(session_id, timeout, journal, Grants::default(), work)
    }

    /// Starts `work` with an approver for its tool calls.
    fn with_grants<F, Fut>(
        session_id: String,
        timeout: Duration,
        journal: Journal,
        grants: Grants,
        work: F,
    ) -> Self
    where
        F: FnOnce(Approver) -> Fut,
        Fut: Future<Output = T> + Send + 'static,
    {
        let (sender, questions) = mpsc::channel(1);
        let log = DecisionLog::default();
        let (stop, stopped) = watch::channel(false);
        let presence = Arc::<Mutex<Presence>>::default();
        let approver = Approver {
            grants,
            presence: presence.clone(),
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
            presence,
            stop,
        }
    }
}

/// A client that gives up cancels its turn, as long as nothing was approved.
/// After an approval the turn runs on, so its outcome reaches the session history,
/// but no further change starts, not even one approved for the chat.
impl<T> Drop for Turn<T> {
    fn drop(&mut self) {
        let mut presence = self.presence.lock().expect("turn presence poisoned");
        presence.gone = true;
        if !presence.committed {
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
    answer: oneshot::Sender<Delivered>,
    session_approvable: bool,
}

/// Turns that wait for the user, and the means to stop running ones.
pub(crate) struct Suspended<T> {
    waiting: Arc<Mutex<HashMap<Uuid, Waiting<T>>>>,
    running: Running,
    grants: Grants,
}

type Running = Arc<Mutex<HashMap<String, Vec<(watch::Sender<bool>, DecisionLog)>>>>;

impl<T> Clone for Suspended<T> {
    fn clone(&self) -> Self {
        Self {
            waiting: self.waiting.clone(),
            running: self.running.clone(),
            grants: self.grants.clone(),
        }
    }
}

impl<T> Default for Suspended<T> {
    fn default() -> Self {
        Self {
            waiting: Arc::default(),
            running: Arc::default(),
            grants: Grants::default(),
        }
    }
}

impl<T: Send + 'static> Suspended<T> {
    pub fn grants(&self) -> &Grants {
        &self.grants
    }

    /// Starts a turn that knows what its chat has approved, and can be stopped.
    pub fn start<F, Fut>(
        &self,
        session_id: String,
        timeout: Duration,
        journal: Journal,
        work: F,
    ) -> Turn<T>
    where
        F: FnOnce(Approver) -> Fut,
        Fut: Future<Output = T> + Send + 'static,
    {
        let turn = Turn::with_grants(session_id, timeout, journal, self.grants.clone(), work);
        self.register(&turn);
        turn
    }

    /// Makes a turn reachable by [`Self::stop`] for as long as it runs.
    fn register(&self, turn: &Turn<T>) {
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

    /// How far the session's latest running turn has come.
    pub fn progress(&self, session_id: &str) -> Option<Progress> {
        let running = self.running.lock().expect("turn registry poisoned");
        let (_, log) = running
            .get(session_id)?
            .iter()
            .rev()
            .find(|(stop, _)| !stop.is_closed())?;
        let history = log.0.lock().expect("approval log poisoned");
        let activity = history.activity.as_ref();
        Some(Progress {
            phase: activity.map(|(phase, _, _)| *phase),
            tool: activity.and_then(|(_, tool, _)| tool.clone()),
            seconds: activity.map_or(0, |(_, _, since)| since.elapsed().as_secs()),
            count: history.steps.len(),
            steps: history.steps[history.steps.len().saturating_sub(REPORTED_STEPS)..].to_vec(),
            thinking: history.thinking,
            draft: history.draft.clone(),
        })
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
            .insert(
                id,
                Waiting {
                    turn,
                    answer,
                    session_approvable: call.session_approvable,
                },
            );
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

    /// Delivers the user's answer and returns the turn so the caller can follow
    /// it. A rejected answer leaves the question open. An answer that arrives
    /// after the timeout changes nothing: the call is already denied.
    pub fn answer(
        &self,
        id: Uuid,
        session_id: &str,
        reply: impl Into<Answer>,
    ) -> Result<Turn<T>, Rejected> {
        let reply = reply.into();
        let mut waiting = self.waiting.lock().expect("approval registry poisoned");
        let open = waiting
            .get(&id)
            .filter(|open| open.turn.session_id == session_id)
            .ok_or(Rejected::Unknown)?;
        if reply == Answer::Session && !open.session_approvable {
            return Err(Rejected::OnlyOnce);
        }
        let Waiting { turn, answer, .. } = waiting.remove(&id).ok_or(Rejected::Unknown)?;
        let delivered = match reply {
            Answer::Deny => Delivered::Deny,
            Answer::Once => Delivered::Once,
            Answer::Session => {
                self.grants.offer(session_id);
                Delivered::Session
            }
        };
        // Fails only when the turn has stopped waiting.
        if answer.send(delivered).is_err() {
            self.grants.withdraw(session_id);
        } else if reply != Answer::Deny {
            turn.presence
                .lock()
                .expect("turn presence poisoned")
                .committed = true;
        }
        Ok(turn)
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
        assert!(suspended.answer(first.id, "session", true).is_err());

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
    async fn a_running_turn_reports_what_it_is_doing() {
        let suspended = Suspended::default();
        assert_eq!(suspended.progress("session"), None);
        let (release, mut released) = mpsc::channel::<()>(1);
        let (report, mut reached) = mpsc::channel::<()>(1);
        let turn = suspended.start(
            "session".into(),
            LONG,
            Journal::discard(),
            move |approver| async move {
                approver.asking_model();
                report.send(()).await.unwrap();
                released.recv().await.unwrap();
                approver.ask("repository", "update_titles", json!({})).await;
                approver.running_tool("update_titles");
                report.send(()).await.unwrap();
                released.recv().await.unwrap();
                approver.tool_done("update_titles", true);
                report.send(()).await.unwrap();
                released.recv().await.unwrap();
            },
        );
        let now = || {
            let progress = suspended.progress("session").unwrap();
            let steps: Vec<_> = progress.steps.into_iter().map(|step| step.tool).collect();
            (progress.phase, progress.tool, steps)
        };
        reached.recv().await.unwrap();
        assert_eq!(now(), (Some(Phase::Model), None, vec![]));
        release.send(()).await.unwrap();
        let question = asked(suspended.advance(turn).await);
        let tool = Some("update_titles".to_string());
        assert_eq!(now(), (Some(Phase::Approval), tool.clone(), vec![]));
        let resumed = suspended.answer(question.id, "session", true).unwrap();
        reached.recv().await.unwrap();
        assert_eq!(now(), (Some(Phase::Tool), tool, vec![]));
        release.send(()).await.unwrap();
        reached.recv().await.unwrap();
        assert_eq!(now(), (None, None, vec!["update_titles".to_string()]));
        assert_eq!(suspended.progress("other"), None);
        release.send(()).await.unwrap();
        done(suspended.advance(resumed).await);
        assert_eq!(suspended.progress("session"), None);
    }

    #[tokio::test]
    async fn an_unfinished_answer_belongs_to_its_model_request() {
        let suspended = Suspended::<()>::default();
        let (release, released) = oneshot::channel::<()>();
        let (report, reported) = oneshot::channel::<Approver>();
        let _turn = suspended.start(
            "session".into(),
            LONG,
            Journal::discard(),
            move |approver| async move {
                report.send(approver).unwrap();
                released.await.unwrap();
            },
        );
        let approver = reported.await.unwrap();
        let now = || {
            let progress = suspended.progress("session").unwrap();
            (progress.thinking, progress.draft)
        };
        approver.asking_model();
        approver.model_thinking();
        assert_eq!(now(), (true, String::new()));
        approver.drafting("Ett svar");
        assert_eq!(now(), (false, "Ett svar".to_string()));
        // A call or a new request leaves it behind.
        approver.running_tool("find_models");
        assert_eq!(now(), (false, String::new()));
        approver.drafting("Mer");
        approver.tool_done("find_models", true);
        assert_eq!(now(), (false, String::new()));
        approver.model_thinking();
        approver.asking_model();
        assert_eq!(now(), (false, String::new()));
        // Of a very long answer the end is reported, cut between characters.
        approver.drafting(&format!("{}x", "å".repeat(REPORTED_DRAFT)));
        assert_eq!(now().1, format!("…{}x", "å".repeat(REPORTED_DRAFT / 2 - 1)));
        release.send(()).unwrap();
    }

    #[tokio::test]
    async fn progress_lists_the_latest_calls_and_marks_failed_ones() {
        let suspended = Suspended::<()>::default();
        let (release, released) = oneshot::channel::<()>();
        let (report, reported) = oneshot::channel::<()>();
        let _turn = suspended.start(
            "session".into(),
            LONG,
            Journal::discard(),
            move |approver| async move {
                approver
                    .reporting(async {
                        for index in 0..25 {
                            let result = if index == 24 { Err(()) } else { Ok(()) };
                            let _ = running(&format!("tool_{index}"), async { result }).await;
                        }
                        waiting_for_model(async {
                            report.send(()).unwrap();
                            released.await.unwrap();
                        })
                        .await;
                    })
                    .await;
            },
        );
        reported.await.unwrap();
        let progress = suspended.progress("session").unwrap();
        assert_eq!(progress.phase, Some(Phase::Model));
        assert_eq!((progress.count, progress.steps.len()), (25, REPORTED_STEPS));
        assert_eq!(progress.steps[0].tool, "tool_5");
        assert_eq!(progress.steps.iter().filter(|step| step.failed).count(), 1);
        assert!(progress.steps.last().unwrap().failed);
        // Outside a reporting turn the calls just run.
        assert_eq!(running("tool", async { Ok::<_, ()>(1) }).await, Ok(1));
        release.send(()).unwrap();
    }

    #[tokio::test]
    async fn another_session_cannot_answer() {
        let suspended = Suspended::default();
        let call = asked(
            suspended
                .advance(turn(LONG, vec![("update_titles", json!({}))]))
                .await,
        );
        assert!(suspended.answer(call.id, "other", true).is_err());
        assert!(suspended.answer(Uuid::new_v4(), "session", true).is_err());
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
        assert!(suspended.answer(call.id, "session", true).is_err());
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
        assert!(suspended.answer(call.id, "session", true).is_err());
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

    fn grant(grants: &Grants) {
        let asked_at = grants.asking("session");
        assert!(grants.allow("session", "repository", asked_at));
    }

    /// A turn of the shared registry, asking in `repository` about each call.
    fn chat_turn(
        suspended: &Suspended<Vec<Decision>>,
        journal: Journal,
        calls: Vec<(&'static str, &'static str, Value)>,
    ) -> Turn<Vec<Decision>> {
        suspended.start(
            "session".into(),
            LONG,
            journal,
            move |approver| async move {
                let mut decisions = Vec::new();
                for (repository, tool, arguments) in calls {
                    decisions.push(approver.ask(repository, tool, arguments).await.1);
                }
                decisions
            },
        )
    }

    #[tokio::test]
    async fn an_approval_for_the_session_covers_every_change_in_its_repository() {
        let suspended = Suspended::default();
        let calls = vec![
            ("repository", "update_titles", json!({"title": "refused"})),
            ("repository", "update_titles", json!({"title": "a"})),
            ("repository", "reuse_symbol", json!({})),
            ("repository", "update_titles", json!({"title": "refused"})),
            ("repository", "delete_model", json!({})),
            ("repository", "execute_relation", json!({})),
            ("repository", "create_repository", json!({})),
            ("repository", "a_tool_added_later", json!({})),
            ("other", "update_titles", json!({})),
        ];
        let turn = chat_turn(&suspended, Journal::discard(), calls);
        let refused = asked(suspended.advance(turn).await);
        let resumed = suspended.answer(refused.id, "session", false).unwrap();
        let first = asked(suspended.advance(resumed).await);
        assert!(first.session_approvable);
        assert!(!suspended.grants().is_active("session"));
        let mut step = {
            let resumed = suspended
                .answer(first.id, "session", Answer::Session)
                .unwrap();
            suspended.advance(resumed).await
        };
        assert!(suspended.grants().is_active("session"));
        let mut questions = Vec::new();
        let decisions = loop {
            match step {
                Step::Ask { call, .. } => {
                    questions.push(call.tool.clone());
                    let resumed = suspended.answer(call.id, "session", true).unwrap();
                    step = suspended.advance(resumed).await;
                }
                Step::Done { result, decisions } => {
                    let silent: Vec<_> = decisions
                        .iter()
                        .filter(|record| record.by_session)
                        .map(|record| record.tool.as_str())
                        .collect();
                    assert_eq!(
                        silent,
                        [
                            "reuse_symbol",
                            "delete_model",
                            "execute_relation",
                            "create_repository",
                            "a_tool_added_later"
                        ]
                    );
                    break result.unwrap();
                }
            }
        };
        // Only a call in another repository is asked about.
        assert_eq!(questions, ["update_titles"]);
        // The call refused earlier stays refused.
        assert_eq!(decisions[3], Decision::Denied);
        assert_eq!(decisions[2], Decision::Approved);
    }

    #[tokio::test]
    async fn project_scoped_calls_require_individual_approval_despite_session_grant() {
        let suspended = Suspended::default();
        grant(suspended.grants());
        let turn = suspended.start(
            "session".into(),
            LONG,
            Journal::discard(),
            |approver| async move {
                approver
                    .ask_about(
                        "repository",
                        "create_process_model",
                        json!({}),
                        None,
                        Map::new(),
                        false,
                    )
                    .await
                    .1
            },
        );
        let question = asked(suspended.advance(turn).await);
        assert!(!question.session_approvable);
        assert!(matches!(
            suspended.answer(question.id, "session", Answer::Session),
            Err(Rejected::OnlyOnce)
        ));
        let resumed = suspended.answer(question.id, "session", true).unwrap();
        assert_eq!(done(suspended.advance(resumed).await), Decision::Approved);
    }

    #[tokio::test]
    async fn a_later_turn_follows_the_approval_until_it_is_revoked() {
        let directory = std::env::current_dir()
            .unwrap()
            .join(format!("grant-fixture-{}", Uuid::new_v4()));
        let journal = Journal::in_directory(Some(directory.join("Data")));
        std::fs::create_dir(&directory).unwrap();
        let suspended = Suspended::default();
        let call = ("repository", "update_titles", json!({}));
        let turn = chat_turn(&suspended, journal.clone(), vec![call.clone()]);
        let question = asked(suspended.advance(turn).await);
        let resumed = suspended
            .answer(question.id, "session", Answer::Session)
            .unwrap();
        done(suspended.advance(resumed).await);

        let turn = chat_turn(&suspended, journal.clone(), vec![call.clone()]);
        assert_eq!(done(suspended.advance(turn).await), [Decision::Approved]);

        assert!(suspended.grants().revoke("session"));
        assert!(!suspended.grants().revoke("session"));
        let turn = chat_turn(&suspended, journal, vec![call]);
        asked(suspended.advance(turn).await);

        let written = std::fs::read_to_string(directory.join("Data/approvals.jsonl")).unwrap();
        let entries: Vec<Value> = written
            .lines()
            .map(|line| serde_json::from_str(line).unwrap())
            .collect();
        assert_eq!(entries[0]["sessionApproval"], "granted");
        assert_eq!(entries[0]["asked"], true);
        assert_eq!(entries[1]["sessionApproval"], "used");
        assert_eq!(entries[1]["asked"], false);
        std::fs::remove_dir_all(directory).unwrap();
    }

    #[tokio::test]
    async fn an_abandoned_turn_starts_no_change_approved_for_the_session() {
        let suspended = Suspended::default();
        grant(suspended.grants());
        let (report, reported) = oneshot::channel();
        let (release, released) = oneshot::channel::<()>();
        let (started, running) = oneshot::channel();
        let turn = suspended.start(
            "session".into(),
            LONG,
            Journal::discard(),
            move |approver| async move {
                approver.ask("repository", "update_titles", json!({})).await;
                started.send(()).unwrap();
                released.await.unwrap();
                let decision = approver
                    .ask("repository", "reuse_symbol", json!({}))
                    .await
                    .1;
                report.send(decision).unwrap();
            },
        );
        running.await.unwrap();
        // The client goes away after a change has run without a question.
        drop(turn);
        release.send(()).unwrap();
        assert_eq!(reported.await.unwrap(), Decision::Unavailable);
    }

    #[tokio::test]
    async fn a_stopped_turn_uses_no_approval_for_the_session() {
        let suspended = Suspended::<Decision>::default();
        grant(suspended.grants());
        let (release, released) = oneshot::channel::<()>();
        let turn = suspended.start(
            "session".into(),
            LONG,
            Journal::discard(),
            move |approver| async move {
                approver.accept_stop();
                released.await.unwrap();
                approver
                    .ask("repository", "update_titles", json!({}))
                    .await
                    .1
            },
        );
        // Lets the turn declare that it can be stopped.
        tokio::task::yield_now().await;
        assert!(suspended.stop("session"));
        release.send(()).unwrap();
        let call = suspended.advance(turn).await;
        let decision = match call {
            Step::Ask { call, .. } => {
                let resumed = suspended.answer(call.id, "session", false).unwrap();
                done(suspended.advance(resumed).await)
            }
            Step::Done { result, .. } => result.unwrap(),
        };
        assert_eq!(decision, Decision::Denied);
    }

    #[tokio::test]
    async fn a_revocation_or_stop_cancels_a_grant_still_being_recorded() {
        for stop in [false, true] {
            let suspended = Suspended::default();
            let call = ("repository", "update_titles", json!({}));
            let turn = chat_turn(&suspended, Journal::discard(), vec![call]);
            turn.log.0.lock().unwrap().stoppable = true;
            let question = asked(suspended.advance(turn).await);
            // The answer is delivered, but the turn has not acted on it yet.
            let resumed = suspended
                .answer(question.id, "session", Answer::Session)
                .unwrap();
            if stop {
                assert!(suspended.stop("session"));
            } else {
                assert!(suspended.grants().revoke("session"));
            }
            done(suspended.advance(resumed).await);
            assert!(!suspended.grants().is_active("session"), "stop: {stop}");
            // Nothing is left to revoke.
            assert!(!suspended.grants().revoke("session"), "stop: {stop}");
        }
    }

    #[tokio::test]
    async fn a_revocation_that_overtakes_the_answer_wins() {
        let suspended = Suspended::default();
        let call = ("repository", "update_titles", json!({}));
        let turn = chat_turn(&suspended, Journal::discard(), vec![call]);
        let question = asked(suspended.advance(turn).await);
        // The user chose the session and took it back; the requests swap places.
        suspended.grants().revoke("session");
        let resumed = suspended
            .answer(question.id, "session", Answer::Session)
            .unwrap();
        assert_eq!(done(suspended.advance(resumed).await), [Decision::Approved]);
        assert!(!suspended.grants().is_active("session"));
    }

    #[tokio::test]
    async fn a_change_is_not_made_when_revoked_while_its_approval_is_recorded() {
        let directory = std::env::current_dir()
            .unwrap()
            .join(format!("grant-fixture-{}", Uuid::new_v4()));
        let data = directory.join("Data");
        std::fs::create_dir(&directory).unwrap();
        let journal = Journal::in_directory(Some(data.clone()));
        // Creates the file, which is then locked to hold the next write back.
        journal.append(Map::new()).await.unwrap();
        let file = std::fs::File::open(data.join("approvals.jsonl")).unwrap();
        file.lock().unwrap();
        let suspended = Suspended::default();
        grant(suspended.grants());
        let call = ("repository", "update_titles", json!({}));
        let turn = chat_turn(&suspended, journal, vec![call.clone(), call]);
        let advancing = {
            let suspended = suspended.clone();
            tokio::spawn(async move { suspended.advance(turn).await })
        };
        tokio::time::sleep(Duration::from_millis(200)).await;
        assert!(suspended.grants().revoke("session"));
        file.unlock().unwrap();
        // The same call is asked about instead of being refused for good.
        let question = asked(advancing.await.unwrap());
        let resumed = suspended.answer(question.id, "session", true).unwrap();
        assert_eq!(
            done(suspended.advance(resumed).await),
            [Decision::Denied, Decision::Approved]
        );
        let written = std::fs::read_to_string(data.join("approvals.jsonl")).unwrap();
        assert!(written.contains(r#""outcome":"notExecuted""#));
        std::fs::remove_dir_all(directory).unwrap();
    }

    #[tokio::test]
    async fn an_unrecorded_approval_grants_nothing() {
        let suspended = Suspended::default();
        let call = ("repository", "update_titles", json!({}));
        let turn = chat_turn(&suspended, Journal::in_directory(None), vec![call]);
        let question = asked(suspended.advance(turn).await);
        let resumed = suspended
            .answer(question.id, "session", Answer::Session)
            .unwrap();
        assert_eq!(
            done(suspended.advance(resumed).await),
            [Decision::NotRecorded]
        );
        assert!(!suspended.grants().is_active("session"));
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
