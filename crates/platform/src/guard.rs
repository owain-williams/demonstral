//! Whether the selected window is safely in use. Reports only the facts that
//! `demonstral-policy` needs, never which other app or window it saw.

mod look;

pub use look::Found;

use demonstral_policy::{Focus, Surroundings, WindowOwnership};
use objc2::rc::autoreleasepool;
use objc2_app_kit::NSWorkspace;
use objc2_application_services::AXError;
use objc2_core_foundation::CGRect;

use crate::{
    Permission, Window,
    accessibility::{Attribute, Element, Secure},
    is_granted, on_screen_windows,
    windows::{SMALLEST, all_windows},
};

/// The window level of open menus.
const MENU: i32 = 101;
/// The levels of the Dock and the menu bar, which are always there and belong to no window.
const FURNITURE: [i32; 2] = [20, 24];

#[link(name = "Carbon", kind = "framework")]
unsafe extern "C" {
    safe fn IsSecureEventInputEnabled() -> u8;
}

/// Whether any app has turned on the system's secure input mode.
pub fn secure_input() -> bool {
    IsSecureEventInputEnabled() != 0
}

/// Windows with their frames, where those are readable.
type Framed<E> = Vec<(E, Option<CGRect>)>;

/// What the guard asks of macOS and of the selected app, so that tests can stand in for both.
trait Source {
    /// A window as Accessibility knows it.
    type Element: Clone + PartialEq;

    fn has_permissions(&self) -> bool;
    fn secure_input(&self) -> bool;
    /// Front to back.
    fn on_screen_windows(&self) -> Vec<Window>;
    /// Also those that are minimised, hidden, on another desktop or closed but kept.
    fn all_windows(&self) -> Vec<Window>;
    fn frontmost_app(&self) -> Option<i32>;
    /// The app's windows, including minimised ones.
    fn app_windows(&self) -> Result<Framed<Self::Element>, AXError>;
    fn focused_window(&self) -> Result<Self::Element, AXError>;
    /// Whether the control that has focus is secure.
    fn focused_control(&self) -> Result<Secure, AXError>;
    /// Whether it is certainly neither a sheet nor a dialog.
    fn is_ordinary(&self, window: &Self::Element) -> bool;
    /// Whether the window is known to be closed.
    fn is_gone(&self, window: &Self::Element) -> bool;
}

/// The real thing, for one app.
struct Mac(Element);

impl Source for Mac {
    type Element = Element;

    fn has_permissions(&self) -> bool {
        Permission::ALL.into_iter().all(is_granted)
    }

    fn secure_input(&self) -> bool {
        secure_input()
    }

    fn on_screen_windows(&self) -> Vec<Window> {
        on_screen_windows()
    }

    fn all_windows(&self) -> Vec<Window> {
        all_windows()
    }

    fn frontmost_app(&self) -> Option<i32> {
        let front = NSWorkspace::sharedWorkspace().frontmostApplication();
        front.map(|app| app.processIdentifier())
    }

    fn app_windows(&self) -> Result<Framed<Element>, AXError> {
        let windows = self.0.windows()?.into_iter();
        Ok(windows
            .map(|window| {
                let frame = window.frame();
                (window, frame)
            })
            .collect())
    }

    fn focused_window(&self) -> Result<Element, AXError> {
        self.0.element(Attribute::FocusedWindow)
    }

    fn focused_control(&self) -> Result<Secure, AXError> {
        let focused = self.0.element(Attribute::FocusedElement)?;
        Ok(focused.secure())
    }

    fn is_ordinary(&self, window: &Element) -> bool {
        window
            .text(Attribute::Subrole)
            .is_ok_and(|subrole| subrole == "AXStandardWindow")
    }

    fn is_gone(&self, window: &Element) -> bool {
        window.text(Attribute::Role) == Err(AXError::InvalidUIElement)
    }
}

/// Watches over one selected window.
pub struct Guard(Watch<Mac>);

