//! When a recording must suspend itself, and whether it may go on by itself afterwards.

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
    /// The rules in this file could not be applied.
    PolicyUnavailable,
}

impl SuspendReason {
    /// Whether recording goes on by itself once the reason is gone. Otherwise the user has
    /// to press Resume.
    pub fn resumes_automatically(self) -> bool {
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

/// Whether keyboard focus is in a secure field, such as one for a password.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SecureFocus {
    Yes,
    No,
    /// The check failed.
    Unknown,
}

/// What a platform adapter saw at one moment. It has no names, titles or content, so
/// nothing about other windows can leave the adapter through it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Surroundings {
    /// Every permission that recording needs is granted.
    pub has_permissions: bool,
    /// The selected window still exists, even if it is minimised or hidden.
    pub window_exists: bool,
    /// Who the active window belongs to, including any menu, sheet or dialog in use.
    pub active_window: WindowOwnership,
    /// In the app of the selected window.
    pub secure_focus: SecureFocus,
    /// Some app has asked macOS to protect what is typed.
    pub secure_input: bool,
}

/// Why recording must not go on, or `None` if it may. `None` as the argument means that
/// the adapter could not look at all.
///
/// Of several reasons, one that needs an explicit Resume always comes first.
pub fn risk(seen: Option<Surroundings>) -> Option<SuspendReason> {
    let Some(seen) = seen else {
        return Some(SuspendReason::PolicyUnavailable);
    };
    // Without permissions, nothing else that was seen can be relied on.
    if !seen.has_permissions {
        Some(SuspendReason::PermissionLost)
    } else if seen.secure_focus == SecureFocus::Yes {
        Some(SuspendReason::SecureField)
    } else if seen.secure_input {
        Some(SuspendReason::SecureInput)
    } else if !seen.window_exists {
        Some(SuspendReason::WindowClosed)
    } else {
        match seen.active_window {
            WindowOwnership::Unselected => Some(SuspendReason::OutsideScope),
            WindowOwnership::Unknown => Some(SuspendReason::UnknownWindow),
            // Matters only here: in other windows nothing is captured anyway.
            WindowOwnership::Selected => (seen.secure_focus == SecureFocus::Unknown)
                .then_some(SuspendReason::PolicyUnavailable),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAFE: Surroundings = Surroundings {
        has_permissions: true,
        window_exists: true,
        active_window: WindowOwnership::Selected,
        secure_focus: SecureFocus::No,
        secure_input: false,
    };

    #[test]
    fn only_a_selected_window_with_every_check_passed_is_safe() {
        use SecureFocus as F;
        use WindowOwnership as W;
        let bools = [true, false];
        for has_permissions in bools {
            for window_exists in bools {
                for active_window in [W::Selected, W::Unselected, W::Unknown] {
                    for secure_focus in [F::Yes, F::No, F::Unknown] {
                        for secure_input in bools {
                            let seen = Surroundings {
                                has_permissions,
                                window_exists,
                                active_window,
                                secure_focus,
                                secure_input,
                            };
                            assert_eq!(risk(Some(seen)).is_none(), seen == SAFE, "{seen:?}");
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn a_reason_that_needs_an_explicit_resume_comes_first() {
        let away = Surroundings {
            active_window: WindowOwnership::Unselected,
            ..SAFE
        };
        assert_eq!(risk(Some(away)), Some(SuspendReason::OutsideScope));
        for seen in [
            Surroundings {
                has_permissions: false,
                ..away
            },
            Surroundings {
                window_exists: false,
                ..away
            },
            Surroundings {
                secure_focus: SecureFocus::Yes,
                ..away
            },
            Surroundings {
                secure_input: true,
                ..away
            },
        ] {
            assert!(
                !risk(Some(seen)).unwrap().resumes_automatically(),
                "{seen:?}"
            );
        }
    }

    #[test]
    fn a_check_that_cannot_run_is_a_risk() {
        assert_eq!(risk(None), Some(SuspendReason::PolicyUnavailable));
        let unknown_focus = Surroundings {
            secure_focus: SecureFocus::Unknown,
            ..SAFE
        };
        assert_eq!(
            risk(Some(unknown_focus)),
            Some(SuspendReason::PolicyUnavailable)
        );
    }
}
