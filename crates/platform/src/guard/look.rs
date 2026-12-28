//! What was clicked in a selected window.
//!
//! Reads the role, label and bounds of that one control. Of the elements around it, it reads
//! only the role and subrole, on the way up to the window. It never goes down the tree.

use demonstral_engine::{
    Bounds, Label, LabelSource, Point, SecureFieldCheck, SelectedWindow, Target,
};
use demonstral_policy::{Focus, Surroundings};
use objc2_application_services::AXError;
use objc2_core_foundation::{CGPoint, CGRect};

use super::{FURNITURE, Guard, Mac, Refused, Source, Watch, context, listed};
use crate::{
    Window,
    accessibility::{Attribute, Element, Secure},
};

/// Most steps from a control up to its window. Web pages nest deeply.
const MAX_ANCESTORS: usize = 100;

/// Roles that stand for an area rather than for a control. A label on one of the first
/// describes the whole window or page.
const PAGES: [&str; 4] = ["AXApplication", "AXWindow", "AXSheet", "AXWebArea"];
const AREAS: [&str; 5] = [
    "AXGroup",
    "AXLayoutArea",
    "AXScrollArea",
    "AXSplitGroup",
    "AXUnknown",
];

/// The result of looking at a click.
#[derive(Clone, Debug, PartialEq)]
pub enum Found {
    /// It was not in a selected window.
    Elsewhere,
    /// Nothing may be captured, for the reason that these surroundings give.
    Unsafe(Surroundings),
    /// It could not be established that recording it is safe.
    Unchecked,
    /// It was in a selected window, and not in a secure field as far as that can be told.
    Click {
        window: SelectedWindow,
        target: Target,
    },
}

/// What is asked about a single control.
pub(super) trait Controls: Source {
    /// The app that owns whatever is in front at a point.
    fn app_at(&self, point: CGPoint) -> Result<i32, AXError>;
    /// An app's control at a point.
    fn control_at(&self, pid: i32, point: CGPoint) -> Result<Self::Element, AXError>;
    fn parent(&self, element: &Self::Element) -> Result<Self::Element, AXError>;
    fn secure(&self, element: &Self::Element) -> Secure;
    fn role(&self, element: &Self::Element) -> Result<String, AXError>;
    fn label(&self, element: &Self::Element, source: LabelSource) -> Result<String, AXError>;
}

impl Controls for Mac {
    fn app_at(&self, point: CGPoint) -> Result<i32, AXError> {
        Element::system_wide().at(point)?.pid()
    }

    fn control_at(&self, pid: i32, point: CGPoint) -> Result<Element, AXError> {
        Element::application(pid).at(point)
    }

    fn parent(&self, element: &Element) -> Result<Element, AXError> {
        element.element(Attribute::Parent)
    }

    fn secure(&self, element: &Element) -> Secure {
        element.secure()
    }

    fn role(&self, element: &Element) -> Result<String, AXError> {
        element.text(Attribute::Role)
    }

    fn label(&self, element: &Element, source: LabelSource) -> Result<String, AXError> {
        element.text(match source {
            LabelSource::Title => Attribute::Title,
            LabelSource::Description => Attribute::Description,
        })
    }
}

impl Guard {
    /// Looks at a click that just happened. `window` is the one that macOS says receives it,
    /// if it says so. Waits for its app to answer.
    pub(crate) fn look(&mut self, point: CGPoint, window: Option<u32>) -> Found {
        self.0.look(point, window)
    }
}

