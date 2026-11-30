//! Where the time of a chat turn goes, for debug logging. Names and numbers only.

use std::time::Instant;

/// Enable with `RUST_LOG=info,jaine_agent::timing=debug`.
pub(crate) const TARGET: &str = "jaine_agent::timing";

/// The moments of one operation, as milliseconds after its start.
pub(crate) struct Timing {
    started: Instant,
    marks: Vec<(String, u128)>,
    events: usize,
}

const MAX_EVENTS: usize = 40;

impl Timing {
    pub fn start() -> Self {
        Self {
            started: Instant::now(),
            marks: Vec::new(),
            events: 0,
        }
    }

    /// Notes a phase the first time it is reached.
    pub fn mark(&mut self, name: &str) {
        if !self.marks.iter().any(|(seen, _)| seen == name) {
            self.marks
                .push((name.to_owned(), self.started.elapsed().as_millis()));
        }
    }

    /// Notes the first of each kind of event. The names come from another
    /// process, so only a limited number of short plain ones are kept.
    pub fn event(&mut self, name: &str) {
        let plain = name.len() <= 64
            && name
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || b"._-".contains(&byte));
        if plain && self.events < MAX_EVENTS {
            let before = self.marks.len();
            self.mark(name);
            self.events += self.marks.len() - before;
        }
    }

    pub fn elapsed_ms(&self) -> u128 {
        self.started.elapsed().as_millis()
    }

    /// The marks in order, for one log line.
    pub fn summary(&self) -> String {
        self.marks
            .iter()
            .map(|(name, ms)| format!("{name}={ms}"))
            .collect::<Vec<_>>()
            .join(" ")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn events_are_limited_plain_names_and_never_crowd_out_phases() {
        let mut timing = Timing::start();
        for name in [
            "session.idle",
            "session.idle",
            "bad name\n",
            &"x".repeat(65),
        ] {
            timing.event(name);
        }
        let summary = timing.summary();
        assert!(summary.starts_with("session.idle="), "{summary}");
        assert!(!summary.contains(' '), "{summary}");
        for index in 0..100 {
            timing.event(&format!("event-{index}"));
        }
        timing.mark("closed");
        let summary = timing.summary();
        assert_eq!(summary.split(' ').count(), MAX_EVENTS + 1);
        assert!(summary.contains(" closed="), "{summary}");
    }
}
