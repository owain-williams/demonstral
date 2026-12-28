//! Whether a selected window is safely in use, and which. Of anything else it reports only the
//! facts that `demonstral-policy` needs, and the number of a window that the user could add.

mod look;
mod tie;

pub use look::Found;

use std::{
    collections::HashMap,
    thread,
    time::{Duration, Instant},
};

use demonstral_engine::{SelectedWindow, WindowContext};
use demonstral_policy::{Focus, Surroundings, SuspendReason, WindowOwnership};
use objc2::rc::autoreleasepool;
use objc2_app_kit::NSWorkspace;
use objc2_application_services::AXError;
use objc2_core_foundation::{CGPoint, CGRect};

use crate::{
    Permission, Selected, Selection, Window,
    accessibility::{Attribute, Element, Secure},
    is_granted, on_screen_windows,
    windows::{SMALLEST, all_windows, is_on_screen},
};

/// The window level of open menus.
const MENU: i32 = 101;
/// The levels of the Dock and the menu bar, which are always there and belong to no window.
const FURNITURE: [i32; 2] = [20, 24];
/// How long a menu, sheet or dialog that has just opened may take until it can be tied to its
/// window. Nothing is captured in that time.
const OPENING: Duration = Duration::from_millis(250);
/// How often to look again in that time.
const LOOK_AGAIN: Duration = Duration::from_millis(50);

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

/// What the guard asks of macOS and of the recorded apps, so that tests can stand in for both.
trait Source {
    /// A window as Accessibility knows it.
    type Element: Clone + PartialEq;

    fn has_permissions(&self) -> bool;
    fn secure_input(&self) -> bool;
    /// Front to back.
    fn on_screen_windows(&self) -> Vec<Window>;
    /// Also those that are minimised, hidden, on another desktop or closed but kept.
    fn all_windows(&self) -> Vec<Window>;
    /// Also knows windows that the lists leave out, such as the desktop.
    fn is_on_screen(&self, id: u32) -> bool;
    fn frontmost_app(&self) -> Option<i32>;
    /// An app's windows, including minimised ones.
    fn app_windows(&self, pid: i32) -> Result<Framed<Self::Element>, AXError>;
    fn focused_window(&self, pid: i32) -> Result<Self::Element, AXError>;
    /// Whether the control that has focus in an app is secure.
    fn focused_control(&self, pid: i32) -> Result<Secure, AXError>;
    /// Whether it is certainly neither a sheet nor a dialog.
    fn is_ordinary(&self, window: &Self::Element) -> bool;
    /// Whether the window is known to be closed.
    fn is_gone(&self, window: &Self::Element) -> bool;
    /// An app's element at a point.
    fn control_at(&self, pid: i32, point: CGPoint) -> Result<Self::Element, AXError>;
    fn parent(&self, element: &Self::Element) -> Result<Self::Element, AXError>;
    fn role(&self, element: &Self::Element) -> Result<String, AXError>;
    fn frame(&self, element: &Self::Element) -> Option<CGRect>;
    /// The process that answers for an element.
    fn pid(&self, element: &Self::Element) -> Result<i32, AXError>;
    /// Lets a moment pass.
    fn wait(&self);
}

/// The real thing.
struct Mac;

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

    fn is_on_screen(&self, id: u32) -> bool {
        is_on_screen(id)
    }

    fn frontmost_app(&self) -> Option<i32> {
        let front = NSWorkspace::sharedWorkspace().frontmostApplication();
        front.map(|app| app.processIdentifier())
    }

    fn app_windows(&self, pid: i32) -> Result<Framed<Element>, AXError> {
        let windows = Element::application(pid).windows()?.into_iter();
        Ok(windows
            .map(|window| {
                let frame = window.frame();
                (window, frame)
            })
            .collect())
    }

    fn focused_window(&self, pid: i32) -> Result<Element, AXError> {
        Element::application(pid).element(Attribute::FocusedWindow)
    }

    fn focused_control(&self, pid: i32) -> Result<Secure, AXError> {
        let focused = Element::application(pid).element(Attribute::FocusedElement)?;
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

    fn control_at(&self, pid: i32, point: CGPoint) -> Result<Element, AXError> {
        Element::application(pid).at(point)
    }

    fn parent(&self, element: &Element) -> Result<Element, AXError> {
        element.element(Attribute::Parent)
    }

    fn role(&self, element: &Element) -> Result<String, AXError> {
        element.text(Attribute::Role)
    }

    fn frame(&self, element: &Element) -> Option<CGRect> {
        element.frame()
    }

    fn pid(&self, element: &Element) -> Result<i32, AXError> {
        element.pid()
    }

    fn wait(&self) {
        thread::sleep(LOOK_AGAIN);
    }
}

