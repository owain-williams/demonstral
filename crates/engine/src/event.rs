//! Observed events.

use demonstral_model::{AssetId, EventId};
use serde::{Deserialize, Serialize};

/// One observed interaction. Never edited; authored steps refer to it by ID.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Event {
    pub id: EventId,
    /// Monotonic time since the session started.
    pub at_ms: u64,
    pub action: Action,
    pub evidence: Vec<AssetId>,
}

/// What the user did.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum Action {
    /// The user marked this moment by hand.
    Checkpoint { label: Option<String> },
}

/// Issues event IDs for one session, starting at 1 and never repeating.
#[derive(Debug, Default)]
pub struct EventSequence {
    last: u64,
}

impl EventSequence {
    pub fn next_id(&mut self) -> EventId {
        self.last += 1;
        EventId(self.last)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn event_ids_increase_from_one() {
        let mut sequence = EventSequence::default();
        let first = sequence.next_id();
        let second = sequence.next_id();
        assert_eq!(first.to_string(), "event-001");
        assert!(second > first);
    }
}