impl Guard {
    pub fn new(id: u32, pid: i32) -> Self {
        Self(Watch::new(id, pid, Mac(Element::application(pid))))
    }

    /// Checks everything once. Waits for the selected app to answer, so call it away from
    /// the UI thread.
    pub fn surroundings(&mut self) -> Surroundings {
        autoreleasepool(|_| self.0.check())
    }
}

struct Watch<S: Source> {
    id: u32,
    pid: i32,
    source: S,
    /// The window as Accessibility knows it, once identified for certain. Kept after the
    /// window has closed, because that is how the closing is recognised.
    window: Option<S::Element>,
}

impl<S: Source> Watch<S> {
    fn new(id: u32, pid: i32, source: S) -> Self {
        Self {
            id,
            pid,
            source,
            window: None,
        }
    }

    fn check(&mut self) -> Surroundings {
        let windows = self.source.on_screen_windows();
        let selected = self.selected(&windows);
        // Even if another app is active: the window may close before this one ever is.
        if let Some(window) = selected {
            self.identify(window.frame);
        }
        let mut surroundings = Surroundings {
            has_permissions: self.source.has_permissions(),
            window_exists: selected.is_some() || self.exists_off_screen(),
            active: WindowOwnership::Unknown,
            focus: Focus::Ordinary,
            secure_input: self.source.secure_input(),
        };
        if !surroundings.has_permissions || !surroundings.window_exists {
            return surroundings;
        }

        match self.source.frontmost_app() {
            None => return surroundings,
            Some(pid) if pid != self.pid => {
                surroundings.active = WindowOwnership::Unselected;
                return surroundings;
            }
            Some(_) => {}
        }
        let checked = if selected.is_some() {
            self.active()
        } else {
            Ok(WindowOwnership::Unknown)
        }
        .and_then(|active| Ok((active, self.focus()?)));
        match checked {
            Ok((active, focus)) => {
                surroundings.active = if active.permits_capture() && is_covered(&windows, self.id) {
                    WindowOwnership::Unknown
                } else {
                    active
                };
                surroundings.focus = focus;
            }
            // The permission check can be slower to notice.
            Err(Refused) => surroundings.has_permissions = false,
        }
        surroundings
    }

    fn selected<'a>(&self, windows: &'a [Window]) -> Option<&'a Window> {
        windows
            .iter()
            .find(|window| (window.id, window.pid) == (self.id, self.pid))
    }

    /// Finds the element of the selected window, which was just on screen at `frame`, unless
    /// a working one is known. The old one is kept until there is another.
    fn identify(&mut self, frame: CGRect) {
        let is_known = self
            .window
            .as_ref()
            .is_some_and(|window| !self.source.is_gone(window));
        if is_known {
            return;
        }
        let Ok(windows) = self.source.app_windows() else {
            return;
        };
        let mut matching = windows
            .into_iter()
            .filter(|(_, found)| *found == Some(frame));
        let (Some((window, _)), None) = (matching.next(), matching.next()) else {
            return;
        };
        // If the window closed meanwhile, this is another one in the same place.
        let now = self.source.on_screen_windows();
        if self
            .selected(&now)
            .is_some_and(|window| window.frame == frame)
        {
            self.window = Some(window);
        }
    }

    /// The window server keeps some windows after they are closed, and Accessibility knows
    /// better which are gone.
    fn exists_off_screen(&self) -> bool {
        let windows = self.source.all_windows();
        let Some(listed) = self.selected(&windows) else {
            return false;
        };
        if let Some(window) = &self.window {
            return !self.source.is_gone(window);
        }
        // It was never identified, so see whether the app still has a window like it. If
        // that cannot be told, do not claim that it closed: recording is suspended anyway.
        self.source.app_windows().map_or(true, |windows| {
            windows
                .iter()
                .any(|(_, frame)| frame.is_none_or(|frame| frame == listed.frame))
        })
    }

    /// Whose window is active within the selected app.
    fn active(&self) -> Result<WindowOwnership, Refused> {
        let focused = match self.source.focused_window() {
            Ok(focused) => focused,
            Err(AXError::APIDisabled) => return Err(Refused),
            Err(_) => return Ok(WindowOwnership::Unknown),
        };
        let Some(window) = &self.window else {
            return Ok(WindowOwnership::Unknown);
        };
        Ok(if focused == *window {
            WindowOwnership::Selected
        } else if !self.source.is_gone(window) && self.source.is_ordinary(&focused) {
            WindowOwnership::Unselected
        } else {
            // A sheet or dialog may belong to the selected window. If its element is gone,
            // the next check finds another, or that the window has closed.
            WindowOwnership::Unknown
        })
    }

    fn focus(&self) -> Result<Focus, Refused> {
        // The control can disappear between the two questions, so ask once more.
        for _ in 0..2 {
            let focus = focus(self.source.focused_control())?;
            if focus != Focus::Unknown {
                return Ok(focus);
            }
        }
        Ok(Focus::Unknown)
    }
}

