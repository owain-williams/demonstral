//! What was clicked in a selected window, or in a menu, sheet or dialog tied to one.
//!
//! Reads the role, label and bounds of that one control. Of the elements around it, it reads
//! only the role and subrole, on the way up to the window. It never goes down the tree.

use std::time::Instant;

use demonstral_engine::{
    Bounds, Label, LabelSource, Point, SecureFieldCheck, SelectedWindow, Target,
};
use demonstral_policy::{Focus, Surroundings};
use objc2_application_services::AXError;
use objc2_core_foundation::{CGPoint, CGRect};

use super::{
    FURNITURE, Guard, Mac, Refused, Source, Watch, context, in_front, listed,
    tie::{self, NoPath, Step},
};
use crate::{
    Selected, Window,
    accessibility::{Attribute, Element, Secure},
};

/// Roles that stand for an area rather than for a control. A label on one of the first
/// describes the whole window or page.
const PAGES: [&str; 5] = [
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

/// The result of looking at a click.
#[derive(Clone, Debug, PartialEq)]
pub enum Found {
    /// It was neither in a selected window nor in anything tied to one.
    Elsewhere,
    /// Nothing may be captured, for the reason that these surroundings give.
    Unsafe(Surroundings),
    /// It could not be established that recording it is safe.
    Unchecked,
    /// It was in a selected window or something tied to it, and not in a secure field as far
    /// as that can be told.
    Click {
        window: SelectedWindow,
        target: Target,
    },
}

/// What is asked about a single control.
pub(super) trait Controls: Source {
    /// The app that owns whatever is in front at a point.
    fn app_at(&self, point: CGPoint) -> Result<i32, AXError>;
    fn secure(&self, element: &Self::Element) -> Secure;
    fn label(&self, element: &Self::Element, source: LabelSource) -> Result<String, AXError>;
}

impl Controls for Mac {
    fn app_at(&self, point: CGPoint) -> Result<i32, AXError> {
        Element::system_wide().at(point)?.pid()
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
    /// if it says so. Waits for its app to answer.
    pub(crate) fn look(&mut self, point: CGPoint, window: Option<u32>) -> Found {
        self.0.look(point, window)
    }
}

impl<S: Controls> Watch<S> {
    fn look(&mut self, point: CGPoint, receiver: Option<u32>) -> Found {
        let selection = self.selection.windows();
        let windows = self.source.on_screen_windows();
        let pressed = match receiver {
            Some(id) => windows.iter().find(|window| window.id == id),
            None => topmost(&windows, point),
        };
        let Some(pressed) = pressed else {
            // What was pressed may have been a menu or sheet that has closed since.
            let front = self.source.frontmost_app();
            let has_closed = receiver.is_some_and(|id| {
                !self.source.is_on_screen(id) && selection.iter().all(|one| one.id != id)
            }) && selection
                .iter()
                .any(|one| Some(one.pid) == front && listed(&windows, one).is_some());
            return if has_closed {
                Found::Unchecked
            } else {
                Found::Elsewhere
            };
        };
        // The selected windows it could belong to: itself, or those of its app that it is in
        // front of.
        let owners: Vec<_> = selection
            .iter()
            .filter_map(|selected| Some((selected, listed(&windows, selected)?)))
            .filter(|(selected, window)| {
                window.id == pressed.id || may_be_tied(&windows, pressed, selected, &selection)
            })
            .collect();
        let Some(first) = owners.first().copied() else {
            return Found::Elsewhere;
        };
        if !contains(pressed.frame, point) {
            // If it was pressed, it has moved since.
            return if receiver.is_some() {
                Found::Unchecked
            } else {
                Found::Elsewhere
            };
        }
        if receiver.is_none() {
            // The list cannot tell whether the Dock is in the way.
            match self.source.app_at(point) {
                Ok(pid) if pid == pressed.pid => {}
                Ok(_) => return Found::Elsewhere,
                Err(_) => return Found::Unchecked,
            }
        }

        // First, because the click may be about to change what is there. A menu closes soon
        // after it, so everything is looked up before the checks, which can take longer. None
        // of it is kept if they fail.
        let control = match self.source.control_at(pressed.pid, point) {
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
        self.identify_all(&selection, &windows);
        // It belongs to the selected window that the control leads up to. If it leads to none,
        // the click is missed rather than elsewhere as long as one of them is in doubt.
        let found = control.and_then(|control| {
            let paths = owners
                .iter()
                .map(|owner| (*owner, self.path(&control, owner.0.id)));
            paths.min_by_key(|(_, path)| match path {
                Ok(_) => 0,
                Err(NoPath::Unknown) => 1,
                Err(NoPath::Elsewhere) => 2,
            })
        });
        let ((selected, window), path) =
            found.map_or((first, None), |(owner, path)| (owner, Some(path)));
        let is_tied = pressed.id != selected.id;
        let frame = window.frame;
        let target = match path {
            Some(path) => self.target(path, point, pressed, receiver.is_some(), selected, frame),
            // Nothing says that this place in a menu, sheet or dialog belongs to the window.
            None if is_tied => Err(Found::Unchecked.into()),
            None => Ok(None),
        };
        let moment = self.check();
        let mut surroundings = moment.surroundings;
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
        // The check looked only at what is in front of the active window.
        if is_tied
            && moment.window.is_none_or(|active| active.id != selected.id)
            && !self.is_tied(&windows, pressed, selected, Instant::now() + tie::BUDGET)
        {
            return Found::Unchecked;
        }
        match target {
            Ok(target) => Found::Click {
                window: SelectedWindow {
                    id: selected.id,
                    context: context(selected, window),
                },
                target: target.unwrap_or(Target::Fallback {
                    at: Point {
                        x: point.x - frame.origin.x,
                        y: point.y - frame.origin.y,
                    },
                    secure_field_check: SecureFieldCheck::Unavailable,
                }),
            },
            Err(refused) => *refused,
        }
    }

    /// Describes what was pressed in the window `pressed`, given the way from what is at that
    /// point now up to the selected window, which is at `frame`. `None` if only the place is
    /// known, and an error if it may not be recorded.
    fn target(
        &self,
        path: Result<Vec<Step<S::Element>>, NoPath>,
        point: CGPoint,
        pressed: &Window,
        is_certain: bool,
        selected: &Selected,
        frame: CGRect,
    ) -> Result<Option<Target>, Box<Found>> {
        let path = match path {
            Ok(path) => path,
            Err(NoPath::Elsewhere) => return Err(Found::Elsewhere.into()),
            Err(NoPath::Unknown) => return Err(Found::Unchecked.into()),
        };
        // Neither it nor anything around it may be secure.
        let window = self.elements.get(&selected.id);
        let around = path.iter().map(|step| &step.element).chain(window);
        for element in around {
            match self.source.secure(element) {
                Secure::No => {}
                Secure::Yes => {
                    return Err(Found::Unsafe(Surroundings {
                        focus: Focus::Secure,
                        ..Surroundings::SAFE
                    })
                    .into());
                }
                Secure::Unknown => return Err(Found::Unchecked.into()),
            }
        }
        let surface = self.surface(&path, selected.pid);
        if surface.is_none() && path.iter().any(|step| step.is_surface) {
            // Another process shows it.
            return Err(Found::Unchecked.into());
        }
        // Pressing a control can open a menu at once, which is then what is found there. What
        // was pressed is the control that the menu belongs to.
        let mut surfaces = path.iter().enumerate().filter(|(_, step)| step.is_surface);
        let first = if pressed.id == selected.id {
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
            Some(step) if first == 0 || is_at_point(step) => self.describe(&step.element, frame),
            _ => Ok(None),
        };
        described.map_err(|_| Found::Unchecked.into())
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

/// Whether a window could be a menu, sheet or dialog of a selected one.
fn may_be_tied(
    windows: &[Window],
    window: &Window,
    selected: &Selected,
    selection: &[Selected],
) -> bool {
    window.pid == selected.pid
        && in_front(windows, selected.id, selection)
            .is_some_and(|front| front.iter().any(|front| front.id == window.id))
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

pub(super) fn contains(frame: CGRect, point: CGPoint) -> bool {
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

    #[test]
    fn a_click_in_a_selected_window_behind_the_active_one_belongs_to_that_window() {
        // Window 2 of another app is active, and partly in front of window 1.
        let behind = |secure_app| {
            let mut watch = ready(button());
            watch.selection.add(select(2, OTHER));
            let front = window(2, OTHER, 0, (300.0, 100.0, 300.0, 200.0));
            watch.source.open_window(front);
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

    /// The menu of the control, element 50, which opens over it and beyond the window. It has
    /// one item.
    fn with_menu(control: Control) -> Watch<Fake> {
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
            let Found::Click { target, .. } = with_menu(button()).look(below, receiver) else {
                panic!("not recorded");
            };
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
            assert!(matches!(found, Found::Click { target, .. } if target == expected));
        }
    }

    #[test]
    fn pressing_a_control_that_opens_a_menu_is_a_click_on_the_control() {
        // The menu is there by the time of the lookup, but macOS says what was pressed.
        let Found::Click { target, .. } = with_menu(button()).look(AT, HERE) else {
            panic!("not recorded");
        };
        assert!(
            matches!(&target, Target::Accessibility { role, .. } if role == "AXButton"),
            "{target:?}"
        );
        // In the menu.
        let Found::Click { target, .. } = with_menu(button()).look(AT, Some(2)) else {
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
            let Found::Click { target, .. } = watch.look(AT, Some(receiver)) else {
                panic!("not recorded");
            };
            match target {
                Target::Accessibility { role, .. } => assert_eq!(role, expected),
                // The menu itself is no control.
                Target::Fallback { .. } => assert_eq!(expected, "AXMenu"),
            }
        }
        // It was pressed in the window, behind the sheet.
        let Found::Click { target, .. } = watch.look(AT, HERE) else {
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

    /// Windows 1 and 3 of the app are selected, with window 3 active and beside window 1. A
    /// sheet, element 4 with the button 5 in it, belongs to `owner` and is in front of both.
    fn with_sheet_of(owner: u32) -> Watch<Fake> {
        let watch = ready(button());
        watch.selection.add(select(3, APP));
        let beside = window(3, APP, 0, (600.0, 100.0, 300.0, 400.0));
        watch.source.open_window(beside);
        watch
            .source
            .open(4, "AXSheet", owner, (500.0, 100.0, 200.0, 200.0));
        let button = window(5, APP, 0, (560.0, 180.0, 80.0, 40.0)).frame;
        watch.source.add(5, "AXButton", 4, button);
        watch
    }

    const IN_SHEET: CGPoint = CGPoint { x: 600.0, y: 200.0 };

    #[test]
    fn a_click_in_a_sheet_belongs_to_the_selected_window_that_the_sheet_is_in() {
        for receiver in [Some(4), None] {
            let found = with_sheet_of(3).look(IN_SHEET, receiver);
            let Found::Click { window, target } = found else {
                panic!("{found:?}");
            };
            assert_eq!(window, clicked(3));
            let Target::Accessibility { role, bounds, .. } = target else {
                panic!("{target:?}");
            };
            assert_eq!(role, "AXButton");
            // Relative to window 3, not window 1.
            assert_eq!(bounds.map(|bounds| bounds.x), Some(-40.0));
        }
    }

    #[test]
    fn a_click_in_a_sheet_of_an_inactive_window_is_kept_only_if_the_sheet_is_tied() {
        let look = |prepare: &dyn Fn(&Fake)| {
            let mut watch = with_sheet_of(1);
            // Another app's selected window is active, away from all of them.
            watch.selection.add(select(6, OTHER));
            let away = window(6, OTHER, 0, (1000.0, 100.0, 300.0, 200.0));
            watch.source.open_window(away);
            prepare(&watch.source);
            watch.look(IN_SHEET, Some(4))
        };
        let found = look(&|_| {});
        assert!(matches!(found, Found::Click { window, .. } if window == clicked(1)));
        // A prompt of another process in a corner of it.
        let prompt = window(7, APP, 0, (500.0, 240.0, 60.0, 60.0)).frame;
        let found = look(&|app| {
            app.add(7, "AXGroup", 4, prompt);
            app.change(7, |prompt| prompt.pid = OTHER);
        });
        assert_eq!(found, Found::Unchecked);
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
