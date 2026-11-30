//! Has the model server read the start of the prompt before the first question
//! needs it.

use std::future::Future;
use std::pin::Pin;
use std::sync::{Arc, Mutex, MutexGuard};

use tokio::task::AbortHandle;

/// The model and thinking setting, which decide the start of the prompt.
pub(crate) type Key = (String, Option<String>);

type Run = Box<dyn FnOnce(Wanted) -> Pin<Box<dyn Future<Output = ()> + Send>> + Send>;

struct Running {
    id: u64,
    key: Key,
    task: AbortHandle,
    /// Cleared by a turn that reads the same start of the prompt itself.
    wanted: bool,
}

#[derive(Default)]
struct State {
    started: u64,
    active_turns: usize,
    running: Option<Running>,
    /// Asked for during a turn; the latest one starts when no turn is left.
    waiting: Option<(Key, Run)>,
}

#[derive(Clone, Default)]
pub(crate) struct Warmups(Arc<Mutex<State>>);

impl std::fmt::Debug for Warmups {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.debug_struct("Warmups").finish_non_exhaustive()
    }
}

/// A local model's answer in progress.
pub(crate) struct Turn(Warmups);

impl Drop for Turn {
    fn drop(&mut self) {
        let mut state = self.0.state();
        state.active_turns -= 1;
        if state.active_turns == 0
            && tokio::runtime::Handle::try_current().is_ok()
            && let Some((key, run)) = state.waiting.take()
        {
            self.0.run(&mut state, key, run);
        }
    }
}

/// Tells a running warm-up whether it is still of use.
pub(crate) struct Wanted {
    warmups: Warmups,
    id: u64,
}

impl Wanted {
    pub fn still(&self) -> bool {
        self.warmups
            .state()
            .running
            .as_ref()
            .is_some_and(|running| running.id == self.id && running.wanted)
    }
}

impl Warmups {
    fn state(&self) -> MutexGuard<'_, State> {
        // Every change leaves the state whole.
        self.0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// Notes an answer from a local model, with the start of the prompt it reads
    /// if that is one a warm-up can prepare. A running warm-up for anything else
    /// is cancelled, since the answer would wait for it.
    pub fn turn(&self, reads: Option<&Key>) -> Turn {
        let mut state = self.state();
        state.active_turns += 1;
        // This answer prepares what a waiting warm-up for it would have.
        if state.waiting.as_ref().map(|(key, _)| key) == reads {
            state.waiting = None;
        }
        match &mut state.running {
            Some(running) if Some(&running.key) == reads => running.wanted = false,
            Some(running) => {
                running.task.abort();
                state.running = None;
            }
            None => {}
        }
        drop(state);
        Turn(self.clone())
    }

    /// Warms up now, or when the answers in progress are done, so that it never
    /// delays them. One already running for the same key goes on; any other is
    /// cancelled.
    pub fn start<F, Fut>(&self, key: Key, run: F)
    where
        F: FnOnce(Wanted) -> Fut + Send + 'static,
        Fut: Future<Output = ()> + Send + 'static,
    {
        let run: Run = Box::new(move |wanted| Box::pin(run(wanted)));
        let mut state = self.state();
        if state.active_turns > 0 {
            state.waiting = Some((key, run));
        } else {
            self.run(&mut state, key, run);
        }
    }

    fn run(&self, state: &mut State, key: Key, run: Run) {
        if let Some(running) = &mut state.running {
            if running.key == key && !running.task.is_finished() {
                running.wanted = true;
                return;
            }
            running.task.abort();
        }
        state.started += 1;
        let wanted = Wanted {
            warmups: self.clone(),
            id: state.started,
        };
        // The task cannot take the lock before it is released by the caller.
        let task = tokio::spawn(run(wanted)).abort_handle();
        state.running = Some(Running {
            id: state.started,
            key,
            task,
            wanted: true,
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::sync::oneshot;

    fn key(model: &str) -> Key {
        (model.into(), None)
    }

    /// Starts a warm-up that reports whether it is still wanted once released,
    /// and nothing if it was cancelled or never run.
    fn start(warmups: &Warmups, model: &str) -> (oneshot::Sender<()>, oneshot::Receiver<bool>) {
        let (release, released) = oneshot::channel::<()>();
        let (report, reported) = oneshot::channel();
        warmups.start(key(model), |wanted| async move {
            let _ = released.await;
            let _ = report.send(wanted.still());
        });
        (release, reported)
    }

    #[tokio::test]
    async fn a_turn_reading_the_same_prompt_ends_the_use_of_a_running_warm_up() {
        let warmups = Warmups::default();
        let (release, reported) = start(&warmups, "a");
        let _turn = warmups.turn(Some(&key("a")));
        release.send(()).unwrap();
        assert_eq!(reported.await, Ok(false));
    }

    #[tokio::test]
    async fn asking_again_after_that_turn_makes_it_wanted_again() {
        let warmups = Warmups::default();
        let (release, reported) = start(&warmups, "a");
        drop(warmups.turn(Some(&key("a"))));
        let (_unused, repeat) = start(&warmups, "a");
        assert!(repeat.await.is_err(), "the running one goes on");
        release.send(()).unwrap();
        assert_eq!(reported.await, Ok(true));
    }

    #[tokio::test]
    async fn a_turn_reading_something_else_cancels_a_running_warm_up() {
        for reads in [Some(key("b")), None] {
            let warmups = Warmups::default();
            let (_release, reported) = start(&warmups, "a");
            let _turn = warmups.turn(reads.as_ref());
            assert!(reported.await.is_err());
        }
    }

    #[tokio::test]
    async fn the_latest_warm_up_asked_for_during_turns_starts_after_them() {
        let warmups = Warmups::default();
        let first = warmups.turn(Some(&key("a")));
        let second = warmups.turn(Some(&key("a")));
        let (_unused, replaced) = start(&warmups, "b");
        let (release, mut reported) = start(&warmups, "c");
        assert!(replaced.await.is_err());
        release.send(()).unwrap();
        drop(first);
        tokio::task::yield_now().await;
        assert_eq!(
            reported.try_recv(),
            Err(oneshot::error::TryRecvError::Empty),
            "a turn is still running"
        );
        drop(second);
        assert_eq!(reported.await, Ok(true));
    }

    #[tokio::test]
    async fn a_turn_makes_a_waiting_warm_up_for_the_same_prompt_pointless() {
        let warmups = Warmups::default();
        let first = warmups.turn(Some(&key("a")));
        let (_unused, waiting) = start(&warmups, "b");
        let second = warmups.turn(Some(&key("b")));
        assert!(waiting.await.is_err());
        drop((first, second));
    }

    #[tokio::test]
    async fn another_setting_replaces_a_running_warm_up() {
        let warmups = Warmups::default();
        let (_first_release, first) = start(&warmups, "a");
        let (release, second) = start(&warmups, "b");
        assert!(first.await.is_err());
        release.send(()).unwrap();
        assert_eq!(second.await, Ok(true));
    }
}