/// macOS refused Accessibility for lack of permission.
#[derive(Debug, PartialEq, Eq)]
struct Refused;

/// What asking an app for its focused control says about focus.
fn focus(focused: Result<Secure, AXError>) -> Result<Focus, Refused> {
    match focused {
        Ok(Secure::Yes) => Ok(Focus::Secure),
        Ok(Secure::No) => Ok(Focus::Ordinary),
        // Nothing has focus.
        Err(AXError::NoValue) => Ok(Focus::Ordinary),
        Err(AXError::APIDisabled) => Err(Refused),
        // Includes an app that never reports focus, where a secure field would go unnoticed.
        Ok(Secure::Unknown) | Err(_) => Ok(Focus::Unknown),
    }
}

/// Whether any app has a menu open, or a window in front of the selected one, such as a
/// sheet, popup or system dialog. A dialog can take over without its app becoming active,
/// so it does not matter whose it is. Nothing here can tell whether it belongs to the
/// selected window. `windows` is front to back.
fn is_covered(windows: &[Window], id: u32) -> bool {
    let Some(index) = windows.iter().position(|window| window.id == id) else {
        return true;
    };
    let selected = windows[index].frame;
    // The recorder panel is at the level of menus, and stays in front.
    let own = std::process::id() as i32;
    windows[..index].iter().any(|window| {
        // Tooltips and status bars are smaller than any window or list of choices.
        let is_large = window.frame.size.width >= SMALLEST && window.frame.size.height >= SMALLEST;
        window.pid != own
            && window.alpha > 0.0
            && !FURNITURE.contains(&window.layer)
            && (window.layer == MENU || is_large && overlap(window.frame, selected))
    })
}

fn overlap(a: CGRect, b: CGRect) -> bool {
    let apart = |a_start: f64, a_length: f64, b_start: f64, b_length: f64| {
        a_start + a_length <= b_start || b_start + b_length <= a_start
    };
    !apart(a.origin.x, a.size.width, b.origin.x, b.size.width)
        && !apart(a.origin.y, a.size.height, b.origin.y, b.size.height)
}

#[cfg(test)]
mod tests {
    use std::cell::{Cell, RefCell};

    use demonstral_engine::LabelSource;
    use demonstral_policy::SuspendReason;
    use objc2_core_foundation::{CGPoint, CGSize};

    use super::*;

    pub const APP: i32 = 7;
    pub const OTHER: i32 = 8;

    pub fn window(
        id: u32,
        pid: i32,
        layer: i32,
        (x, y, width, height): (f64, f64, f64, f64),
    ) -> Window {
        Window {
            id,
            pid,
            layer,
            frame: CGRect {
                origin: CGPoint { x, y },
                size: CGSize { width, height },
            },
            alpha: 1.0,
            is_on_screen: true,
            title: Some("Synthetic".into()),
        }
    }

