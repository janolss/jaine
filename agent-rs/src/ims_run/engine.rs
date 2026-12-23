//! Runs live here, on the server: a worker task per active run, started after the
//! store has committed the state that calls for it, and replaced (never joined) when
//! a command changes the run's epoch. A closed tab or a missed poll stops nothing.

use std::collections::HashMap;
use std::future::Future;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

use serde_json::json;
use tokio::sync::Notify;

use super::store::{self, Store};
use super::{RunState, RunView, StoreError};

/// How long a stop waits for calls already sent before they count as unknown.
pub(crate) const STOP_GRACE: Duration = Duration::from_secs(30);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Mode {
    /// First start of a run.
    Fresh,
    /// After an approval or a requested change: carry on from the decision.
    Continue,
    /// After resume: verify state and settle unknown writes before any new work.
    Reconcile,
}

/// Cancels provider and read waits. A write that was sent remains in the journal
/// while the worker waits for its outcome.
#[derive(Default)]
pub(crate) struct Cancel {
    flag: AtomicBool,
    notify: Notify,
}

impl Cancel {
    pub(crate) fn cancel(&self) {
        self.flag.store(true, Ordering::SeqCst);
        self.notify.notify_waiters();
    }

    pub(crate) fn is_cancelled(&self) -> bool {
        self.flag.load(Ordering::SeqCst)
    }

    pub(crate) async fn cancelled(&self) {
        loop {
            let waiting = self.notify.notified();
            if self.is_cancelled() {
                return;
            }
            waiting.await;
        }
    }
}

pub(crate) struct Job {
    pub(crate) store: Arc<Store>,
    pub(crate) data: PathBuf,
    pub(crate) run_id: String,
    pub(crate) epoch: i64,
    pub(crate) mode: Mode,
    pub(crate) cancel: Arc<Cancel>,
}

pub(crate) type BoxFuture = Pin<Box<dyn Future<Output = ()> + Send>>;

/// Starts the agent for one run. The production factory drives the provider loop; tests
/// use a scripted agent. Whatever it does, it ends by completing, blocking or asking for
/// a decision; the engine blocks the run if it does not.
pub(crate) trait AgentFactory: Send + Sync {
    fn start(&self, job: Job) -> BoxFuture;
}

/// Used until a real agent is configured: the run is blocked, readably.
struct Unavailable;

impl AgentFactory for Unavailable {
    fn start(&self, job: Job) -> BoxFuture {
        Box::pin(async move {
            let _ = job.store.block(
                &job.run_id,
                job.epoch,
                "Installationen kan inte köra IMS.",
                json!({}),
            );
        })
    }
}

struct Worker {
    epoch: i64,
    cancel: Arc<Cancel>,
}

pub(crate) struct Engine {
    pub(crate) store: Arc<Store>,
    data: PathBuf,
    factory: Mutex<Arc<dyn AgentFactory>>,
    /// A factory set on purpose (tests, embedding) is not replaced by the default.
    explicit: AtomicBool,
    workers: Mutex<HashMap<String, Worker>>,
    grace: Mutex<Duration>,
}

type Registry = Mutex<Vec<(PathBuf, Arc<Engine>)>>;

fn registry() -> &'static Registry {
    static ENGINES: OnceLock<Registry> = OnceLock::new();
    ENGINES.get_or_init(Default::default)
}

/// The engine of a user data directory. The first call also runs the start-up check:
/// runs that were active when the server last stopped wait for `resume`.
pub(crate) fn for_data(data: &Path) -> Result<Arc<Engine>, StoreError> {
    let mut engines = registry()
        .lock()
        .map_err(|_| StoreError::Storage("poisoned".into()))?;
    if let Some((_, engine)) = engines.iter().find(|(path, _)| path == data) {
        return Ok(engine.clone());
    }
    let store = store::for_data(data)?;
    store.recover_on_start()?;
    remove_leftovers_of_deleted_projects(&store, data);
    let engine = Arc::new(Engine::new(
        store,
        data.to_path_buf(),
        Arc::new(Unavailable),
    ));
    engines.push((data.to_path_buf(), engine.clone()));
    Ok(engine)
}

/// Removes what projects that no longer exist left behind: their runs, their source manifests
/// and the locks of their repositories, and the folder of the retired IMS workflow. The
/// folders users pointed at are never touched. If the project list cannot be read nothing is
/// removed, so a faulty read can never look like "every project is gone".
pub(crate) fn remove_leftovers_of_deleted_projects(store: &Store, data: &Path) {
    let Ok(entries) = std::fs::read_dir(data.join("projects")) else {
        return;
    };
    let mut projects = std::collections::HashSet::new();
    for entry in entries {
        let Ok(entry) = entry else { return };
        let name = entry.file_name().to_string_lossy().into_owned();
        if let Some(id) = name
            .strip_suffix(".json")
            .and_then(|stem| uuid::Uuid::parse_str(stem).ok())
        {
            projects.insert(id.to_string());
        }
    }
    let mut removed_runs = 0;
    for project in store.project_ids_with_runs().unwrap_or_default() {
        if !projects.contains(&project) {
            removed_runs += store.delete_project_runs(&project).unwrap_or(0);
        }
    }
    let mut removed_dirs = 0;
    for root in ["ims-sources", "ims-operation-locks"] {
        let Ok(entries) = std::fs::read_dir(data.join(root)) else {
            continue;
        };
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            let id = name.strip_suffix(".lock").unwrap_or(&name);
            if uuid::Uuid::parse_str(id).is_ok() && !projects.contains(id) {
                let path = entry.path();
                let gone = match std::fs::symlink_metadata(&path) {
                    Ok(meta) if meta.is_dir() => std::fs::remove_dir_all(&path).is_ok(),
                    Ok(_) => std::fs::remove_file(&path).is_ok(),
                    Err(_) => false,
                };
                removed_dirs += usize::from(gone);
            }
        }
    }
    let workflows = data.join("ims-workflows");
    if workflows.is_dir() && std::fs::remove_dir_all(&workflows).is_ok() {
        removed_dirs += 1;
    }
    if removed_runs > 0 || removed_dirs > 0 {
        tracing::info!(
            removed_runs,
            removed_dirs,
            "removed what deleted projects left behind"
        );
    }
}