/// What one check found.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Moment {
    pub surroundings: Surroundings,
    /// The selected window that is active, if one is.
    pub window: Option<SelectedWindow>,
    /// An active window that is not selected, although another one of its app is, so that the
    /// user can be offered to add it. Only its number: nothing else about it is passed on.
    pub addable: Option<u32>,
}

/// Watches over the selected windows.
pub struct Guard(Watch<Mac>);

impl Guard {
    pub fn new(selection: Selection) -> Self {
        Self(Watch::new(selection, Mac))
    }

    /// Checks everything once. Waits for the active app to answer, so call it away from the UI
    /// thread. If the window in use has closed, only one of the guards of a selection says so,
    /// and only once, unless no window is left.
    pub fn check(&mut self) -> Moment {
        autoreleasepool(|_| self.0.check())
    }

    /// The selected window `id`, followed by the menus, sheets and dialogs tied to it, back to
    /// front. `None` if it is not on screen, or if it is not certain that everything in front
    /// of it is tied to it. Other selected windows may be in front, and are left out.
    pub(crate) fn in_view(&mut self, id: u32) -> Option<Vec<Window>> {
        self.0.in_view(id)
    }
}

struct Watch<S: Source> {
    selection: Selection,
    source: S,
    /// The windows as Accessibility knows them, by ID, once identified for certain. Kept after
    /// a window has closed, because that is how the closing is recognised.
    elements: HashMap<u32, S::Element>,
    /// Windows in which another process was seen to show something. They are not tied again,
    /// because an open menu could hide it later.
    shared: Vec<u32>,
}

/// What is active, as far as it can be told.
struct Active {
    ownership: WindowOwnership,
    window: Option<SelectedWindow>,
    addable: Option<u32>,
    focus: Focus,
    /// Whether the only thing in doubt is a window of the active app.
    is_opening: bool,
}

impl Active {
    fn other(ownership: WindowOwnership) -> Self {
        Self {
            ownership,
            window: None,
            addable: None,
            focus: Focus::Ordinary,
            is_opening: false,
        }
    }
}

impl<S: Source> Watch<S> {
    fn new(selection: Selection, source: S) -> Self {
        Self {
            selection,
            source,
            elements: HashMap::new(),
            shared: Vec::new(),
        }
    }

    /// If something of the active app has just opened in front of its selected window, waits a
    /// little for it to become clear what it is.
    fn check(&mut self) -> Moment {
        let started = Instant::now();
        loop {
            let (moment, is_opening) = self.check_once();
            if !is_opening
                || moment.surroundings.risk() != Some(SuspendReason::UnknownWindow)
                || started.elapsed() >= OPENING
            {
                return moment;
            }
            self.source.wait();
        }
    }

    /// Also returns whether the only thing in doubt is a window of the active app.
    fn check_once(&mut self) -> (Moment, bool) {
        let selection = self.selection.windows();
        let windows = self.source.on_screen_windows();
        // Even if another app is active: a window may close before it ever is.
        self.identify_all(&selection, &windows);
        let mut moment = Moment {
            surroundings: Surroundings {
                has_permissions: self.source.has_permissions(),
                window_exists: selection.iter().any(|one| self.exists(one, &windows)),
                active: WindowOwnership::Unknown,
                focus: Focus::Ordinary,
                secure_input: self.source.secure_input(),
            },
            window: None,
            addable: None,
        };
        let surroundings = &mut moment.surroundings;
        if !surroundings.has_permissions || !surroundings.window_exists {
            return (moment, false);
        }
        let is_opening = match self.active(&selection, &windows) {
            Ok(active) => {
                surroundings.active = active.ownership;
                surroundings.focus = active.focus;
                moment.window = active.window;
                moment.addable = active.addable;
                active.is_opening
            }
            // The permission check can be slower to notice.
            Err(Refused) => {
                surroundings.has_permissions = false;
                return (moment, false);
            }
        };
        let now_active = moment.window.as_ref().map(|window| window.id);
        if let Some(last) = self.selection.last_active()
            && now_active != Some(last)
            && let Some(last) = selection.iter().find(|selected| selected.id == last)
            // Asked again, because its closing may be why another window is active.
            && !self.exists(last, &self.source.on_screen_windows())
            && self.selection.take_closed(last.id)
        {
            moment.surroundings.window_exists = false;
        } else if let Some(id) = now_active {
            self.selection.set_active(id);
        }
        (moment, is_opening)
    }

