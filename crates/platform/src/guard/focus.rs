//! Which control of the selected window has the keyboard focus.
//!
//! Reads the role, label and bounds of that one control, like a lookup of a click does. What a
//! field contains is never read, and neither is anything about the keyboard, so nothing here can
//! tell whether something was typed.

use std::time::Instant;

use demonstral_engine::Target;
use demonstral_policy::{Focus, Surroundings};
use objc2::rc::autoreleasepool;
use objc2_application_services::AXError;

use super::{
    Guard, Watch,
    look::{Controls, PAGES},
    tie::NoPath,
};
use crate::accessibility::Secure;

/// The roles of controls in which text is entered. A text area that is read-only is among them,
/// because telling it apart takes asking about its value.
const TEXT: [&str; 6] = [
    "AXComboBox",
    "AXDateField",
    "AXDateTimeArea",
    "AXTextArea",
    "AXTextField",
    "AXTimeField",
];

/// The result of looking at the focus.
#[derive(Clone, Debug, PartialEq)]
pub enum Focused {
    /// It is where it was at the last look.
    Unchanged,
    /// Nothing has it, or nothing that is known to be a control of the selected window.
    Nowhere,
    /// Nothing may be captured, for the reason that these surroundings give.
    Unsafe(Surroundings),
    /// It could not be found out. The next look tries again.
    Unchecked,
    /// It is at another control than at the last look, and that is not a secure field.
    Moved {
        /// When it was seen there.
        at: Instant,
        /// The selected window, by its ID.
        window: u32,
        /// Its title.
        title: Option<String>,
        target: Target,
        /// Whether text can be entered there.
        is_text_entry: bool,
        /// This is the first look since the user came to this window, so the focus may have been
        /// there before.
        is_arrival: bool,
    },
}

/// Why nothing is said about a control.
enum Refused {
    Unsafe(Surroundings),
    Unchecked,
}

impl Guard {
    /// Looks at where the focus is. Call it only while that may be observed. Waits for the
    /// selected app to answer.
    pub fn focused(&mut self) -> Focused {
        autoreleasepool(|_| self.0.focused())
    }

    /// Has the next look report the control that has the focus, even if it was reported before.
    pub fn forget_focus(&mut self) {
        self.0.forget_focus();
    }
}

impl<S: Controls> Watch<S> {
    /// The control that has the focus and what is known about it, before it is certain that it
    /// may be captured. An error if there is nothing more to find out.
    pub(super) fn seek_focused(&mut self) -> Result<(S::Element, Focused), Box<Focused>> {
        let control = self.source.focused_element();
        let at = Instant::now();
        let control = match control {
            Ok(control) => control,
            Err(AXError::NoValue) => {
                self.last_focused = None;
                return Err(Focused::Nowhere.into());
            }
            Err(AXError::APIDisabled) => {
                return Err(Box::new(Focused::Unsafe(Surroundings {
                    has_permissions: false,
                    ..Surroundings::SAFE
                })));
            }
            Err(_) => return Err(Focused::Unchecked.into()),
        };
        if self.last_focused.as_ref() == Some(&control) {
            return Err(Focused::Unchanged.into());
        }
        let found = match self.describe_focused(&control, at) {
            Ok(found) => found,
            Err(Refused::Unsafe(surroundings)) => Focused::Unsafe(surroundings),
            Err(Refused::Unchecked) => Focused::Unchecked,
        };
        Ok((control, found))
    }

    /// An error if the next look has to ask about it again.
    fn describe_focused(&mut self, control: &S::Element, at: Instant) -> Result<Focused, Refused> {
        // Before anything else is asked about it.
        self.require_ordinary(control)?;
        let windows = self.source.on_screen_windows();
        let Some(selected) = self.selected(&windows) else {
            return Err(Refused::Unchecked);
        };
        let (frame, title) = (selected.frame, self.title(&windows));
        self.identify(frame);
        let role = match self.source.role(control) {
            Ok(role) => role,
            Err(AXError::NoValue | AXError::AttributeUnsupported) => return Ok(Focused::Nowhere),
            Err(_) => return Err(Refused::Unchecked),
        };
        if PAGES.contains(&&*role) {
            return Ok(Focused::Nowhere);
        }
        let path = match self.path(control) {
            Ok(path) => path,
            Err(NoPath::Elsewhere) => return Ok(Focused::Nowhere),
            Err(NoPath::Unknown) => return Err(Refused::Unchecked),
        };
        for around in path.iter().map(|step| &step.element).chain(&self.window) {
            self.require_ordinary(around)?;
        }
        if self.surface(&path).is_none() && path.iter().any(|step| step.is_surface) {
            // Another process shows it.
            return Err(Refused::Unchecked);
        }
        let target = self
            .describe(control, frame)
            .map_err(|_| Refused::Unchecked)?;
        Ok(target.map_or(Focused::Nowhere, |target| Focused::Moved {
            at,
            window: self.id,
            title,
            target,
            is_text_entry: TEXT.contains(&&*role),
            is_arrival: false,
        }))
    }

