//! Whether one of the selected windows is safely in use. Reports only the facts that
//! `demonstral-policy` needs, never which other app or window it saw.

mod focus;
mod group;
mod look;
mod selection;
mod tie;

pub use focus::Focused;
pub use group::{ActiveWindow, Checked};
pub use look::Found;
pub use selection::Selection;

use group::Group;

use std::{
    thread,
    time::{Duration, Instant},
};

use demonstral_policy::{Focus, WindowOwnership};
use objc2::rc::autoreleasepool;
use objc2_application_services::AXError;
use objc2_core_foundation::{CGPoint, CGRect};

use crate::{
    Permission, Window,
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
    fn GetFrontProcess(process: *mut ProcessSerialNumber) -> i16;
    fn GetProcessPID(process: *const ProcessSerialNumber, pid: *mut i32) -> i32;
}

#[repr(C)]
#[derive(Default)]
struct ProcessSerialNumber {
    high: u32,
    low: u32,
}

/// Whether any app has turned on the system's secure input mode.
pub fn secure_input() -> bool {
    IsSecureEventInputEnabled() != 0
}

/// The process ID of the active app. Asks the system each time, from any thread.
///
/// `NSWorkspace.frontmostApplication` must not be used for this: away from the main thread it can
/// go on giving the app that was active when it was first asked.
fn frontmost_app() -> Option<i32> {
    let mut process = ProcessSerialNumber::default();
    let mut pid = 0;
    // SAFETY: each call only reads and writes the values that it is given.
    let is_known =
        unsafe { GetFrontProcess(&mut process) == 0 && GetProcessPID(&process, &mut pid) == 0 };
    is_known.then_some(pid)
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
    /// Also knows windows that the lists leave out, such as the desktop.
    fn is_on_screen(&self, id: u32) -> bool;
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
    /// The app's element at a point.
    fn control_at(&self, point: CGPoint) -> Result<Self::Element, AXError>;
    fn parent(&self, element: &Self::Element) -> Result<Self::Element, AXError>;
    fn role(&self, element: &Self::Element) -> Result<String, AXError>;
    fn frame(&self, element: &Self::Element) -> Option<CGRect>;
    /// The process that answers for an element.
    fn pid(&self, element: &Self::Element) -> Result<i32, AXError>;
    /// Lets a moment pass.
    fn wait(&self);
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

    fn is_on_screen(&self, id: u32) -> bool {
        is_on_screen(id)
    }

    fn frontmost_app(&self) -> Option<i32> {
        frontmost_app()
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

    fn control_at(&self, point: CGPoint) -> Result<Element, AXError> {
        self.0.at(point)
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

/// Watches over the selected windows.
pub struct Guard(Group<Mac>);

impl Guard {
    pub fn new(selection: Selection) -> Self {
        Self(Group::new(selection, |pid| Mac(Element::application(pid))))
    }

    /// Checks everything once. Waits for the selected apps to answer, so call it away from
    /// the UI thread.
    pub fn check(&mut self) -> Checked {
        autoreleasepool(|_| self.0.check())
    }

    /// The selected window that was in use last, followed by the menus, sheets and dialogs tied
    /// to it, back to front. `None` if it is not on screen, or if it is not certain that
    /// everything in front of it is tied to it.
    pub(crate) fn in_view(&mut self) -> Option<Vec<Window>> {
        self.0.in_view()
    }
}

/// Watches over one of them.
struct Watch<S: Source> {
    id: u32,
    pid: i32,
    source: S,
    /// The window as Accessibility knows it, once identified for certain. Kept after the
    /// window has closed, because that is how the closing is recognised.
    window: Option<S::Element>,
    /// Windows in which another process was seen to show something. They are not tied again,
    /// because an open menu could hide it later.
    shared: Vec<u32>,
    /// What had the focus at the last look at it.
    last_focused: Option<S::Element>,
}

/// What one check finds out about one selected window.
struct Seen {
    /// Even if it is minimised or hidden.
    exists: bool,
    active: WindowOwnership,
    /// It is active, or something tied to it is, whatever is in front of it.
    has_focus: bool,
    focus: Focus,
    /// macOS refused Accessibility for lack of permission.
    is_refused: bool,
    /// The only thing in doubt is a window of the same app.
    is_opening: bool,
}

impl<S: Source> Watch<S> {
    fn new(id: u32, pid: i32, source: S) -> Self {
        Self {
            id,
            pid,
            source,
            window: None,
            shared: Vec::new(),
            last_focused: None,
        }
    }

    /// `front` is the active app, and `is_last` whether this window was in use last.
    fn see(&mut self, windows: &[Window], front: Option<i32>, is_last: bool) -> Seen {
        let selected = self.selected(windows);
        // Even if another app is active: the window may close before this one ever is. An app that
        // is in the background is not asked more often than that needs, because it may hang.
        if let Some(window) = selected
            && (is_last || front == Some(self.pid) || self.window.is_none())
        {
            self.identify(window.frame);
        }
        let mut seen = Seen {
            exists: selected.is_some() || self.exists_off_screen(),
            active: WindowOwnership::Unknown,
            has_focus: false,
            focus: Focus::Ordinary,
            is_refused: false,
            is_opening: false,
        };
        match front {
            Some(pid) if pid != self.pid => {
                seen.active = WindowOwnership::Unselected;
                return seen;
            }
            // Even if the window has closed: the user may want another one of the app instead.
            Some(_) => {}
            None => return seen,
        }
        let checked = if selected.is_some() {
            self.active()
        } else {
            self.active_without_selected(windows)
        }
        .and_then(|active| Ok((active, self.focus()?)));
        match checked {
            Ok((active, focus)) => {
                let in_front = in_front(windows, self.id);
                seen.is_opening = in_front
                    .as_ref()
                    .is_some_and(|front| front.iter().all(|window| window.pid == self.pid));
                seen.has_focus = active.permits_capture();
                seen.active = if seen.has_focus && self.tied(windows, in_front).is_none() {
                    WindowOwnership::Unknown
                } else {
                    active
                };
                seen.focus = focus;
            }
            Err(Refused) => seen.is_refused = true,
        }
        seen
    }

    /// The window of the app that has focus, by its ID, given that it is an ordinary one. `None`
    /// if that is not certain.
    fn other(&self, windows: &[Window]) -> Option<u32> {
        let focused = self.source.focused_window().ok()?;
        self.on_screen(&focused, windows)
    }

    /// The ID of a window of the app, if exactly one on screen is in its place.
    fn on_screen(&self, window: &S::Element, windows: &[Window]) -> Option<u32> {
        let frame = self.source.frame(window)?;
        let mut matching = windows
            .iter()
            .filter(|window| (window.pid, window.layer, window.frame) == (self.pid, 0, frame));
        let (Some(window), None) = (matching.next(), matching.next()) else {
            return None;
        };
        Some(window.id)
    }

    fn title(&self, windows: &[Window]) -> Option<String> {
        let title = self.selected(windows)?.title.clone();
        title.filter(|title| !title.trim().is_empty())
    }

    fn in_view(&mut self) -> Option<Vec<Window>> {
        let windows = self.source.on_screen_windows();
        let selected = self.selected(&windows)?.clone();
        let in_front = in_front(&windows, self.id)?;
        if !in_front.is_empty() {
            self.identify(selected.frame);
        }
        let tied = self.tied(&windows, Some(in_front))?;
        Some(std::iter::once(selected).chain(tied).collect())
    }

    /// The windows in front of the selected one, back to front, if every one of them is
    /// certainly tied to it.
    fn tied(&mut self, windows: &[Window], in_front: Option<Vec<&Window>>) -> Option<Vec<Window>> {
        self.shared
            .retain(|id| windows.iter().any(|window| window.id == *id));
        let until = Instant::now() + tie::BUDGET;
        let in_front = in_front?.into_iter().rev();
        in_front
            .map(|window| self.is_tied(windows, window, until).then(|| window.clone()))
            .collect()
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

    /// Whether the window has closed by now, even if a window list from a moment ago has it.
    fn has_closed(&self) -> bool {
        let is_gone = |window| self.source.is_gone(window);
        self.window.as_ref().is_some_and(is_gone)
            || self.selected(&self.source.on_screen_windows()).is_none()
                && !self.exists_off_screen()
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
        Ok(if focused == *window || self.is_within(&focused) {
            WindowOwnership::Selected
        } else if !self.source.is_gone(window) && self.source.is_ordinary(&focused) {
            WindowOwnership::Unselected
        } else {
            // A dialog that does not say whose it is. If the element of the selected window is
            // gone, the next check finds another, or that the window has closed.
            WindowOwnership::Unknown
        })
    }

    /// The same while the selected window is minimised, on another desktop or closed. Only an
    /// ordinary window on screen that is certainly another one counts as that.
    fn active_without_selected(&self, windows: &[Window]) -> Result<WindowOwnership, Refused> {
        let focused = match self.source.focused_window() {
            Ok(focused) => focused,
            Err(AXError::APIDisabled) => return Err(Refused),
            Err(_) => return Ok(WindowOwnership::Unknown),
        };
        let may_be_selected = match &self.window {
            Some(window) => focused == *window,
            // Never identified, so only its place can tell it from the others.
            None => {
                let all = self.source.all_windows();
                let selected = self.selected(&all).map(|window| window.frame);
                selected.is_some() && selected == self.source.frame(&focused)
            }
        };
        let is_other = !may_be_selected
            && !self.is_within(&focused)
            && self.source.is_ordinary(&focused)
            && self.on_screen(&focused, windows).is_some();
        Ok(if is_other {
            WindowOwnership::Unselected
        } else {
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

/// The open menus of any app, and the windows in front of the selected one, such as a sheet,
/// popup or system dialog. A dialog can take over without its app becoming active, so it does
/// not matter whose it is. `None` if the selected one is not there. `windows` is front to back,
/// and so is the result.
fn in_front(windows: &[Window], id: u32) -> Option<Vec<&Window>> {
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
        ops::{Deref, DerefMut},
        process::Command,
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

    /// Like the guard, this asks away from the main thread, several times in one process.
    #[test]
    #[ignore = "switches between apps, and needs ./scripts/fixture --build-only first"]
    fn the_active_app_is_followed_from_a_background_thread() {
        // What macOS itself says, from a new process each time.
        let expected = || {
            let run = |arguments: &[&str]| {
                let output = Command::new("lsappinfo").args(arguments).output().unwrap();
                String::from_utf8(output.stdout).unwrap().trim().to_owned()
            };
            let pid = run(&["info", "-only", "pid", &run(&["front"])]);
            pid.rsplit('=').next().unwrap().parse::<i32>().ok()
        };
        let fixture = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../target/fixture/Demonstral Fixture.app"
        );
        let mut seen = Vec::new();
        for _ in 0..2 {
            for app in ["/System/Library/CoreServices/Finder.app", fixture] {
                let opened = Command::new("open").arg(app).status().unwrap();
                assert!(opened.success(), "{app}");
                thread::sleep(Duration::from_secs(1));
                let found = thread::spawn(frontmost_app).join().unwrap();
                assert_eq!(found, expected(), "after switching to {app}");
                seen.push(found);
            }
        }
        assert_ne!(seen[0], seen[1], "the active app did not change");
    }

    #[test]
    fn a_menu_or_window_in_front_covers_the_window_whoever_owns_it() {
        // On a display left of the main one.
        let selected = window(1, APP, 0, (-900.0, 100.0, 500.0, 400.0));
        let is_covered = |windows: &[Window], id| {
            in_front(windows, id).is_none_or(|in_front| !in_front.is_empty())
        };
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
            let windows = [front.clone(), selected.clone()];
            assert_eq!(in_front(&windows, 1).unwrap().len(), 0, "{front:?}");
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
        pub off_screen: RefCell<Vec<Window>>,
        /// Windows that Accessibility knows.
        pub open: RefCell<Vec<Window>>,
        pub focused: Cell<u32>,
        answers: Cell<bool>,
        pub is_ordinary: Cell<bool>,
        /// Closes this window as soon as the app is next asked for its windows, or for the
        /// one that has focus.
        pub closes_during_check: Cell<Option<u32>>,
        pub focused_secure: Cell<Secure>,
        pub focused_element: Cell<Result<u32, AXError>>,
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
        /// Shows window 1, which is the only selected one, while another app is active.
        pub fn watched() -> Group<Self> {
            Self::group(vec![Self::new(1, APP)])
        }

        /// Watches over the first window of each of these apps.
        pub fn group(fakes: Vec<Self>) -> Group<Self> {
            let selection = Selection::new([]);
            let mut group = Group::new(selection.clone(), |_| unreachable!("all are known"));
            for fake in fakes {
                let window = fake.open.borrow()[0].clone();
                selection.add(window.id, window.pid);
                let watch = Watch::new(window.id, window.pid, fake);
                group.watches.push(watch);
            }
            group
        }

        /// An app with one window, while another app is active.
        pub fn new(id: u32, pid: i32) -> Self {
            let selected = window(id, pid, 0, PLACE);
            Self {
                front: Cell::new(OTHER),
                on_screen: vec![selected.clone()].into(),
                off_screen: RefCell::default(),
                open: vec![selected].into(),
                focused: Cell::new(id),
                answers: Cell::new(true),
                is_ordinary: Cell::new(true),
                closes_during_check: Cell::new(None),
                focused_secure: Cell::new(Secure::No),
                focused_element: Cell::new(Err(AXError::NoValue)),
                app_at: Cell::new(Err(AXError::NoValue)),
                control: RefCell::default(),
                was_asked_for_control: Cell::new(false),
                nodes: RefCell::default(),
                hits: RefCell::default(),
                lookup_takes: Cell::default(),
                desktop: Cell::default(),
                while_waiting: RefCell::default(),
            }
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
        pub fn minimise(&self, id: u32) {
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

    /// Most tests are about a single window.
    impl Deref for Group<Fake> {
        type Target = Watch<Fake>;

        fn deref(&self) -> &Watch<Fake> {
            &self.watches[0]
        }
    }

    impl DerefMut for Group<Fake> {
        fn deref_mut(&mut self) -> &mut Watch<Fake> {
            &mut self.watches[0]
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
            self.is_ordinary.get()
        }

        fn is_gone(&self, id: &u32) -> bool {
            !self.open.borrow().iter().any(|window| window.id == *id)
        }

        fn control_at(&self, point: CGPoint) -> Result<u32, AXError> {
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
            let nodes = self.nodes.borrow();
            let own = window(50, APP, 0, (120.0, 140.0, 80.0, 30.0)).frame;
            Some(nodes.get(element).map_or(own, |node| node.frame))
        }

        fn pid(&self, element: &u32) -> Result<i32, AXError> {
            Ok(self
                .nodes
                .borrow()
                .get(element)
                .map_or(APP, |node| node.pid))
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

        fn focused_element(&self) -> Result<u32, AXError> {
            self.focused_element.get()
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
            // Without giving it time to become clear.
            assert_eq!(watch.check_once().0.risk(), UNKNOWN);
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