impl Engine {
    pub(crate) fn new(store: Arc<Store>, data: PathBuf, factory: Arc<dyn AgentFactory>) -> Self {
        Self {
            store,
            data,
            factory: Mutex::new(factory),
            explicit: AtomicBool::new(false),
            workers: Mutex::new(HashMap::new()),
            grace: Mutex::new(STOP_GRACE),
        }
    }

    pub(crate) fn set_factory(&self, factory: Arc<dyn AgentFactory>) {
        *self.factory.lock().expect("factory lock") = factory;
        self.explicit.store(true, Ordering::SeqCst);
    }

    /// The production agent, unless one was set on purpose.
    pub(crate) fn set_default_factory(&self, factory: Arc<dyn AgentFactory>) {
        if !self.explicit.load(Ordering::SeqCst) {
            *self.factory.lock().expect("factory lock") = factory;
        }
    }

    #[cfg(test)]
    pub(crate) fn set_grace(&self, grace: Duration) {
        *self.grace.lock().expect("grace lock") = grace;
    }

    /// Acts on the run's committed state. Idempotent: calling it twice starts one worker.
    pub(crate) fn dispatch(self: &Arc<Self>, run_id: &str) {
        let mut workers = self.workers.lock().expect("workers lock");
        let Ok((state, epoch)) = self.store.worker_state(run_id) else {
            return;
        };
        let (epoch, mode) = match state {
            RunState::Queued => match self.store.claim(run_id) {
                Ok(epoch) => (epoch, Mode::Fresh),
                Err(error) => {
                    tracing::debug!(%error, "could not claim a queued IMS run");
                    return;
                }
            },
            RunState::Running => (epoch, Mode::Continue),
            RunState::Reconciling => (epoch, Mode::Reconcile),
            RunState::Stopping
            | RunState::Stopped
            | RunState::Blocked
            | RunState::Completed
            | RunState::WaitingForDecision => {
                if let Some(worker) = workers.remove(run_id) {
                    worker.cancel.cancel();
                }
                if state == RunState::Stopping {
                    let engine = self.clone();
                    let run_id = run_id.to_owned();
                    tokio::spawn(async move { engine.settle_stop(&run_id, epoch).await });
                }
                return;
            }
        };
        if workers
            .get(run_id)
            .is_some_and(|worker| worker.epoch == epoch)
        {
            return;
        }
        let cancel = Arc::new(Cancel::default());
        if let Some(old) = workers.insert(
            run_id.to_owned(),
            Worker {
                epoch,
                cancel: cancel.clone(),
            },
        ) {
            old.cancel.cancel();
        }
        let job = Job {
            store: self.store.clone(),
            data: self.data.clone(),
            run_id: run_id.to_owned(),
            epoch,
            mode,
            cancel,
        };
        let factory = self.factory.lock().expect("factory lock").clone();
        let engine = self.clone();
        let run_id = run_id.to_owned();
        let working = crate::awake::Working::new(&self.data);
        tokio::spawn(async move {
            // Released when the run stops working: done, stopped, blocked or asking.
            let _working = working;
            let task = tokio::spawn(factory.start(job));
            let panicked = task.await.is_err();
            engine.worker_ended(&run_id, epoch, panicked);
        });
    }

    /// An agent that returns while its run is still `running` has not finished it.
    fn worker_ended(&self, run_id: &str, epoch: i64, panicked: bool) {
        let mut workers = self.workers.lock().expect("workers lock");
        if !workers
            .get(run_id)
            .is_some_and(|worker| worker.epoch == epoch)
        {
            return;
        }
        workers.remove(run_id);
        let Ok((state, current_epoch)) = self.store.worker_state(run_id) else {
            return;
        };
        if current_epoch == epoch && matches!(state, RunState::Running | RunState::Reconciling) {
            let why = if panicked {
                "Körningen avbröts oväntat."
            } else {
                "AI-modellen slutade utan resultat, fråga eller hinder."
            };
            let _ = self
                .store
                .block(run_id, epoch, why, json!({"panicked": panicked}));
        }
    }

    async fn settle_stop(&self, run_id: &str, epoch: i64) {
        let grace = *self.grace.lock().expect("grace lock");
        let deadline = tokio::time::Instant::now() + grace;
        loop {
            let give_up = tokio::time::Instant::now() >= deadline;
            let store = self.store.clone();
            let id = run_id.to_owned();
            let settled = tokio::task::spawn_blocking(move || {
                store.settle_stop_for_epoch(&id, Some(epoch), give_up)
            })
            .await;
            match settled {
                Ok(Ok((_, true))) => return,
                Ok(Ok((_, false))) if !give_up => {
                    tokio::time::sleep(Duration::from_millis(50)).await;
                }
                _ => return,
            }
        }
    }
}

pub(crate) fn view_is_active(view: &RunView) -> bool {
    matches!(
        view.state,
        RunState::Queued | RunState::Running | RunState::Reconciling | RunState::Stopping
    )
}