    fn in_view(&mut self, id: u32) -> Option<Vec<Window>> {
        let selection = self.selection.windows();
        let selected = selection.iter().find(|selected| selected.id == id)?;
        let windows = self.source.on_screen_windows();
        let window = listed(&windows, selected)?.clone();
        if !in_front(&windows, id, &selection)?.is_empty() {
            self.identify_all(&selection, &windows);
        }
        let tied = self.tied(&windows, selected, &selection)?;
        Some(std::iter::once(window).chain(tied).collect())
    }

    /// The windows in front of a selected one, back to front, if every one of them is certainly
    /// tied to it.
    fn tied(
        &mut self,
        windows: &[Window],
        selected: &Selected,
        selection: &[Selected],
    ) -> Option<Vec<Window>> {
        self.shared
            .retain(|id| windows.iter().any(|window| window.id == *id));
        let until = Instant::now() + tie::BUDGET;
        let in_front = in_front(windows, selected.id, selection)?.into_iter().rev();
        in_front
            .map(|window| {
                self.is_tied(windows, window, selected, until)
                    .then(|| window.clone())
            })
            .collect()
    }

    /// Finds the elements of those selected windows that are on screen.
    fn identify_all(&mut self, selection: &[Selected], windows: &[Window]) {
        for selected in selection {
            if let Some(window) = listed(windows, selected) {
                self.identify(selected, window.frame);
            }
        }
    }

    /// Finds the element of a selected window, which was just on screen at `frame`, unless a
    /// working one is known. The old one is kept until there is another.
    fn identify(&mut self, selected: &Selected, frame: CGRect) {
        let is_known = self
            .elements
            .get(&selected.id)
            .is_some_and(|window| !self.source.is_gone(window));
        if is_known {
            return;
        }
        let Ok(windows) = self.source.app_windows(selected.pid) else {
            return;
        };
        // Another selected window can have the same frame, but once it is known, this is not it.
        let is_another = |window: &S::Element| {
            let mut others = self.elements.iter().filter(|(id, _)| **id != selected.id);
            others.any(|(_, known)| known == window && !self.source.is_gone(known))
        };
        let mut matching: Vec<_> = windows
            .into_iter()
            .filter(|(window, found)| *found == Some(frame) && !is_another(window))
            .collect();
        let (Some((window, _)), true) = (matching.pop(), matching.is_empty()) else {
            return;
        };
        // If the window closed meanwhile, this is another one in the same place.
        let now = self.source.on_screen_windows();
        if listed(&now, selected).is_some_and(|window| window.frame == frame) {
            self.elements.insert(selected.id, window);
        }
    }

    /// Whether a selected window still exists, even if it is minimised or hidden.
    fn exists(&self, selected: &Selected, on_screen: &[Window]) -> bool {
        listed(on_screen, selected).is_some() || self.exists_off_screen(selected)
    }

    /// The window server keeps some windows after they are closed, and Accessibility knows
    /// better which are gone.
    fn exists_off_screen(&self, selected: &Selected) -> bool {
        let windows = self.source.all_windows();
        let Some(listed) = listed(&windows, selected) else {
            return false;
        };
        if let Some(window) = self.elements.get(&selected.id) {
            return !self.source.is_gone(window);
        }
        // It was never identified, so see whether the app still has a window like it. If
        // that cannot be told, do not claim that it closed: recording is suspended anyway.
        self.source
            .app_windows(selected.pid)
            .map_or(true, |windows| {
                windows
                    .iter()
                    .any(|(_, frame)| frame.is_none_or(|frame| frame == listed.frame))
            })
    }

    /// Whose window is active, and what has focus if its app has a selected window.
    /// `windows` are those on screen, front to back.
    fn active(&mut self, selection: &[Selected], windows: &[Window]) -> Result<Active, Refused> {
        let Some(front) = self.source.frontmost_app() else {
            return Ok(Active::other(WindowOwnership::Unknown));
        };
        let of_app: Vec<_> = selection.iter().filter(|one| one.pid == front).collect();
        if of_app.is_empty() {
            return Ok(Active::other(WindowOwnership::Unselected));
        }
        let mut active = match self.source.focused_window(front) {
            Ok(focused) => self.classify(&focused, &of_app, windows),
            Err(AXError::APIDisabled) => return Err(Refused),
            Err(_) => Active::other(WindowOwnership::Unknown),
        };
        let owner = active.window.as_ref().map(|window| window.id);
        let is_opening = of_app
            .iter()
            .filter(|selected| owner.is_none_or(|id| id == selected.id))
            .filter_map(|selected| in_front(windows, selected.id, selection))
            .any(|in_front| in_front.iter().all(|window| window.pid == front));
        if let Some(selected) = of_app.iter().find(|selected| Some(selected.id) == owner)
            && self.tied(windows, selected, selection).is_none()
        {
            active = Active::other(WindowOwnership::Unknown);
        }
        active.is_opening = is_opening;
        active.focus = self.focus(front)?;
        Ok(active)
    }

