//! What was clicked, dragged or scrolled in the selected window, or in a menu, sheet or dialog tied to it.
//!
//! Reads the role, label and bounds of that one control. Of the elements around it, it reads
//! only the role and subrole, on the way up to the window. It never goes down the tree.

use demonstral_engine::{
    Bounds, Label, LabelSource, Place, Point, ScreenArea, ScreenPoint, SecureFieldCheck, Target,
};
use demonstral_policy::{Focus, Surroundings};
use objc2_application_services::AXError;
use objc2_core_foundation::{CGPoint, CGRect};

use super::{
    FURNITURE, Guard, Mac, Source, Watch, in_front,
    tie::{NoPath, Step},
};
use crate::{
    Window,
    accessibility::{Attribute, Element, Secure},
};

/// Roles that stand for an area rather than for a control. A label on one of the first
/// describes the whole window or page.
pub(super) const PAGES: [&str; 5] = [
    "AXApplication",
    "AXMenu",
    "AXSheet",
    "AXWebArea",
    "AXWindow",
];
const AREAS: [&str; 5] = [
    "AXGroup",
    "AXLayoutArea",
    "AXScrollArea",
    "AXSplitGroup",
    "AXUnknown",
];

/// The result of looking at a click, or at the start of a drag or scroll.
#[derive(Clone, Debug, PartialEq)]
pub enum Found {
    /// It was neither in the selected window nor in anything tied to it.
    Elsewhere,
    /// Nothing may be captured, for the reason that these surroundings give.
    Unsafe(Surroundings),
    /// It could not be established that recording it is safe.
    Unchecked,
    /// It was in the selected window or something tied to it, and not in a secure field as far
    /// as that can be told.
    Inside {
        /// The selected window, by its ID.
        window: u32,
        /// Its title.
        title: Option<String>,
        target: Target,
        /// Where a drag may be followed from here.
        place: Place,
    },
}

/// What is asked about a single control.
pub(super) trait Controls: Source {
    /// The app that owns whatever is in front at a point.
    fn app_at(&self, point: CGPoint) -> Result<i32, AXError>;
    /// The control that has the keyboard focus.
    fn focused_element(&self) -> Result<Self::Element, AXError>;
    fn secure(&self, element: &Self::Element) -> Secure;
    fn label(&self, element: &Self::Element, source: LabelSource) -> Result<String, AXError>;
}

impl Controls for Mac {
    fn app_at(&self, point: CGPoint) -> Result<i32, AXError> {
        Element::system_wide().at(point)?.pid()
    }

    fn focused_element(&self) -> Result<Element, AXError> {
        self.0.element(Attribute::FocusedElement)
    }

    fn secure(&self, element: &Element) -> Secure {
        element.secure()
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
    /// if it says so. Waits for the selected app to answer.
    pub(crate) fn look(&mut self, point: CGPoint, window: Option<u32>) -> Found {
        self.0.look(point, window)
    }
}

/// What was found at a point, before it is certain that it may be captured.
pub(super) struct Sought {
    title: Option<String>,
    /// `None` if only the place is known, and an error if it may not be recorded.
    pub(super) target: Result<Option<Target>, Box<Found>>,
    /// The point, relative to the window.
    at: Point,
    place: Place,
}

impl Sought {
    /// Call this only once the selected window `window` is known to be safely in use.
    pub(super) fn into_found(self, window: u32) -> Found {
        match self.target {
            Ok(target) => Found::Inside {
                window,
                title: self.title,
                target: target.unwrap_or(Target::Fallback {
                    at: self.at,
                    secure_field_check: SecureFieldCheck::Unavailable,
                }),
                place: self.place,
            },
            Err(refused) => *refused,
        }
    }
}

impl<S: Controls> Watch<S> {
    /// Looks up what is at a point if it is in this window or may be tied to it. Otherwise says
    /// why it is not looked up.
    pub(super) fn seek(
        &mut self,
        point: CGPoint,
        receiver: Option<u32>,
    ) -> Result<Sought, Box<Found>> {
        let windows = self.source.on_screen_windows();
        let Some(selected) = self.selected(&windows) else {
            return Err(Found::Elsewhere.into());
        };
        let frame = selected.frame;
        let title = self.title(&windows);
        let pressed = match receiver {
            Some(id) => windows.iter().find(|window| window.id == id),
            None => topmost(&windows, point),
        };
        let Some(pressed) = pressed else {
            // What was pressed may have been a menu or sheet that has closed since.
            let has_closed = receiver.is_some_and(|id| !self.source.is_on_screen(id))
                && self.source.frontmost_app() == Some(self.pid);
            return Err(Box::new(if has_closed {
                Found::Unchecked
            } else {
                Found::Elsewhere
            }));
        };
        if pressed.id != self.id && !self.may_be_tied(&windows, pressed) {
            return Err(Found::Elsewhere.into());
        }
        if !contains(pressed.frame, point) {
            // If it was pressed, it has moved since.
            return Err(Box::new(if receiver.is_some() {
                Found::Unchecked
            } else {
                Found::Elsewhere
            }));
        }
        if receiver.is_none() {
            // The list cannot tell whether the Dock is in the way.
            match self.source.app_at(point) {
                Ok(pid) if pid == self.pid => {}
                Ok(_) => return Err(Found::Elsewhere.into()),
                Err(_) => return Err(Found::Unchecked.into()),
            }
        }

        let place = Place {
            window: area(frame),
            began_in: area(pressed.frame),
        };

        // First, because the click may be about to change what is there. A menu closes soon
        // after it, so everything is looked up before the checks, which can take longer. None
        // of it is kept if they fail.
        let control = match self.source.control_at(point) {
            Ok(control) => Some(control),
            Err(AXError::NoValue | AXError::AttributeUnsupported | AXError::NotImplemented) => None,
            Err(AXError::APIDisabled) => {
                return Err(Box::new(Found::Unsafe(Surroundings {
                    has_permissions: false,
                    ..Surroundings::SAFE
                })));
            }
            Err(_) => return Err(Found::Unchecked.into()),
        };
        self.identify(frame);
        let target = match control {
            Some(control) => self.target(control, point, pressed, receiver.is_some(), frame),
            // Nothing says that this place in a menu, sheet or dialog belongs to the window.
            None if pressed.id != self.id => Err(Found::Unchecked.into()),
            None => Ok(None),
        };
        Ok(Sought {
            title,
            target,
            at: Point {
                x: point.x - frame.origin.x,
                y: point.y - frame.origin.y,
            },
            place,
        })
    }

