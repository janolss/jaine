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

/// Tells a worker that it should wrap up. It is only checked between calls: a write
/// that was sent is always awaited.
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
                "Ingen agent är konfigurerad för IMS-körningar i den här JAIne-installationen.",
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
    let engine = Arc::new(Engine::new(store, data.to_path_buf(), Arc::new(Unavailable)));
    engines.push((data.to_path_buf(), engine.clone()));
    Ok(engine)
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
        let view = match self.store.view(run_id) {
            Ok(Some(view)) => view,
            _ => return,
        };
        match view.state {
            RunState::Queued => match self.store.claim(run_id) {
                Ok(epoch) => self.spawn(run_id, epoch, Mode::Fresh),
                Err(error) => tracing::warn!(%error, "could not claim a queued IMS run"),
            },
            RunState::Running => match self.store.current_epoch(run_id) {
                Ok(epoch) => self.spawn(run_id, epoch, Mode::Continue),
                Err(_) => {}
            },
            RunState::Reconciling => match self.store.current_epoch(run_id) {
                Ok(epoch) => self.spawn(run_id, epoch, Mode::Reconcile),
                Err(_) => {}
            },
            RunState::Stopping => {
                self.cancel_workers(run_id);
                let engine = self.clone();
                let run_id = run_id.to_owned();
                tokio::spawn(async move { engine.settle_stop(&run_id).await });
            }
            RunState::Stopped | RunState::Blocked | RunState::Completed | RunState::WaitingForDecision => {
                self.cancel_workers(run_id);
            }
        }
    }

    fn cancel_workers(&self, run_id: &str) {
        if let Some(worker) = self.workers.lock().expect("workers lock").remove(run_id) {
            worker.cancel.cancel();
        }
    }

    fn spawn(self: &Arc<Self>, run_id: &str, epoch: i64, mode: Mode) {
        let cancel = Arc::new(Cancel::default());
        {
            let mut workers = self.workers.lock().expect("workers lock");
            if workers.get(run_id).is_some_and(|w| w.epoch == epoch) {
                return;
            }
            if let Some(old) = workers.insert(
                run_id.to_owned(),
                Worker {
                    epoch,
                    cancel: cancel.clone(),
                },
            ) {
                old.cancel.cancel();
            }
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
        tokio::spawn(async move {
            let task = tokio::spawn(factory.start(job));
            let panicked = task.await.is_err();
            engine.worker_ended(&run_id, epoch, panicked);
        });
    }

    /// An agent that returns while its run is still `running` has not finished it.
    fn worker_ended(&self, run_id: &str, epoch: i64, panicked: bool) {
        {
            let mut workers = self.workers.lock().expect("workers lock");
            if workers.get(run_id).is_some_and(|w| w.epoch == epoch) {
                workers.remove(run_id);
            }
        }
        let Ok(Some(view)) = self.store.view(run_id) else { return };
        if self.store.current_epoch(run_id).ok() != Some(epoch) {
            return;
        }
        if matches!(view.state, RunState::Running | RunState::Reconciling) {
            let why = if panicked {
                "Agenten avslutades oväntat."
            } else {
                "Agenten avslutades utan att slutföra, blockera eller begära ett beslut."
            };
            let _ = self.store.block(run_id, epoch, why, json!({"panicked": panicked}));
        }
    }

    async fn settle_stop(&self, run_id: &str) {
        let grace = *self.grace.lock().expect("grace lock");
        let deadline = tokio::time::Instant::now() + grace;
        loop {
            let give_up = tokio::time::Instant::now() >= deadline;
            let store = self.store.clone();
            let id = run_id.to_owned();
            let settled = tokio::task::spawn_blocking(move || store.settle_stop(&id, give_up)).await;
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