    /// Compares the window that has focus with the selected ones of its app.
    fn classify(&self, focused: &S::Element, of_app: &[&Selected], windows: &[Window]) -> Active {
        let is_focused = |selected: &&&Selected| self.elements.get(&selected.id) == Some(focused);
        // A sheet or dialog can have focus instead of the window it belongs to.
        let has_focus_within = |selected: &&&Selected| self.is_within(focused, selected);
        if let Some(selected) = of_app
            .iter()
            .find(is_focused)
            .or_else(|| of_app.iter().find(has_focus_within))
        {
            // Not on screen, it may be on its way there or gone.
            let Some(window) = listed(windows, selected) else {
                return Active::other(WindowOwnership::Unknown);
            };
            return Active {
                window: Some(SelectedWindow {
                    id: selected.id,
                    context: context(selected, window),
                }),
                ..Active::other(WindowOwnership::Selected)
            };
        }
        // It can only be told apart from selected windows that are known. If the element of one
        // is gone, the next check finds another, or that the window has closed.
        let is_told_apart = |selected: &&Selected| match self.elements.get(&selected.id) {
            Some(window) => {
                !self.source.is_gone(window)
                    || listed(windows, selected).is_none() && !self.exists_off_screen(selected)
            }
            None => !self.exists(selected, windows),
        };
        // A dialog that does not say whose it is may belong to a selected window.
        if !of_app.iter().all(is_told_apart) || !self.source.is_ordinary(focused) {
            return Active::other(WindowOwnership::Unknown);
        }
        Active {
            addable: self.number(focused, of_app, windows),
            ..Active::other(WindowOwnership::Unselected)
        }
    }

    /// The number of a window that is not selected, if exactly one on screen fits.
    fn number(&self, window: &S::Element, of_app: &[&Selected], windows: &[Window]) -> Option<u32> {
        let frame = self.source.frame(window)?;
        let pid = of_app.first()?.pid;
        let mut matching = windows.iter().filter(|window| {
            window.pid == pid
                && window.layer == 0
                && window.alpha > 0.0
                && window.frame == frame
                && of_app.iter().all(|selected| selected.id != window.id)
        });
        let found = matching.next()?;
        matching.next().is_none().then_some(found.id)
    }

    fn focus(&self, pid: i32) -> Result<Focus, Refused> {
        // The control can disappear between the two questions, so ask once more.
        for _ in 0..2 {
            let focus = focus(self.source.focused_control(pid))?;
            if focus != Focus::Unknown {
                return Ok(focus);
            }
        }
        Ok(Focus::Unknown)
    }
}

fn listed<'a>(windows: &'a [Window], selected: &Selected) -> Option<&'a Window> {
    windows
        .iter()
        .find(|window| (window.id, window.pid) == (selected.id, selected.pid))
}

