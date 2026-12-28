//! When a recording must be suspended, and what may end the suspension.

use serde::{Deserialize, Serialize};

use crate::WindowOwnership;

/// Why Demonstral suspended capture. Deliberately generic: it never describes the
/// window or content that caused it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum SuspendReason {
    OutsideScope,
    UnknownWindow,
    PermissionLost,
    WindowClosed,
    SecureField,
    SecureInput,
    /// The checks behind the other reasons could not be made.
    PolicyUnavailable,
}

impl SuspendReason {
    /// Whether recording goes on by itself once the user is back in a selected window.
    /// After anything else the user has to press Resume.
    pub fn resumes_by_itself(self) -> bool {
        match self {
            Self::OutsideScope | Self::UnknownWindow => true,
            Self::PermissionLost
            | Self::WindowClosed
            | Self::SecureField
            | Self::SecureInput
            | Self::PolicyUnavailable => false,
        }
    }
}

/// Whether the control with keyboard focus holds a secure value.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Focus {
    /// Nothing has focus, or something that is not known to be secure.
    Ordinary,
    Secure,
    /// The check failed.
    Unknown,
}

/// What the platform adapter reports about the moment, and all it can report: there is
/// no room here for a name, a title or anything typed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Surroundings {
    /// Every permission that recording needs is granted.
    pub has_permissions: bool,
    /// The selected window still exists, even if it is minimised or hidden.
    pub window_exists: bool,
    /// The active window, including any menu, sheet or dialog in front of it.
    pub active: WindowOwnership,
    /// Focus within the selected app. `Ordinary` while another app is active.
    pub focus: Focus,
    /// Some app has turned on the system's secure input mode.
    pub secure_input: bool,
}

impl Surroundings {
    /// The only surroundings in which anything may be captured.
    pub const SAFE: Self = Self {
        has_permissions: true,
        window_exists: true,
        active: WindowOwnership::Selected,
        focus: Focus::Ordinary,
        secure_input: false,
    };

    /// Why capture must be suspended, or `None` if it may go on. If several reasons apply,
    /// one that needs an explicit Resume comes before one that does not.
    pub fn risk(self) -> Option<SuspendReason> {
        if !self.has_permissions {
            Some(SuspendReason::PermissionLost)
        } else if !self.window_exists {
            Some(SuspendReason::WindowClosed)
        } else if self.focus == Focus::Secure {
            Some(SuspendReason::SecureField)
        } else if self.secure_input {
            Some(SuspendReason::SecureInput)
        } else if !self.active.permits_capture() {
            Some(match self.active {
                WindowOwnership::Unselected => SuspendReason::OutsideScope,
                _ => SuspendReason::UnknownWindow,
            })
        } else if self.focus == Focus::Unknown {
            Some(SuspendReason::PolicyUnavailable)
        } else {
            None
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use SuspendReason as R;

    const SAFE: Surroundings = Surroundings::SAFE;

    #[test]
    fn each_risk_has_its_reason() {
        let with_active = |active| Surroundings { active, ..SAFE };
        let with_focus = |focus| Surroundings { focus, ..SAFE };
        for (surroundings, reason) in [
            (SAFE, None),
            (
                with_active(WindowOwnership::Unselected),
                Some(R::OutsideScope),
            ),
            (
                with_active(WindowOwnership::Unknown),
                Some(R::UnknownWindow),
            ),
            (with_focus(Focus::Secure), Some(R::SecureField)),
            (with_focus(Focus::Unknown), Some(R::PolicyUnavailable)),
            (
                Surroundings {
                    secure_input: true,
                    ..SAFE
                },
                Some(R::SecureInput),
            ),
            (
                Surroundings {
                    window_exists: false,
                    ..SAFE
                },
                Some(R::WindowClosed),
            ),
            (
                Surroundings {
                    has_permissions: false,
                    ..SAFE
                },
                Some(R::PermissionLost),
            ),
        ] {
            assert_eq!(surroundings.risk(), reason, "{surroundings:?}");
        }
    }

    #[test]
    fn being_elsewhere_never_hides_a_risk_that_needs_an_explicit_resume() {
        for active in [WindowOwnership::Unselected, WindowOwnership::Unknown] {
            let away = Surroundings { active, ..SAFE };
            assert!(away.risk().unwrap().resumes_by_itself());
            for worse in [
                Surroundings {
                    has_permissions: false,
                    ..away
                },
                Surroundings {
                    window_exists: false,
                    ..away
                },
                Surroundings {
                    focus: Focus::Secure,
                    ..away
                },
                Surroundings {
                    secure_input: true,
                    ..away
                },
            ] {
                assert!(!worse.risk().unwrap().resumes_by_itself(), "{worse:?}");
            }
        }
    }
}
