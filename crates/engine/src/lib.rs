//! Recording engine: orders observations, correlates evidence and groups events
//! into steps.
//!
//! Must not depend on GPUI or macOS capture code (enforced by `demonstral-boundaries`).
#![forbid(unsafe_code)]

use std::fmt;

/// Position of an observed event within its session. Later events compare greater.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct EventId(u64);

impl fmt::Display for EventId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "event-{:03}", self.0)
    }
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