/// What to record about a selected window.
fn context(selected: &Selected, window: &Window) -> WindowContext {
    let title = window.title.clone();
    WindowContext {
        app: selected.app.clone(),
        title: title.filter(|title| !title.trim().is_empty()),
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

/// The open menus of any app, and the windows in front of a selected one, such as a sheet,
/// popup or system dialog. A dialog can take over without its app becoming active, so it does
/// not matter whose it is. Other selected windows are left out. `None` if this one is not there.
/// `windows` is front to back, and so is the result.
fn in_front<'a>(windows: &'a [Window], id: u32, selection: &[Selected]) -> Option<Vec<&'a Window>> {
    let index = windows.iter().position(|window| window.id == id)?;
    let selected = windows[index].frame;
    // The recorder panel is at the level of menus, and stays in front.
    let own = std::process::id() as i32;
    let is_in_front = |window: &&Window| {
        // Tooltips and status bars are smaller than any window or list of choices.
        let is_large = window.frame.size.width >= SMALLEST && window.frame.size.height >= SMALLEST;
        window.pid != own
            && window.alpha > 0.0
            && !FURNITURE.contains(&window.layer)
            && !selection
                .iter()
                .any(|one| (one.id, one.pid) == (window.id, window.pid))
            && (window.layer == MENU || is_large && overlap(window.frame, selected))
    };
    Some(windows[..index].iter().filter(is_in_front).collect())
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
    use std::{
        cell::{Cell, RefCell},
        collections::HashMap,
    };

    use demonstral_engine::LabelSource;
    use demonstral_policy::SuspendReason;
    use objc2_core_foundation::CGSize;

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

    pub fn select(id: u32, pid: i32) -> Selected {
        Selected {
            id,
            pid,
            app: "Synthetic app".into(),
        }
    }

    #[test]
    fn a_menu_or_window_in_front_covers_the_window_whoever_owns_it() {
        // On a display left of the main one.
        let selected = window(1, APP, 0, (-900.0, 100.0, 500.0, 400.0));
        let is_covered = |windows: &[Window], id, selection: &[Selected]| {
            in_front(windows, id, selection).is_none_or(|in_front| !in_front.is_empty())
        };
        let covered = |front: Window| is_covered(&[front, selected.clone()], 1, &[]);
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
            assert!(!is_covered(&[selected.clone(), behind], 1, &[]));
        }
        // Not on screen at all.
        assert!(is_covered(&[], 1, &[]));
        // Another selected window may be in front.
        let front = window(2, OTHER, 0, on_top);
        let selection = [select(2, OTHER)];
        assert!(!is_covered(&[front, selected.clone()], 1, &selection));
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
            let windows = [front.clone(), selected.clone()];
            assert_eq!(in_front(&windows, 1, &[]).unwrap().len(), 0, "{front:?}");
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

    /// An element other than a window or element 50.
    #[derive(Clone)]
    pub struct Node {
        pub role: &'static str,
        pub parent: Result<u32, AXError>,
        pub frame: CGRect,
        pub pid: i32,
    }

    type Happens = Box<dyn FnOnce(&Fake)>;

    /// An app that keeps closed windows in the window list, as some do. Its elements are
    /// window IDs.
    pub struct Fake {
        pub front: Cell<i32>,
        pub on_screen: RefCell<Vec<Window>>,
        off_screen: RefCell<Vec<Window>>,
        /// Windows that Accessibility knows.
        open: RefCell<Vec<Window>>,
        pub focused: Cell<u32>,
        answers: Cell<bool>,
        /// Closes this window as soon as the app is next asked for its windows, or for the
        /// one that has focus.
        closes_during_check: Cell<Option<u32>>,
        pub focused_secure: Cell<Secure>,
        /// The only app that `focused_secure` is about, if it is only one.
        pub secure_app: Cell<Option<i32>>,
        pub app_at: Cell<Result<i32, AXError>>,
        pub control: RefCell<Control>,
        pub was_asked_for_control: Cell<bool>,
        pub nodes: RefCell<HashMap<u32, Node>>,
        /// Found by a lookup within its frame, before element 50. Front to back.
        pub hits: RefCell<Vec<u32>>,
        /// How long each lookup takes.
        pub lookup_takes: Cell<Duration>,
        /// A window on screen that the lists leave out.
        pub desktop: Cell<Option<u32>>,
        /// Happens the next time that a check waits.
        pub while_waiting: RefCell<Option<Happens>>,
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
                secure_app: Cell::new(None),
                app_at: Cell::new(Err(AXError::NoValue)),
                control: RefCell::default(),
                was_asked_for_control: Cell::new(false),
                nodes: RefCell::default(),
                hits: RefCell::default(),
                lookup_takes: Cell::default(),
                desktop: Cell::default(),
                while_waiting: RefCell::default(),
            };
            Watch::new(Selection::new([select(1, APP)]), fake)
        }

        /// Opens a window in front of the others and gives it focus.
        pub fn open_window(&self, window: Window) {
            self.focused.set(window.id);
            self.front.set(window.pid);
            self.open.borrow_mut().push(window.clone());
            self.on_screen.borrow_mut().insert(0, window);
        }

        fn move_to(&self, id: u32, place: (f64, f64, f64, f64)) {
            for windows in [&self.on_screen, &self.open] {
                let mut windows = windows.borrow_mut();
                let moved = windows.iter_mut().find(|window| window.id == id).unwrap();
                moved.frame = window(id, moved.pid, 0, place).frame;
            }
        }

        /// Makes a window that is open the active one.
        pub fn activate(&self, id: u32) {
            let mut on_screen = self.on_screen.borrow_mut();
            let index = on_screen.iter().position(|window| window.id == id).unwrap();
            let window = on_screen.remove(index);
            self.focused.set(id);
            self.front.set(window.pid);
            on_screen.insert(0, window);
        }

        /// Adds an element, and has lookups find it.
        pub fn add(&self, id: u32, role: &'static str, parent: u32, frame: CGRect) {
            let node = Node {
                role,
                parent: Ok(parent),
                frame,
                pid: APP,
            };
            self.nodes.borrow_mut().insert(id, node);
            self.hits.borrow_mut().insert(0, id);
        }

        /// Opens a window of the app in front of everything, which is element `id` within
        /// `parent`.
        pub fn open(&self, id: u32, role: &'static str, parent: u32, at: (f64, f64, f64, f64)) {
            let layer = if role == "AXMenu" { MENU } else { 0 };
            let front = window(id, APP, layer, at);
            self.add(id, role, parent, front.frame);
            self.on_screen.borrow_mut().insert(0, front);
        }

        pub fn change(&self, id: u32, change: impl FnOnce(&mut Node)) {
            change(self.nodes.borrow_mut().get_mut(&id).unwrap());
        }

        pub fn close(&self, id: u32) {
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

        fn is_on_screen(&self, id: u32) -> bool {
            self.desktop.get() == Some(id)
                || self.on_screen.borrow().iter().any(|window| window.id == id)
        }

        fn all_windows(&self) -> Vec<Window> {
            [self.on_screen_windows(), self.off_screen.borrow().clone()].concat()
        }

        fn frontmost_app(&self) -> Option<i32> {
            Some(self.front.get())
        }

        fn app_windows(&self, pid: i32) -> Result<Framed<u32>, AXError> {
            self.asked()?;
            let open = self.open.borrow();
            let of_app = open.iter().filter(|window| window.pid == pid);
            Ok(of_app.map(|w| (w.id, Some(w.frame))).collect())
        }

        fn focused_window(&self, _: i32) -> Result<u32, AXError> {
            self.asked()?;
            Ok(self.focused.get())
        }

        fn focused_control(&self, pid: i32) -> Result<Secure, AXError> {
            let is_secure = self.secure_app.get().is_none_or(|app| app == pid);
            Ok(if is_secure {
                self.focused_secure.get()
            } else {
                Secure::No
            })
        }

        fn is_ordinary(&self, _: &u32) -> bool {
            true
        }

        fn is_gone(&self, id: &u32) -> bool {
            !self.open.borrow().iter().any(|window| window.id == *id)
        }

        fn control_at(&self, _: i32, point: CGPoint) -> Result<u32, AXError> {
            self.was_asked_for_control.set(true);
            thread::sleep(self.lookup_takes.get());
            let nodes = self.nodes.borrow();
            let hits = self.hits.borrow();
            let mut hits = hits.iter();
            hits.find(|id| look::contains(nodes[id].frame, point))
                .map_or(self.control.borrow().found, |id| Ok(*id))
        }

        fn parent(&self, element: &u32) -> Result<u32, AXError> {
            if let Some(node) = self.nodes.borrow().get(element) {
                return node.parent;
            }
            if *element == 50 {
                self.control.borrow().parent
            } else {
                // The app itself, which the way up does not need.
                Err(AXError::NoValue)
            }
        }

        fn role(&self, element: &u32) -> Result<String, AXError> {
            if let Some(node) = self.nodes.borrow().get(element) {
                return Ok(node.role.into());
            }
            let control = self.control.borrow();
            if Ok(*element) == control.found {
                control.role.clone()
            } else {
                Ok(control.parent_role.into())
            }
        }

        fn frame(&self, element: &u32) -> Option<CGRect> {
            if let Some(node) = self.nodes.borrow().get(element) {
                return Some(node.frame);
            }
            if *element == 50 {
                return Some(window(50, APP, 0, (120.0, 140.0, 80.0, 30.0)).frame);
            }
            let open = self.open.borrow();
            open.iter().find(|w| w.id == *element).map(|w| w.frame)
        }

        fn pid(&self, element: &u32) -> Result<i32, AXError> {
            if let Some(node) = self.nodes.borrow().get(element) {
                return Ok(node.pid);
            }
            let open = self.open.borrow();
            let window = open.iter().find(|window| window.id == *element);
            Ok(window.map_or(APP, |window| window.pid))
        }

        fn wait(&self) {
            if let Some(happens) = self.while_waiting.take() {
                happens(self);
            } else {
                thread::sleep(Duration::from_millis(10));
            }
        }
    }

    impl look::Controls for Fake {
        fn app_at(&self, _: CGPoint) -> Result<i32, AXError> {
            self.app_at.get()
        }

        fn secure(&self, element: &u32) -> Secure {
            if self.nodes.borrow().contains_key(element) {
                return Secure::No;
            }
            let control = self.control.borrow();
            if *element == 50 {
                control.secure
            } else {
                control.parent_secure
            }
        }

        fn label(&self, _: &u32, source: LabelSource) -> Result<String, AXError> {
            let control = self.control.borrow();
            match source {
                LabelSource::Title => control.title.clone(),
                LabelSource::Description => control.description.clone(),
            }
        }
    }

    const CLOSED: Option<SuspendReason> = Some(SuspendReason::WindowClosed);
    const ELSEWHERE: Option<SuspendReason> = Some(SuspendReason::OutsideScope);
    const UNKNOWN: Option<SuspendReason> = Some(SuspendReason::UnknownWindow);

    #[test]
    fn a_window_closed_before_its_app_was_ever_active_is_recognised() {
        let mut watch = Fake::watched();
        assert_eq!(watch.check().surroundings.risk(), ELSEWHERE);
        watch.source.close(1);
        for front in [OTHER, APP] {
            watch.source.front.set(front);
            assert_eq!(watch.check().surroundings.risk(), CLOSED);
        }
    }

    #[test]
    fn a_window_closed_before_it_was_identified_is_recognised() {
        // Closed before the first check, or while the app did not answer.
        for is_checked in [false, true] {
            let mut watch = Fake::watched();
            if is_checked {
                watch.source.answers.set(false);
                assert_eq!(watch.check().surroundings.risk(), ELSEWHERE);
            }
            watch.source.close(1);
            if is_checked {
                // It cannot be told yet, but nothing may be captured either.
                assert_eq!(watch.check().surroundings.risk(), ELSEWHERE);
                watch.source.answers.set(true);
            }
            assert_eq!(watch.elements.get(&1), None);
            assert_eq!(watch.check().surroundings.risk(), CLOSED);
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
                assert_eq!(watch.elements.get(&1), Some(&1));
            }
            watch.source.on_screen.borrow_mut().push(other.clone());
            watch.source.open.borrow_mut().push(other);
            watch.source.focused.set(2);
            watch.source.front.set(APP);
            watch.source.closes_during_check.set(Some(1));
            // Without giving it time to become clear.
            assert_eq!(watch.check_once().0.surroundings.risk(), UNKNOWN);
            assert_ne!(watch.elements.get(&1), Some(&2));
            if is_identified {
                assert_eq!(watch.check().surroundings.risk(), CLOSED);
            } else {
                // Its twin leaves it open which one closed, so nothing is claimed.
                assert_eq!(watch.check().surroundings.risk(), UNKNOWN);
                watch.source.close(2);
                assert_eq!(watch.check().surroundings.risk(), CLOSED);
            }
        }
    }

    #[test]
    fn a_window_that_is_only_off_screen_is_not_taken_for_closed() {
        for is_identified in [false, true] {
            let mut watch = Fake::watched();
            watch.source.front.set(APP);
            if is_identified {
                assert_eq!(watch.check().surroundings.risk(), None);
            }
            watch.source.minimise(1);
            assert_eq!(watch.check().surroundings.risk(), UNKNOWN);
            let back = watch.source.off_screen.borrow_mut().remove(0);
            watch.source.on_screen.borrow_mut().push(back);
            assert_eq!(watch.check().surroundings.risk(), None);
        }
    }

    #[test]
    fn a_new_element_for_the_same_window_replaces_the_old_one() {
        let mut watch = Fake::watched();
        watch.source.front.set(APP);
        // An element that no longer works, although the window is still on screen.
        watch.elements.insert(1, 9);
        assert_eq!(watch.check().surroundings.risk(), None);
        assert_eq!(watch.elements.get(&1), Some(&1));
    }

    const BESIDE: (f64, f64, f64, f64) = (700.0, 100.0, 300.0, 200.0);

    /// Two selected windows of different apps, with the first active.
    fn two() -> Watch<Fake> {
        let mut watch = Fake::watched();
        watch.source.open_window(window(2, OTHER, 0, BESIDE));
        watch.selection.add(select(2, OTHER));
        watch.source.activate(1);
        assert_eq!(active(&mut watch), Ok(1));
        watch
    }

    /// The selected window that is active, or why nothing may be captured.
    fn active(watch: &mut Watch<Fake>) -> Result<u32, SuspendReason> {
        let moment = watch.check();
        match moment.surroundings.risk() {
            Some(reason) => Err(reason),
            None => Ok(moment.window.unwrap().id),
        }
    }

    #[test]
    fn any_selected_window_may_be_active_whichever_app_it_belongs_to() {
        let mut watch = two();
        watch.source.activate(2);
        let moment = watch.check();
        assert_eq!(moment.surroundings.risk(), None);
        let expected = WindowContext {
            app: "Synthetic app".into(),
            title: Some("Synthetic".into()),
        };
        assert_eq!(moment.window.unwrap().context, expected);
        // One more of the first app.
        watch.source.open_window(window(3, APP, 0, PLACE));
        assert!(active(&mut watch).is_err());
        watch.source.close(3);
        watch.source.activate(1);
        assert_eq!(active(&mut watch), Ok(1));
    }

    #[test]
    fn a_new_window_of_a_recorded_app_can_be_added_and_nothing_else() {
        let mut watch = two();
        watch.source.open_window(window(3, APP, 0, BESIDE));
        let moment = watch.check();
        assert_eq!(moment.surroundings.risk(), ELSEWHERE);
        assert_eq!((moment.window, moment.addable), (None, Some(3)));
        watch.selection.add(select(3, APP));
        assert_eq!(active(&mut watch), Ok(3));

        // Of an app without a selected window.
        watch.source.open_window(window(4, 9, 0, BESIDE));
        let moment = watch.check();
        assert_eq!(moment.surroundings.risk(), ELSEWHERE);
        assert_eq!((moment.window, moment.addable), (None, None));
    }

    #[test]
    fn a_window_exactly_over_a_known_one_can_be_added_and_recorded() {
        let mut watch = two();
        watch.source.open_window(window(3, APP, 0, PLACE));
        assert_eq!(watch.check().addable, Some(3));
        watch.selection.add(select(3, APP));
        assert_eq!(active(&mut watch), Ok(3));
        watch.source.activate(1);
        assert_eq!(active(&mut watch), Ok(1));
        // Nor does it leave the rest of its app in doubt.
        watch.source.open_window(window(4, APP, 0, BESIDE));
        assert_eq!(watch.check().addable, Some(4));
    }

    #[test]
    fn selected_windows_in_the_same_place_are_not_guessed_at() {
        let mut watch = Fake::watched();
        watch.source.open_window(window(3, APP, 0, PLACE));
        watch.selection.add(select(3, APP));
        assert_eq!(active(&mut watch), Err(SuspendReason::UnknownWindow));
        assert!(watch.elements.is_empty());
        // Once one is moved, both are known, also when it is back.
        watch.source.move_to(3, BESIDE);
        assert_eq!(active(&mut watch), Ok(3));
        watch.source.move_to(3, PLACE);
        assert_eq!(active(&mut watch), Ok(3));
        watch.source.activate(1);
        assert_eq!(active(&mut watch), Ok(1));
    }

    #[test]
    fn a_window_that_cannot_be_numbered_for_certain_is_not_offered() {
        let mut watch = two();
        watch.source.open_window(window(3, APP, 0, BESIDE));
        watch.source.open_window(window(4, APP, 0, BESIDE));
        let moment = watch.check();
        assert_eq!(moment.surroundings.risk(), ELSEWHERE);
        assert_eq!(moment.addable, None);
    }

    #[test]
    fn closing_the_active_window_is_reported_once_even_if_another_takes_over() {
        for next in [Some(2), None] {
            let mut watch = two();
            // As the camera and the observer have.
            let mut second = two();
            second.selection = watch.selection.clone();
            watch.source.close(1);
            second.source.close(1);
            match next {
                Some(id) => watch.source.activate(id),
                None => watch.source.front.set(9),
            }
            assert_eq!(watch.check().surroundings.risk(), CLOSED);
            // The user can resume in the window that is left.
            watch.source.activate(2);
            second.source.activate(2);
            assert_eq!(active(&mut second), Ok(2));
            assert_eq!(active(&mut watch), Ok(2));
            watch.source.close(2);
            for _ in 0..2 {
                assert_eq!(watch.check().surroundings.risk(), CLOSED);
            }
        }
    }

    #[test]
    fn closing_the_active_window_during_a_check_is_not_taken_for_a_move() {
        let mut watch = two();
        watch.source.activate(2);
        watch.source.closes_during_check.set(Some(1));
        assert_eq!(watch.check().surroundings.risk(), CLOSED);
    }

    #[test]
    fn closing_a_selected_window_that_is_not_in_use_changes_nothing() {
        let mut watch = two();
        watch.source.close(2);
        assert_eq!(active(&mut watch), Ok(1));
        // Nor does it leave the rest of its app in doubt.
        watch.source.open_window(window(3, OTHER, 0, BESIDE));
        watch.selection.add(select(4, APP));
        assert_eq!(watch.check().addable, Some(3));
    }
}
