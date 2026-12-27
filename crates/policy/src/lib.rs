//! Privacy policy: decides what may be captured. It fails closed, so anything
//! not positively known to be in scope is refused.
#![forbid(unsafe_code)]

/// How a window relates to the windows the user selected.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WindowOwnership {
    Selected,
    /// A menu, sheet or dialog reliably tied to a selected window.
    TiedToSelected,
    Unselected,
    /// The platform could not establish which window this is.
    Unknown,
}

impl WindowOwnership {
    pub fn may_capture(self) -> bool {
        match self {
            Self::Selected | Self::TiedToSelected => true,
            Self::Unselected | Self::Unknown => false,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_windows_known_to_be_in_scope_may_be_captured() {
        assert!(WindowOwnership::Selected.may_capture());
        assert!(WindowOwnership::TiedToSelected.may_capture());
        assert!(!WindowOwnership::Unselected.may_capture());
        assert!(!WindowOwnership::Unknown.may_capture());
    }
}