impl<S: Controls> Watch<S> {
    fn look(&mut self, point: CGPoint, receiver: Option<u32>) -> Found {
        let selection = self.selection.windows();
        if receiver.is_some_and(|id| selection.iter().all(|selected| selected.id != id)) {
            return Found::Elsewhere;
        }
        let windows = self.source.on_screen_windows();
        let Some(receiving) = receiver.or_else(|| Some(topmost(&windows, point)?.id)) else {
            return Found::Elsewhere;
        };
        let Some((selected, window)) = selection
            .iter()
            .find(|selected| selected.id == receiving)
            .and_then(|selected| Some((selected, listed(&windows, selected)?)))
            .filter(|(_, window)| contains(window.frame, point))
        else {
            return Found::Elsewhere;
        };
        if receiver.is_none() {
            // The list cannot tell whether the Dock is in the way.
            match self.source.app_at(point) {
                Ok(pid) if pid == selected.pid => {}
                Ok(_) => return Found::Elsewhere,
                Err(_) => return Found::Unchecked,
            }
        }

        // First, because the click may be about to change what is there.
        let control = match self.source.control_at(selected.pid, point) {
            Ok(control) => Some(control),
            Err(AXError::NoValue | AXError::AttributeUnsupported | AXError::NotImplemented) => None,
            Err(AXError::APIDisabled) => {
                return Found::Unsafe(Surroundings {
                    has_permissions: false,
                    ..Surroundings::SAFE
                });
            }
            Err(_) => return Found::Unchecked,
        };
        let mut surroundings = self.check().surroundings;
        if surroundings.risk().is_none() && self.source.frontmost_app() != Some(selected.pid) {
            // The click is about to activate this app, whose focus was not checked.
            match self.focus(selected.pid) {
                Ok(focus) => surroundings.focus = focus,
                Err(Refused) => surroundings.has_permissions = false,
            }
        }
        if surroundings.risk().is_some() {
            return Found::Unsafe(surroundings);
        }

        let target = match control {
            Some(control) => {
                if let Some(refused) = self.refuse(&control, selected.id) {
                    return refused;
                }
                match self.describe(&control, window.frame) {
                    Ok(target) => target,
                    Err(_) => return Found::Unchecked,
                }
            }
            None => None,
        };
        Found::Click {
            window: SelectedWindow {
                id: selected.id,
                context: context(selected, window),
            },
            target: target.unwrap_or(Target::Fallback {
                at: Point {
                    x: point.x - window.frame.origin.x,
                    y: point.y - window.frame.origin.y,
                },
                secure_field_check: SecureFieldCheck::Unavailable,
            }),
        }
    }

    /// Follows a control up to its window. Returns why it may not be recorded, or `None` if
    /// it is in the selected window `id` and neither it nor anything around it is secure.
    fn refuse(&self, control: &S::Element, id: u32) -> Option<Found> {
        let Some(window) = self.elements.get(&id) else {
            return Some(Found::Unchecked);
        };
        let mut current = control.clone();
        for _ in 0..MAX_ANCESTORS {
            match self.source.secure(&current) {
                Secure::No => {}
                Secure::Yes => {
                    return Some(Found::Unsafe(Surroundings {
                        focus: Focus::Secure,
                        ..Surroundings::SAFE
                    }));
                }
                Secure::Unknown => return Some(Found::Unchecked),
            }
            if *window == current {
                return None;
            }
            if self
                .source
                .role(&current)
                .is_ok_and(|role| ["AXWindow", "AXSheet"].contains(&&*role))
            {
                return Some(Found::Elsewhere);
            }
            match self.source.parent(&current) {
                Ok(parent) => current = parent,
                Err(_) => break,
            }
        }
        Some(Found::Unchecked)
    }

    /// `None` if this is not a control but the area around one that Accessibility does not
    /// know.
    fn describe(&self, control: &S::Element, window: CGRect) -> Result<Option<Target>, AXError> {
        let Some(role) = present(self.source.role(control))? else {
            return Ok(None);
        };
        if PAGES.contains(&&*role) {
            return Ok(None);
        }
        let mut label = None;
        for source in [LabelSource::Title, LabelSource::Description] {
            if let Some(text) = present(self.source.label(control, source))? {
                label = Some(Label { text, source });
                break;
            }
        }
        if label.is_none() && AREAS.contains(&&*role) {
            return Ok(None);
        }
        let bounds = self.source.frame(control).map(|frame| Bounds {
            x: frame.origin.x - window.origin.x,
            y: frame.origin.y - window.origin.y,
            width: frame.size.width,
            height: frame.size.height,
        });
        Ok(Some(Target::Accessibility {
            role,
            label,
            bounds,
        }))
    }
}

/// `None` if the app says there is nothing, or gives something other than text. An error if
/// it did not answer, because then it is not known whether there is something.
fn present(text: Result<String, AXError>) -> Result<Option<String>, AXError> {
    match text {
        Ok(text) => Ok(Some(text).filter(|text| !text.trim().is_empty())),
        Err(
            error @ (AXError::CannotComplete | AXError::InvalidUIElement | AXError::APIDisabled),
        ) => Err(error),
        Err(_) => Ok(None),
    }
}

