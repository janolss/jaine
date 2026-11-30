//! Has the model server read the start of the prompt before the first question
//! needs it.

use std::future::Future;
use std::sync::{Arc, Mutex, MutexGuard};

use tokio::task::AbortHandle;

/// The model and thinking setting, which decide the start of the prompt.
pub(crate) type Key = (String, Option<String>);

#[derive(Default)]
struct State {
    turns_started: u64,
    active_turns: usize,
    current: Option<(Key, AbortHandle)>,
}

#[derive(Clone, Default)]
pub(crate) struct Warmups(Arc<Mutex<State>>);

/// A chat turn in progress.
pub(crate) struct Turn(Warmups);

impl Drop for Turn {
    fn drop(&mut self) {
        self.0.state().active_turns -= 1;
    }
}

/// Tells a running warm-up whether it is still of use.
pub(crate) struct Wanted {
    warmups: Warmups,
    turns_started: u64,
}

impl Wanted {
    /// A turn that has started since reads the prompt itself.
    pub fn still(&self) -> bool {
        self.warmups.state().turns_started == self.turns_started
    }
}

impl Warmups {
    fn state(&self) -> MutexGuard<'_, State> {
        // Every change leaves the state whole.
        self.0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    pub fn turn(&self) -> Turn {
        let mut state = self.state();
        state.turns_started += 1;
        state.active_turns += 1;
        drop(state);
        Turn(self.clone())
    }

    /// Starts a warm-up unless a turn is in progress, which it would delay. One
    /// already running for the same key goes on; any other is cancelled. Returns
    /// whether a warm-up for the key is now running.
    pub fn start<F, Fut>(&self, key: Key, run: F) -> bool
    where
        F: FnOnce(Wanted) -> Fut,
        Fut: Future<Output = ()> + Send + 'static,
    {
        let mut state = self.state();
        if state.active_turns > 0 {
            return false;
        }
        if let Some((running, task)) = &state.current {
            if *running == key && !task.is_finished() {
                return true;
            }
            task.abort();
        }
        let wanted = Wanted {
            warmups: self.clone(),
            turns_started: state.turns_started,
        };
        // The task cannot take the lock before it is released here.
        let task = tokio::spawn(run(wanted)).abort_handle();
        state.current = Some((key, task));
        true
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
    /// and nothing if it was cancelled.
    fn start(
        warmups: &Warmups,
        model: &str,
    ) -> (bool, oneshot::Sender<()>, oneshot::Receiver<bool>) {
        let (release, released) = oneshot::channel::<()>();
        let (report, reported) = oneshot::channel();
        let running = warmups.start(key(model), |wanted| async move {
            let _ = released.await;
            let _ = report.send(wanted.still());
        });
        (running, release, reported)
    }

    #[tokio::test]
    async fn a_turn_ends_the_use_of_a_running_warm_up() {
        let warmups = Warmups::default();
        let (running, release, reported) = start(&warmups, "a");
        assert!(running);
        let turn = warmups.turn();
        release.send(()).unwrap();
        assert_eq!(reported.await, Ok(false));
        // Nothing starts while the turn runs.
        let (running, _release, reported) = start(&warmups, "a");
        assert!(!running);
        assert!(reported.await.is_err());
        drop(turn);
        let (running, release, reported) = start(&warmups, "a");
        assert!(running);
        release.send(()).unwrap();
        assert_eq!(reported.await, Ok(true));
    }

    #[tokio::test]
    async fn only_another_setting_replaces_a_running_warm_up() {
        let warmups = Warmups::default();
        let (_, first_release, first) = start(&warmups, "a");
        // The same one goes on and the repeat never runs.
        let (running, _release, repeat) = start(&warmups, "a");
        assert!(running);
        assert!(repeat.await.is_err());
        let (running, second_release, second) = start(&warmups, "b");
        assert!(running);
        assert!(first.await.is_err(), "the replaced warm-up is cancelled");
        drop(first_release);
        second_release.send(()).unwrap();
        assert_eq!(second.await, Ok(true));
    }
}