    #[test]
    fn a_menu_or_window_in_front_covers_the_window_whoever_owns_it() {
        // On a display left of the main one.
        let selected = window(1, APP, 0, (-900.0, 100.0, 500.0, 400.0));
        let covered = |front: Window| is_covered(&[front, selected.clone()], 1);
        let on_top = (-800.0, 130.0, 300.0, 200.0);

        for pid in [APP, OTHER] {
            // A sheet or dialog, a system dialog, and a menu with one item elsewhere.
            assert!(covered(window(2, pid, 0, on_top)));
            assert!(covered(window(2, pid, 8, on_top)));
            assert!(covered(window(2, pid, MENU, (0.0, 24.0, 120.0, 30.0))));

            // Beside the window, a tooltip on it, and an invisible window.
            assert!(!covered(window(2, pid, 0, (-400.0, 100.0, 300.0, 200.0))));
            assert!(!covered(window(2, pid, 0, (-800.0, 130.0, 200.0, 20.0))));
            let mut invisible = window(2, pid, 0, on_top);
            invisible.alpha = 0.0;
            assert!(!covered(invisible));

            // Behind it.
            let behind = window(2, pid, 0, on_top);
            assert!(!is_covered(&[selected.clone(), behind], 1));
        }
        // Not on screen at all.
        assert!(is_covered(&[], 1));
    }

    #[test]
    fn the_recorder_panel_dock_and_menu_bar_do_not_cover_the_window() {
        let everywhere = (0.0, 0.0, 1920.0, 1080.0);
        let selected = window(1, APP, 0, everywhere);
        let own = std::process::id() as i32;
        for front in [
            window(2, own, MENU, (1500.0, 50.0, 320.0, 360.0)),
            window(2, OTHER, 20, everywhere),
            window(2, OTHER, 24, (0.0, 0.0, 1920.0, 44.0)),
            window(2, OTHER, 25, (1700.0, 0.0, 144.0, 30.0)),
        ] {
            assert!(
                !is_covered(&[front.clone(), selected.clone()], 1),
                "{front:?}"
            );
        }
    }

    #[test]
    fn focus_is_safe_only_if_the_app_can_report_it() {
        for (focused, expected) in [
            (Ok(Secure::Yes), Ok(Focus::Secure)),
            (Ok(Secure::No), Ok(Focus::Ordinary)),
            (Ok(Secure::Unknown), Ok(Focus::Unknown)),
            (Err(AXError::NoValue), Ok(Focus::Ordinary)),
            (Err(AXError::AttributeUnsupported), Ok(Focus::Unknown)),
            (Err(AXError::CannotComplete), Ok(Focus::Unknown)),
            (Err(AXError::APIDisabled), Err(Refused)),
        ] {
            assert_eq!(focus(focused), expected, "{focused:?}");
        }
    }

    const PLACE: (f64, f64, f64, f64) = (100.0, 100.0, 500.0, 400.0);

    /// What a click finds: element 50, usually in window 1.
    pub struct Control {
        pub found: Result<u32, AXError>,
        pub role: Result<String, AXError>,
        pub title: Result<String, AXError>,
        pub description: Result<String, AXError>,
        pub secure: Secure,
        pub parent: Result<u32, AXError>,
        pub parent_role: &'static str,
        pub parent_secure: Secure,
    }

    impl Default for Control {
        fn default() -> Self {
            Self {
                found: Ok(50),
                role: Err(AXError::NoValue),
                title: Err(AXError::NoValue),
                description: Err(AXError::NoValue),
                secure: Secure::No,
                parent: Ok(1),
                parent_role: "AXWindow",
                parent_secure: Secure::No,
            }
        }
    }

