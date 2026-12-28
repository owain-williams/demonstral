//! When a recording started, paused, resumed and stopped.

use serde::{Deserialize, Serialize};

use crate::{PauseReason, SessionAction};

/// A change to the recording itself. It says nothing about what was on screen.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Lifecycle {
    /// Monotonic time since the session started.
    pub at_ms: u64,
    pub change: Change,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Change {
    Started,
    Paused(PauseReason),
    Resumed,
    Stopped,
}

impl Change {
    /// What to record for an action. `None` if it is not part of a recording's timing.
    pub fn from_action(action: SessionAction) -> Option<Self> {
        match action {
            SessionAction::Start => Some(Self::Started),
            SessionAction::Pause => Some(Self::Paused(PauseReason::Manual)),
            SessionAction::Suspend(reason) => Some(Self::Paused(PauseReason::Suspended(reason))),
            SessionAction::Resume => Some(Self::Resumed),
            SessionAction::Stop => Some(Self::Stopped),
            _ => None,
        }
    }
}

/// A stretch in which nothing was observed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Gap {
    pub start_ms: u64,
    /// `None` if the recording was interrupted during the gap.
    pub end_ms: Option<u64>,
    pub reason: PauseReason,
}

/// The gaps in a recording, in order. Each runs from a pause to the next change, so if the
/// reason changes there are two, one straight after the other.
pub fn gaps(lifecycle: &[Lifecycle]) -> Vec<Gap> {
    lifecycle
        .iter()
        .enumerate()
        .filter_map(|(index, entry)| match entry.change {
            Change::Paused(reason) => Some(Gap {
                start_ms: entry.at_ms,
                end_ms: lifecycle.get(index + 1).map(|next| next.at_ms),
                reason,
            }),
            _ => None,
        })
        .collect()
}
