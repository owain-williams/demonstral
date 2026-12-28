//! Exporter: turns a reviewed workflow into a deterministic, portable bundle.
//!
//! Must not depend on GPUI or macOS capture code (enforced by `demonstral-boundaries`).
#![forbid(unsafe_code)]

use demonstral_model::StepId;

/// Which side of an interaction a screenshot shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Moment {
    Before,
    After,
}

/// Path of a step's screenshot, relative to the bundle root.
pub fn screenshot_path(step: StepId, moment: Moment) -> String {
    let suffix = match moment {
        Moment::Before => "before",
        Moment::After => "after",
    };
    format!("screenshots/{step}-{suffix}.png")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn screenshot_paths_follow_the_step_id() {
        assert_eq!(
            screenshot_path(StepId(3), Moment::Before),
            "screenshots/step-003-before.png"
        );
        assert_eq!(
            screenshot_path(StepId(3), Moment::After),
            "screenshots/step-003-after.png"
        );
    }
}
