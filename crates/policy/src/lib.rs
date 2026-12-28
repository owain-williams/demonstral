//! Privacy policy: the rules deciding what may be captured, kept and disclosed.
//! Shared by capture, review and export.
//!
//! Must not depend on GPUI or macOS capture code (enforced by `demonstral-boundaries`).
#![forbid(unsafe_code)]

mod exclusion;
mod redaction;
mod surroundings;

pub use exclusion::{App, BUILT_IN, BlockedApp, BlockedApps, BuiltIn, Exclusion};
pub use redaction::{MaskedArea, RedactionRefused, TextRedaction, mask};
pub use surroundings::{Focus, Surroundings, SuspendReason};

/// Who a window belongs to, relative to the source scope the user selected.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WindowOwnership {
    /// The user selected this window.
    Selected,
    /// The window is known to be outside the selection.
    Unselected,
    /// Ownership could not be determined.
    Unknown,
}

impl WindowOwnership {
    /// Fails closed: only a window known to be selected may be captured.
    pub fn permits_capture(self) -> bool {
        self == Self::Selected
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_selected_windows_may_be_captured() {
        assert!(WindowOwnership::Selected.permits_capture());
        assert!(!WindowOwnership::Unselected.permits_capture());
        assert!(!WindowOwnership::Unknown.permits_capture());
    }
}