    /// An app that keeps closed windows in the window list, as some do. Its elements are
    /// window IDs.
    pub struct Fake {
        pub front: Cell<i32>,
        pub on_screen: RefCell<Vec<Window>>,
        off_screen: RefCell<Vec<Window>>,
        /// Windows that Accessibility knows.
        open: RefCell<Vec<Window>>,
        focused: Cell<u32>,
        answers: Cell<bool>,
        /// Closes this window as soon as the app is next asked for its windows, or for the
        /// one that has focus.
        closes_during_check: Cell<Option<u32>>,
        pub focused_secure: Cell<Secure>,
        pub app_at: Cell<Result<i32, AXError>>,
        pub control: RefCell<Control>,
        pub was_asked_for_control: Cell<bool>,
    }

    impl Fake {
        /// Shows window 1, while another app is active.
        pub fn watched() -> Watch<Self> {
            let selected = window(1, APP, 0, PLACE);
            let fake = Self {
                front: Cell::new(OTHER),
                on_screen: vec![selected.clone()].into(),
                off_screen: RefCell::default(),
                open: vec![selected].into(),
                focused: Cell::new(1),
                answers: Cell::new(true),
                closes_during_check: Cell::new(None),
                focused_secure: Cell::new(Secure::No),
                app_at: Cell::new(Err(AXError::NoValue)),
                control: RefCell::default(),
                was_asked_for_control: Cell::new(false),
            };
            Watch::new(1, APP, fake)
        }

        fn close(&self, id: u32) {
            self.minimise(id);
            self.open.borrow_mut().retain(|window| window.id != id);
        }

        /// Takes a window off screen without closing it.
        fn minimise(&self, id: u32) {
            let mut on_screen = self.on_screen.borrow_mut();
            if let Some(index) = on_screen.iter().position(|window| window.id == id) {
                self.off_screen.borrow_mut().push(on_screen.remove(index));
            }
        }

        fn asked(&self) -> Result<(), AXError> {
            if let Some(id) = self.closes_during_check.take() {
                self.close(id);
            }
            if self.answers.get() {
                Ok(())
            } else {
                Err(AXError::CannotComplete)
            }
        }
    }

    impl Source for Fake {
        type Element = u32;

        fn has_permissions(&self) -> bool {
            true
        }

        fn secure_input(&self) -> bool {
            false
        }

        fn on_screen_windows(&self) -> Vec<Window> {
            self.on_screen.borrow().clone()
        }

        fn all_windows(&self) -> Vec<Window> {
            [self.on_screen_windows(), self.off_screen.borrow().clone()].concat()
        }

        fn frontmost_app(&self) -> Option<i32> {
            Some(self.front.get())
        }

        fn app_windows(&self) -> Result<Framed<u32>, AXError> {
            self.asked()?;
            let open = self.open.borrow();
            Ok(open.iter().map(|w| (w.id, Some(w.frame))).collect())
        }

        fn focused_window(&self) -> Result<u32, AXError> {
            self.asked()?;
            Ok(self.focused.get())
        }

        fn focused_control(&self) -> Result<Secure, AXError> {
            Ok(self.focused_secure.get())
        }

        fn is_ordinary(&self, _: &u32) -> bool {
            true
        }

        fn is_gone(&self, id: &u32) -> bool {
            !self.open.borrow().iter().any(|window| window.id == *id)
        }
    }

    impl look::Controls for Fake {
        fn app_at(&self, _: CGPoint) -> Result<i32, AXError> {
            self.app_at.get()
        }

        fn control_at(&self, _: CGPoint) -> Result<u32, AXError> {
            self.was_asked_for_control.set(true);
            self.control.borrow().found
        }

        fn parent(&self, element: &u32) -> Result<u32, AXError> {
            assert_eq!(*element, 50, "a window has no parent to follow");
            self.control.borrow().parent
        }

        fn secure(&self, element: &u32) -> Secure {
            let control = self.control.borrow();
            if *element == 50 {
                control.secure
            } else {
                control.parent_secure
            }
        }