fn contains(frame: CGRect, point: CGPoint) -> bool {
    let (x, y) = (point.x - frame.origin.x, point.y - frame.origin.y);
    x >= 0.0 && y >= 0.0 && x < frame.size.width && y < frame.size.height
}

/// The frontmost visible window at a point, apart from the Dock and the menu bar, whose
/// windows cover more than what they show. `windows` is front to back.
fn topmost(windows: &[Window], point: CGPoint) -> Option<&Window> {
    windows.iter().find(|window| {
        window.alpha > 0.0 && !FURNITURE.contains(&window.layer) && contains(window.frame, point)
    })
}

#[cfg(test)]
mod tests {
    use demonstral_policy::SuspendReason;

    use super::{
        super::tests::{APP, Control, Fake, OTHER, select, window},
        *,
    };

    /// In window 1, which is at 100, 100.
    const AT: CGPoint = CGPoint { x: 130.0, y: 150.0 };
    const HERE: Option<u32> = Some(1);

    fn ready(control: Control) -> Watch<Fake> {
        let watch = Fake::watched();
        watch.source.front.set(APP);
        watch.source.app_at.set(Ok(APP));
        *watch.source.control.borrow_mut() = control;
        watch
    }

    fn button() -> Control {
        Control {
            role: Ok("AXButton".into()),
            title: Ok("Approve".into()),
            ..Control::default()
        }
    }

    fn clicked(id: u32) -> SelectedWindow {
        SelectedWindow {
            id,
            context: demonstral_engine::WindowContext {
                app: "Synthetic app".into(),
                title: Some("Synthetic".into()),
            },
        }
    }

    fn fallback() -> Found {
        Found::Click {
            window: clicked(1),
            target: Target::Fallback {
                at: Point { x: 30.0, y: 50.0 },
                secure_field_check: SecureFieldCheck::Unavailable,
            },
        }
    }

    #[test]
    fn a_labelled_control_is_described_relative_to_its_window() {
        let expected = |text: &str, source| Found::Click {
            window: clicked(1),
            target: Target::Accessibility {
                role: "AXButton".into(),
                label: Some(Label {
                    text: text.into(),
                    source,
                }),
                bounds: Some(Bounds {
                    x: 20.0,
                    y: 40.0,
                    width: 80.0,
                    height: 30.0,
                }),
            },
        };
        for receiver in [HERE, None] {
            let found = ready(button()).look(AT, receiver);
            assert_eq!(found, expected("Approve", LabelSource::Title));
        }
        let described = Control {
            title: Ok(" ".into()),
            description: Ok("Approve it".into()),
            ..button()
        };
        let found = ready(described).look(AT, HERE);
        assert_eq!(found, expected("Approve it", LabelSource::Description));
    }

    #[test]
    fn a_control_without_a_label_gets_none() {
        let unlabelled = Control {
            title: Err(AXError::NoValue),
            ..button()
        };
        let Found::Click { target, .. } = ready(unlabelled).look(AT, HERE) else {
            panic!("not recorded");
        };
        assert!(
            matches!(target, Target::Accessibility { role, label: None, .. } if role == "AXButton")
        );
    }

    #[test]
    fn without_a_control_only_the_place_is_kept_and_marked_as_fallback() {
        let area = |role: &str, title: &str| Control {
            role: Ok(role.into()),
            title: Ok(title.into()),
            ..Control::default()
        };
        for control in [
            Control {
                found: Err(AXError::NoValue),
                ..button()
            },
            Control {
                role: Err(AXError::AttributeUnsupported),
                ..button()
            },
            area("AXWindow", "Synthetic"),
            area("AXWebArea", "A page"),
            area("AXGroup", ""),
            area("AXUnknown", ""),
        ] {
            // The window itself is what a lookup finds where there is no control.
            let is_window = control.role == Ok("AXWindow".into());
            let mut watch = ready(control);
            if is_window {
                watch.source.control.borrow_mut().found = Ok(1);
            }
            assert_eq!(watch.look(AT, HERE), fallback());
        }
    }