    /// Whether a window could be a menu, sheet or dialog of the selected one.
    fn may_be_tied(&self, windows: &[Window], window: &Window) -> bool {
        window.pid == self.pid
            && in_front(windows, self.id)
                .is_some_and(|front| front.iter().any(|front| front.id == window.id))
    }

    /// Describes what was pressed in the window `pressed`, given what is at that point now.
    /// `None` if only the place is known, and an error if it may not be recorded.
    fn target(
        &self,
        control: S::Element,
        point: CGPoint,
        pressed: &Window,
        is_certain: bool,
        window: CGRect,
    ) -> Result<Option<Target>, Box<Found>> {
        let path = match self.path(&control) {
            Ok(path) => path,
            Err(NoPath::Elsewhere) => return Err(Found::Elsewhere.into()),
            Err(NoPath::Unknown) => return Err(Found::Unchecked.into()),
        };
        // Neither it nor anything around it may be secure.
        let around = path.iter().map(|step| &step.element).chain(&self.window);
        for element in around {
            match self.source.secure(element) {
                Secure::No => {}
                Secure::Yes => {
                    return Err(Box::new(Found::Unsafe(Surroundings {
                        focus: Focus::Secure,
                        ..Surroundings::SAFE
                    })));
                }
                Secure::Unknown => return Err(Found::Unchecked.into()),
            }
        }
        let surface = self.surface(&path);
        if surface.is_none() && path.iter().any(|step| step.is_surface) {
            // Another process shows it.
            return Err(Found::Unchecked.into());
        }
        // Pressing a control can open a menu at once, which is then what is found there. What
        // was pressed is the control that the menu belongs to.
        let mut surfaces = path.iter().enumerate().filter(|(_, step)| step.is_surface);
        let first = if pressed.id == self.id {
            surfaces.next_back().map_or(0, |(index, _)| index + 1)
        } else {
            let mut first = 0;
            loop {
                let Some((index, step)) = surfaces.next() else {
                    return Err(Found::Unchecked.into());
                };
                if self.is_at(&step.element, pressed.frame) {
                    break;
                }
                first = index + 1;
            }
            first
        };
        let is_at_point = |step: &Step<S::Element>| {
            let frame = self.source.frame(&step.element);
            frame.is_some_and(|frame| contains(frame, point))
        };
        if !is_certain
            && let Some(index) = surface
            && self.source.role(&path[index].element).as_deref() == Ok("AXMenu")
            && path.get(index + 1).is_some_and(is_at_point)
        {
            // Either the menu was pressed, or the control below it that had yet to open it.
            return Err(Found::Unchecked.into());
        }
        let described = match path.get(first) {
            // Found directly, so it is there.
            Some(step) if first == 0 || is_at_point(step) => self.describe(&step.element, window),
            _ => Ok(None),
        };
        described.map_err(|_| Found::Unchecked.into())
    }

