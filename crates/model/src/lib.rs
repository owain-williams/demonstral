//! Workflow model: the canonical, editable representation of a demonstration's
//! goal, ordered steps, parameters and outcomes.
//!
//! Must not depend on GPUI or macOS capture code (enforced by `demonstral-boundaries`).
#![forbid(unsafe_code)]

use std::fmt;

/// Stable identity of an authored step. Never reused within a workflow.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct StepId(pub u32);

impl fmt::Display for StepId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "step-{:03}", self.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn step_ids_are_zero_padded_but_not_truncated() {
        assert_eq!(StepId(3).to_string(), "step-003");
        assert_eq!(StepId(1234).to_string(), "step-1234");
    }
}