    #[test]
    fn a_secure_field_suspends_and_gives_nothing_away() {
        for control in [
            Control {
                secure: Secure::Yes,
                ..button()
            },
            // Something inside a secure field.
            Control {
                parent_secure: Secure::Yes,
                ..button()
            },
        ] {
            let Found::Unsafe(surroundings) = ready(control).look(AT, HERE) else {
                panic!("not refused");
            };
            assert_eq!(surroundings.risk(), Some(SuspendReason::SecureField));
        }
    }

    #[test]
    fn what_cannot_be_checked_is_not_recorded() {
        for control in [
            Control {
                secure: Secure::Unknown,
                ..button()
            },
            Control {
                parent_secure: Secure::Unknown,
                ..button()
            },
            Control {
                found: Err(AXError::CannotComplete),
                ..button()
            },
            Control {
                title: Err(AXError::CannotComplete),
                ..button()
            },
            Control {
                parent: Err(AXError::CannotComplete),
                ..button()
            },
        ] {
            assert_eq!(ready(control).look(AT, HERE), Found::Unchecked);
        }
        let mut watch = ready(button());
        watch.source.app_at.set(Err(AXError::NoValue));
        assert_eq!(watch.look(AT, None), Found::Unchecked);
    }

    #[test]
    fn clicks_elsewhere_are_not_looked_up() {
        let own = std::process::id() as i32;
        let everywhere = (0.0, 0.0, 1920.0, 1080.0);
        let elsewhere = |front: Option<Window>, point, receiver| {
            let mut watch = ready(button());
            if let Some(front) = front {
                watch.source.on_screen.borrow_mut().insert(0, front);
            }
            assert_eq!(watch.look(point, receiver), Found::Elsewhere);
            assert!(!watch.source.was_asked_for_control.get());
        };
        // Beside the window, and on something that macOS says receives the click.
        elsewhere(None, CGPoint { x: 10.0, y: 10.0 }, None);
        elsewhere(None, AT, Some(2));
        // The recorder panel, and another app's window.
        elsewhere(Some(window(2, own, 101, everywhere)), AT, None);
        elsewhere(Some(window(2, OTHER, 0, everywhere)), AT, None);
        // The Dock.
        let mut watch = ready(button());
        watch.source.app_at.set(Ok(OTHER));
        let dock = window(2, OTHER, 20, everywhere);
        watch.source.on_screen.borrow_mut().insert(0, dock);
        assert_eq!(watch.look(AT, None), Found::Elsewhere);
        assert!(!watch.source.was_asked_for_control.get());
    }

    #[test]
    fn a_control_in_another_window_of_the_app_is_elsewhere() {
        for role in ["AXWindow", "AXSheet"] {
            let control = Control {
                parent: Ok(2),
                parent_role: role,
                ..button()
            };
            assert_eq!(ready(control).look(AT, HERE), Found::Elsewhere);
        }
    }

    #[test]
    fn unsafe_surroundings_win_over_a_control_that_was_found() {
        let mut watch = ready(button());
        watch.source.focused_secure.set(Secure::Yes);
        let Found::Unsafe(surroundings) = watch.look(AT, HERE) else {
            panic!("not refused");
        };
        assert_eq!(surroundings.risk(), Some(SuspendReason::SecureField));
    }

    #[test]
    fn a_click_in_a_selected_window_behind_the_active_one_belongs_to_that_window() {
        // Window 2 of another app is active, and partly in front of window 1.
        let behind = |secure_app| {
            let mut watch = ready(button());
            watch.selection.add(select(2, OTHER));
            let front = window(2, OTHER, 0, (300.0, 100.0, 300.0, 200.0));
            watch.source.open(front);
            if let Some(app) = secure_app {
                watch.source.focused_secure.set(Secure::Yes);
                watch.source.secure_app.set(Some(app));
            }
            watch.look(AT, HERE)
        };
        let Found::Click { window, .. } = behind(None) else {
            panic!("not recorded");
        };
        assert_eq!(window, clicked(1));
        // Focus is safe only if it is in both apps.
        for app in [APP, OTHER] {
            let Found::Unsafe(surroundings) = behind(Some(app)) else {
                panic!("not refused");
            };
            assert_eq!(surroundings.risk(), Some(SuspendReason::SecureField));
        }
    }
}
