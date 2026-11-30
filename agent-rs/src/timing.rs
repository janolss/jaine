//! Where the time of a chat turn goes, for debug logging. Names and numbers only.

use std::time::Instant;

/// Enable with `RUST_LOG=info,jaine_agent::timing=debug`.
pub(crate) const TARGET: &str = "jaine_agent::timing";

/// The moments of one operation, as milliseconds after its start.
pub(crate) struct Timing {
    started: Instant,
    marks: Vec<(String, u128)>,
}

impl Timing {
    pub fn start() -> Self {
        Self {
            started: Instant::now(),
            marks: Vec::new(),
        }
    }

    /// Notes the first time something happens. Names can come from another
    /// process, so only short plain ones are kept.
    pub fn mark(&mut self, name: &str) {
        let plain = name.len() <= 64
            && name
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || b"._-".contains(&byte));
        if plain && self.marks.len() < 40 && !self.marks.iter().any(|(seen, _)| seen == name) {
            self.marks
                .push((name.to_owned(), self.started.elapsed().as_millis()));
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
    fn marks_keep_first_plain_names_only() {
        let mut timing = Timing::start();
        for name in [
            "session.idle",
            "session.idle",
            "bad name\n",
            &"x".repeat(65),
        ] {
            timing.mark(name);
        }
        let summary = timing.summary();
        assert!(summary.starts_with("session.idle="), "{summary}");
        assert!(!summary.contains(' '), "{summary}");
        for index in 0..100 {
            timing.mark(&format!("mark-{index}"));
        }
        assert_eq!(timing.summary().split(' ').count(), 40);
    }
}