        fn role(&self, element: &u32) -> Result<String, AXError> {
            let control = self.control.borrow();
            if Ok(*element) == control.found {
                control.role.clone()
            } else {
                Ok(control.parent_role.into())
            }
        }

        fn label(&self, _: &u32, source: LabelSource) -> Result<String, AXError> {
            let control = self.control.borrow();
            match source {
                LabelSource::Title => control.title.clone(),
                LabelSource::Description => control.description.clone(),
            }
        }

        fn frame(&self, _: &u32) -> Option<CGRect> {
            Some(window(50, APP, 0, (120.0, 140.0, 80.0, 30.0)).frame)
        }
    }

    const CLOSED: Option<SuspendReason> = Some(SuspendReason::WindowClosed);
    const ELSEWHERE: Option<SuspendReason> = Some(SuspendReason::OutsideScope);
    const UNKNOWN: Option<SuspendReason> = Some(SuspendReason::UnknownWindow);

    #[test]
    fn a_window_closed_before_its_app_was_ever_active_is_recognised() {
        let mut watch = Fake::watched();
        assert_eq!(watch.check().risk(), ELSEWHERE);
        watch.source.close(1);
        for front in [OTHER, APP] {
            watch.source.front.set(front);
            assert_eq!(watch.check().risk(), CLOSED);
        }
    }

    #[test]
    fn a_window_closed_before_it_was_identified_is_recognised() {
        // Closed before the first check, or while the app did not answer.
        for is_checked in [false, true] {
            let mut watch = Fake::watched();
            if is_checked {
                watch.source.answers.set(false);
                assert_eq!(watch.check().risk(), ELSEWHERE);
            }
            watch.source.close(1);
            if is_checked {
                // It cannot be told yet, but nothing may be captured either.
                assert_eq!(watch.check().risk(), ELSEWHERE);
                watch.source.answers.set(true);
            }
            assert_eq!(watch.window, None);
            assert_eq!(watch.check().risk(), CLOSED);
        }
    }

    #[test]
    fn a_window_closed_during_a_check_is_recognised_by_the_next() {
        for is_identified in [false, true] {
            let mut watch = Fake::watched();
            // Another window in the same place must not be taken for it.
            let other = window(2, APP, 0, PLACE);
            if is_identified {
                watch.check();
                assert_eq!(watch.window, Some(1));
            }
            watch.source.on_screen.borrow_mut().push(other.clone());
            watch.source.open.borrow_mut().push(other);
            watch.source.focused.set(2);
            watch.source.front.set(APP);
            watch.source.closes_during_check.set(Some(1));
            assert_eq!(watch.check().risk(), UNKNOWN);
            assert_ne!(watch.window, Some(2));
            if is_identified {
                assert_eq!(watch.check().risk(), CLOSED);
            } else {
                // Its twin leaves it open which one closed, so nothing is claimed.
                assert_eq!(watch.check().risk(), UNKNOWN);
                watch.source.close(2);
                assert_eq!(watch.check().risk(), CLOSED);
            }
        }
    }

    #[test]
    fn a_window_that_is_only_off_screen_is_not_taken_for_closed() {
        for is_identified in [false, true] {
            let mut watch = Fake::watched();
            watch.source.front.set(APP);
            if is_identified {
                assert_eq!(watch.check().risk(), None);
            }
            watch.source.minimise(1);
            assert_eq!(watch.check().risk(), UNKNOWN);
            let back = watch.source.off_screen.borrow_mut().remove(0);
            watch.source.on_screen.borrow_mut().push(back);
            assert_eq!(watch.check().risk(), None);
        }
    }

    #[test]
    fn a_new_element_for_the_same_window_replaces_the_old_one() {
        let mut watch = Fake::watched();
        watch.source.front.set(APP);
        // An element that no longer works, although the window is still on screen.
        watch.window = Some(9);
        assert_eq!(watch.check().risk(), None);
        assert_eq!(watch.window, Some(1));
    }
}
