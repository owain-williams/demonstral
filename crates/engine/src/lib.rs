//! Recording engine: orders what the platform adapter observes, after the
//! privacy policy has allowed it.
#![forbid(unsafe_code)]

use demonstral_policy::WindowOwnership;

/// Position of an accepted observation within its session, starting at 1.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct SequenceId(u64);

/// Hands out sequence IDs for observations the policy accepts.
#[derive(Debug, Default)]
pub struct Sequencer {
    last: u64,
}

impl Sequencer {
    /// Returns the next ID, or `None` when the window may not be captured.
    /// A refused observation uses no ID, so the sequence does not reveal it.
    pub fn accept(&mut self, ownership: WindowOwnership) -> Option<SequenceId> {
        if !ownership.may_capture() {
            return None;
        }
        self.last += 1;
        Some(SequenceId(self.last))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accepted_observations_are_numbered_in_order_without_gaps() {
        let mut sequencer = Sequencer::default();
        assert_eq!(
            sequencer.accept(WindowOwnership::Selected),
            Some(SequenceId(1))
        );
        assert_eq!(sequencer.accept(WindowOwnership::Unknown), None);
        assert_eq!(sequencer.accept(WindowOwnership::Unselected), None);
        assert_eq!(
            sequencer.accept(WindowOwnership::TiedToSelected),
            Some(SequenceId(2))
        );
    }
}