    fn require_ordinary(&self, element: &S::Element) -> Result<(), Refused> {
        match self.source.secure(element) {
            Secure::No => Ok(()),
            Secure::Yes => Err(Refused::Unsafe(Surroundings {
                focus: Focus::Secure,
                ..Surroundings::SAFE
            })),
            Secure::Unknown => Err(Refused::Unchecked),
        }
    }
}

#[cfg(test)]
mod tests {
    use demonstral_engine::{Bounds, Label, LabelSource};
    use demonstral_policy::SuspendReason;

    use super::{
        super::{
            group::Group,
            tests::{APP, Control, Fake, OTHER},
        },
        *,
    };

    /// The focus is at the control, element 50 in window 1.
    fn ready(control: Control) -> Group<Fake> {
        let watch = Fake::watched();
        watch.source.front.set(APP);
        watch.source.focused_element.set(Ok(50));
        *watch.source.control.borrow_mut() = control;
        watch
    }

    fn field() -> Control {
        Control {
            role: Ok("AXTextField".into()),
            description: Ok("Note".into()),
            ..Control::default()
        }
    }

    fn moved(watch: &mut Group<Fake>) -> (Target, bool) {
        match watch.focused() {
            Focused::Moved {
                target,
                is_text_entry,
                title,
                ..
            } => {
                assert_eq!(title.as_deref(), Some("Synthetic"));
                (target, is_text_entry)
            }
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn an_ordinary_field_is_reported_once_for_each_visit() {
        let mut watch = ready(field());
        let expected = Target::Accessibility {
            role: "AXTextField".into(),
            label: Some(Label {
                text: "Note".into(),
                source: Some(LabelSource::Description),
            }),
            bounds: Some(Bounds {
                x: 20.0,
                y: 40.0,
                width: 80.0,
                height: 30.0,
            }),
        };
        assert_eq!(moved(&mut watch), (expected, true));
        // However often it is looked at, and although something is typed in it.
        for _ in 0..3 {
            assert_eq!(watch.focused(), Focused::Unchanged);
        }
        // Away, and back again.
        watch.source.focused_element.set(Err(AXError::NoValue));
        assert_eq!(watch.focused(), Focused::Nowhere);
        watch.source.focused_element.set(Ok(50));
        assert!(moved(&mut watch).1);
        // Asked to, because the last report could not be used.
        watch.last_focused = None;
        assert!(moved(&mut watch).1);
    }

    #[test]
    fn a_field_without_a_label_gets_none_and_a_button_takes_no_text() {
        let unlabelled = Control {
            description: Err(AXError::NoValue),
            ..field()
        };
        let (target, is_text_entry) = moved(&mut ready(unlabelled));
        assert!(is_text_entry);
        assert!(matches!(target, Target::Accessibility { label: None, .. }));
        let button = Control {
            role: Ok("AXButton".into()),
            ..field()
        };
        assert!(!moved(&mut ready(button)).1);
    }

    #[test]
    fn a_secure_field_suspends_and_gives_nothing_away() {
        let secure = |control| {
            let mut watch = ready(control);
            let Focused::Unsafe(surroundings) = watch.focused() else {
                panic!("not refused");
            };
            assert_eq!(surroundings.risk(), Some(SuspendReason::SecureField));
            assert_eq!(watch.last_focused, None);
        };
        secure(Control {
            secure: Secure::Yes,
            ..field()
        });
        secure(Control {
            parent_secure: Secure::Yes,
            ..field()
        });
        // The focus moves on to one during the look.
        let mut watch = ready(field());
        watch.source.focused_secure.set(Secure::Yes);
        assert!(matches!(watch.focused(), Focused::Unsafe(_)));
        // The other app is active by the end of the look.
        let mut watch = ready(field());
        watch.source.front.set(OTHER);
        assert!(matches!(watch.focused(), Focused::Unsafe(_)));
    }

    #[test]
    fn what_is_no_control_of_the_window_is_left_out() {
        let nowhere = |control| {
            let mut watch = ready(control);
            assert_eq!(watch.focused(), Focused::Nowhere);
            assert_eq!(watch.focused(), Focused::Unchanged);
        };
        nowhere(Control {
            role: Ok("AXWebArea".into()),
            ..field()
        });
        nowhere(Control {
            role: Ok("AXGroup".into()),
            description: Err(AXError::NoValue),
            ..field()
        });
        // In another window.
        nowhere(Control {
            parent: Ok(2),
            ..field()
        });
    }

    #[test]
    fn what_cannot_be_found_out_is_tried_again() {
        for control in [
            Control {
                secure: Secure::Unknown,
                ..field()
            },
            Control {
                role: Err(AXError::CannotComplete),
                ..field()
            },
            Control {
                description: Err(AXError::CannotComplete),
                ..field()
            },
            Control {
                parent: Err(AXError::CannotComplete),
                ..field()
            },
        ] {
            let mut watch = ready(control);
            assert_eq!(watch.focused(), Focused::Unchecked);
            *watch.source.control.borrow_mut() = field();
            assert!(moved(&mut watch).1);
        }
        let mut watch = ready(field());
        let failed = Err(AXError::CannotComplete);
        watch.source.focused_element.set(failed);
        assert_eq!(watch.focused(), Focused::Unchecked);
    }
}