    /// `None` if this is not a control but the area around one that Accessibility does not
    /// know.
    pub(super) fn describe(
        &self,
        control: &S::Element,
        window: CGRect,
    ) -> Result<Option<Target>, AXError> {
        let Some(role) = present(self.source.role(control))? else {
            return Ok(None);
        };
        if PAGES.contains(&&*role) {
            return Ok(None);
        }
        let mut label = None;
        for source in [LabelSource::Title, LabelSource::Description] {
            if let Some(text) = present(self.source.label(control, source))? {
                label = Some(Label {
                    text,
                    source: Some(source),
                });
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

fn area(frame: CGRect) -> ScreenArea {
    ScreenArea {
        origin: ScreenPoint {
            x: frame.origin.x,
            y: frame.origin.y,
        },
        width: frame.size.width,
        height: frame.size.height,
    }
}

pub(super) fn contains(frame: CGRect, point: CGPoint) -> bool {
    let (x, y) = (point.x - frame.origin.x, point.y - frame.origin.y);
    x >= 0.0 && y >= 0.0 && x < frame.size.width && y < frame.size.height
}

/// The frontmost visible window at a point, apart from the Dock and the menu bar, whose
/// windows cover more than what they show. `windows` is front to back.
pub(super) fn topmost(windows: &[Window], point: CGPoint) -> Option<&Window> {
    windows.iter().find(|window| {
        window.alpha > 0.0 && !FURNITURE.contains(&window.layer) && contains(window.frame, point)
    })
}

#[cfg(test)]
mod tests {
    use demonstral_policy::SuspendReason;

    use super::{
        super::{
            group::Group,
            tests::{APP, Control, Fake, OTHER, window},
        },
        *,
    };

    /// In window 1, which is at 100, 100.
    const AT: CGPoint = CGPoint { x: 130.0, y: 150.0 };
    const HERE: Option<u32> = Some(1);

    fn ready(control: Control) -> Group<Fake> {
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

    /// A gesture that began in the window itself.
    fn in_window() -> Place {
        let window = ScreenArea {
            origin: ScreenPoint { x: 100.0, y: 100.0 },
            width: 500.0,
            height: 400.0,
        };
        Place {
            window,
            began_in: window,
        }
    }

    fn fallback() -> Found {
        Found::Inside {
            window: 1,
            title: Some("Synthetic".into()),
            target: Target::Fallback {
                at: Point { x: 30.0, y: 50.0 },
                secure_field_check: SecureFieldCheck::Unavailable,
            },
            place: in_window(),
        }
    }

    #[test]
    fn a_labelled_control_is_described_relative_to_its_window() {
        let expected = |text: &str, source| Found::Inside {
            window: 1,
            title: Some("Synthetic".into()),
            target: Target::Accessibility {
                role: "AXButton".into(),
                label: Some(Label {
                    text: text.into(),
                    source: Some(source),
                }),
                bounds: Some(Bounds {
                    x: 20.0,
                    y: 40.0,
                    width: 80.0,
                    height: 30.0,
                }),
            },
            place: in_window(),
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
        let Found::Inside { target, .. } = ready(unlabelled).look(AT, HERE) else {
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
        elsewhere(Some(window(2, OTHER, 0, everywhere)), AT, Some(2));
        // The recorder panel, and another app's window.
        elsewhere(Some(window(2, own, 101, everywhere)), AT, None);
        elsewhere(Some(window(2, OTHER, 0, everywhere)), AT, None);
        // The desktop, which the window list leaves out.
        let mut watch = ready(button());
        watch.source.desktop.set(Some(2));
        assert_eq!(watch.look(AT, Some(2)), Found::Elsewhere);
        assert!(!watch.source.was_asked_for_control.get());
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

    /// The menu of the control, element 50, which opens over it and beyond the window. It has
    /// one item.
    fn with_menu(control: Control) -> Group<Fake> {
        let watch = ready(control);
        watch
            .source
            .open(2, "AXMenu", 50, (90.0, 130.0, 120.0, 500.0));
        let item = window(3, APP, 0, (95.0, 135.0, 110.0, 490.0)).frame;
        watch.source.add(3, "AXMenuItem", 2, item);
        watch
    }

    #[test]
    fn a_click_in_a_menu_beyond_the_window_is_described_relative_to_the_window() {
        let below = CGPoint { x: 96.0, y: 600.0 };
        for receiver in [Some(2), None] {
            let Found::Inside { target, place, .. } = with_menu(button()).look(below, receiver)
            else {
                panic!("not recorded");
            };
            // A drag can be followed there too.
            let start = place.locate(ScreenPoint {
                x: below.x,
                y: below.y,
            });
            assert_eq!(start, Some(Point { x: -4.0, y: 500.0 }));
            let Target::Accessibility { role, bounds, .. } = target else {
                panic!("{target:?}");
            };
            assert_eq!(role, "AXMenuItem");
            let expected = Bounds {
                x: -5.0,
                y: 35.0,
                width: 110.0,
                height: 490.0,
            };
            assert_eq!(bounds, Some(expected));
        }
    }

    #[test]
    fn an_unknown_control_in_a_sheet_or_menu_is_a_fallback() {
        let watch = |role, at| {
            let watch = ready(button());
            watch.source.open(2, role, 1, at);
            watch
        };
        for role in ["AXSheet", "AXMenu"] {
            let mut watch = watch(role, (200.0, 400.0, 300.0, 200.0));
            let at = CGPoint { x: 220.0, y: 580.0 };
            let expected = Target::Fallback {
                at: Point { x: 120.0, y: 480.0 },
                secure_field_check: SecureFieldCheck::Unavailable,
            };
            let found = watch.look(at, Some(2));
            assert!(matches!(found, Found::Inside { target, .. } if target == expected));
        }
    }

    #[test]
    fn pressing_a_control_that_opens_a_menu_is_a_click_on_the_control() {
        // The menu is there by the time of the lookup, but macOS says what was pressed.
        let Found::Inside { target, .. } = with_menu(button()).look(AT, HERE) else {
            panic!("not recorded");
        };
        assert!(
            matches!(&target, Target::Accessibility { role, .. } if role == "AXButton"),
            "{target:?}"
        );
        // In the menu.
        let Found::Inside { target, .. } = with_menu(button()).look(AT, Some(2)) else {
            panic!("not recorded");
        };
        assert!(matches!(target, Target::Accessibility { role, .. } if role == "AXMenuItem"));
        // If macOS does not say, it could be either.
        assert_eq!(with_menu(button()).look(AT, None), Found::Unchecked);
    }

    #[test]
    fn a_menu_opened_in_a_sheet_belongs_to_the_control_in_the_sheet() {
        let mut watch = ready(button());
        watch
            .source
            .open(2, "AXSheet", 1, (100.0, 100.0, 300.0, 200.0));
        let popup = window(3, APP, 0, (120.0, 140.0, 80.0, 30.0)).frame;
        watch.source.add(3, "AXPopUpButton", 2, popup);
        watch
            .source
            .open(4, "AXMenu", 3, (120.0, 140.0, 80.0, 90.0));
        for (receiver, expected) in [(2, "AXPopUpButton"), (4, "AXMenu")] {
            let Found::Inside { target, .. } = watch.look(AT, Some(receiver)) else {
                panic!("not recorded");
            };
            match target {
                Target::Accessibility { role, .. } => assert_eq!(role, expected),
                // The menu itself is no control.
                Target::Fallback { .. } => assert_eq!(expected, "AXMenu"),
            }
        }
        // It was pressed in the window, behind the sheet.
        let Found::Inside { target, .. } = watch.look(AT, HERE) else {
            panic!("not recorded");
        };
        assert!(matches!(target, Target::Fallback { .. }));
    }

    #[test]
    fn a_click_in_what_is_not_tied_suspends_and_gives_nothing_away() {
        // A window of the app in front, and a prompt of another process in a sheet.
        let mut unrelated = ready(button());
        let front = (150.0, 120.0, 300.0, 200.0);
        unrelated.source.open(2, "AXWindow", 1, front);
        unrelated
            .source
            .change(2, |window| window.parent = Err(AXError::NoValue));
        let mut prompt = ready(button());
        prompt.source.open(2, "AXSheet", 1, front);
        prompt.source.change(2, |sheet| sheet.pid = OTHER);
        for watch in [&mut unrelated, &mut prompt] {
            for receiver in [Some(2), None] {
                let at = CGPoint { x: 300.0, y: 200.0 };
                let Found::Unsafe(surroundings) = watch.look(at, receiver) else {
                    panic!("not refused");
                };
                assert_eq!(surroundings.risk(), Some(SuspendReason::UnknownWindow));
            }
        }
    }

    #[test]
    fn a_click_in_a_menu_that_has_closed_since_is_marked_as_missed() {
        let mut watch = with_menu(button());
        watch.source.close(2);
        // Also where the window is behind it, which was not what was pressed.
        for at in [AT, CGPoint { x: 96.0, y: 600.0 }] {
            assert_eq!(watch.look(at, Some(2)), Found::Unchecked);
        }
        assert!(!watch.source.was_asked_for_control.get());
        // Something of another app.
        watch.source.front.set(OTHER);
        assert_eq!(watch.look(AT, Some(2)), Found::Elsewhere);
    }

    #[test]
    fn a_click_in_a_sheet_that_has_moved_since_is_marked_as_missed() {
        let mut watch = ready(button());
        watch
            .source
            .open(2, "AXSheet", 1, (200.0, 100.0, 300.0, 200.0));
        let at = CGPoint { x: 220.0, y: 320.0 };
        assert_eq!(watch.look(at, Some(2)), Found::Unchecked);
    }
}
