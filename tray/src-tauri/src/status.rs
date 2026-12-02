//! What the tray shows about the agent, and when to notify.

use serde::Serialize;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Phase {
    /// The agent has been started but does not answer yet.
    Starting,
    /// The agent runs but modelM8 waits for a 2c8 address and key.
    AwaitingKey,
    Running,
    /// The agent runs but modelM8 is not connected to 2c8.
    Disconnected,
    /// The agent process ended or could not be started.
    Failed,
}

impl Phase {
    pub fn label(self) -> &'static str {
        match self {
            Phase::Starting => "Startar…",
            Phase::AwaitingKey => "Väntar på 2c8-inställningar",
            Phase::Running => "Körs",
            Phase::Disconnected => "2c8 är inte ansluten",
            Phase::Failed => "Agenten körs inte",
        }
    }

    fn is_trouble(self) -> bool {
        matches!(self, Phase::Disconnected | Phase::Failed)
    }
}

/// Maps the state names of `GET /v1/settings` (`twoC8.state`).
pub fn phase_from_state(state: Option<&str>, connected: bool) -> Phase {
    match state {
        Some("awaiting_key") => Phase::AwaitingKey,
        Some("failed") => Phase::Failed,
        Some("disconnected" | "stopping" | "stopped") => Phase::Disconnected,
        _ if connected => Phase::Running,
        Some("running") => Phase::Running,
        _ => Phase::Starting,
    }
}

/// A notification is sent when a working agent gets into trouble, and when it
/// is working again. Restarts (`Starting`) and the wait for a key are silent.
pub fn notification(previous: Phase, next: Phase) -> Option<(&'static str, &'static str)> {
    if previous == Phase::Running && next.is_trouble() {
        return Some((
            "JAIne",
            match next {
                Phase::Failed => "Agenten har slutat köra.",
                _ => "JAIne har tappat anslutningen till 2c8.",
            },
        ));
    }
    if previous.is_trouble() && next == Phase::Running {
        return Some(("JAIne", "JAIne fungerar igen."));
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_agent_states_are_mapped() {
        assert_eq!(
            phase_from_state(Some("awaiting_key"), false),
            Phase::AwaitingKey
        );
        assert_eq!(phase_from_state(Some("running"), true), Phase::Running);
        assert_eq!(phase_from_state(Some("failed"), false), Phase::Failed);
        assert_eq!(
            phase_from_state(Some("stopped"), false),
            Phase::Disconnected
        );
        assert_eq!(phase_from_state(None, false), Phase::Starting);
    }

    #[test]
    fn only_trouble_and_recovery_are_notified() {
        assert!(notification(Phase::Running, Phase::Failed).is_some());
        assert!(notification(Phase::Running, Phase::Disconnected).is_some());
        assert!(notification(Phase::Failed, Phase::Running).is_some());
        assert!(notification(Phase::Running, Phase::Starting).is_none());
        assert!(notification(Phase::Starting, Phase::Running).is_none());
        assert!(notification(Phase::AwaitingKey, Phase::Running).is_none());
        assert!(notification(Phase::Failed, Phase::Failed).is_none());
    }
}
