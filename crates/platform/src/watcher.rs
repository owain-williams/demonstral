//! Looks at what surrounds a selected window: whether it still exists and is the active
//! one, and whether anything secret is being typed. Reads no pixels, observes no input, and
//! asks nothing of any app but the selected window's, except which process has the keyboard.

use std::{
    sync::atomic::{AtomicBool, Ordering},
    time::{Duration, Instant},
};

use demonstral_policy::{SecureFocus, Surroundings, WindowOwnership};
use objc2::rc::autoreleasepool;
use objc2_app_kit::NSWorkspace;
use objc2_application_services::AXError;
use objc2_core_foundation::CGRect;
use objc2_core_graphics::{CGWindowLevelForKey, CGWindowLevelKey};

use crate::{
    AppWindow, Permission, Window,
    accessibility::{Attribute, Element, secure},
    is_granted,
    windows::all_windows,
};

#[link(name = "Carbon", kind = "framework")]
unsafe extern "C" {
    safe fn IsSecureEventInputEnabled() -> u8;
}

/// Whether some app has asked macOS to protect what is typed, as password prompts do.
pub fn secure_input() -> bool {
    IsSecureEventInputEnabled() != 0
}

/// The accessibility lookups a look needs, so that tests can stand in for other apps.
trait Node: Clone + PartialEq {
    fn text(&self, attribute: Attribute) -> Result<String, AXError>;
    fn element(&self, attribute: Attribute) -> Result<Self, AXError>;
    fn window_with_frame(&self, frame: CGRect) -> Result<Option<Self>, AXError>;
    fn pid(&self) -> Result<i32, AXError>;
    fn until(&self, deadline: Instant) -> Self;
}

impl Node for Element {
    fn text(&self, attribute: Attribute) -> Result<String, AXError> {
        self.text(attribute)
    }

    fn element(&self, attribute: Attribute) -> Result<Self, AXError> {
        self.element(attribute)
    }

    fn window_with_frame(&self, frame: CGRect) -> Result<Option<Self>, AXError> {
        self.window_with_frame(frame)
    }

    fn pid(&self) -> Result<i32, AXError> {
        self.pid()
    }

    fn until(&self, deadline: Instant) -> Self {
        self.until(deadline)
    }
}

/// Watches over one selected window.
pub struct Watcher(Selected<Element>);

// SAFETY: accessibility elements are immutable references to objects in another process,
// with atomic reference counts. The calls are not tied to a thread, and `look` takes
// `&mut self`, so only one thread at a time makes them.
unsafe impl Send for Watcher {}

impl Watcher {
    /// Longest time a look spends waiting for other apps, all replies together.
    pub const LIMIT: Duration = Duration::from_millis(350);

    /// Makes no call to the other app yet.
    pub fn new(window: &AppWindow) -> Self {
        Self(Selected {
            id: window.id,
            pid: window.pid,
            application: Element::application(window.pid),
            system: Element::system(),
            window: None,
        })
    }

    /// `None` if macOS does not say which windows there are. Can take a while if the other
    /// app is slow to reply, so call it away from the UI thread.
    ///
    /// `panel_has_keyboard` says whether Demonstral's recorder panel has the keyboard. The
    /// UI thread keeps it up to date, because asking from here would have Accessibility look
    /// into our own windows away from the UI thread.
    pub fn look(&mut self, panel_has_keyboard: &AtomicBool) -> Option<Surroundings> {
        autoreleasepool(|_| {
            let deadline = Instant::now() + Self::LIMIT;
            let secure_input = secure_input();
            let has_permissions = Permission::ALL.into_iter().all(is_granted);
            let front = NSWorkspace::sharedWorkspace().frontmostApplication();
            let scene = Scene {
                has_permissions,
                secure_input,
                front: front.map(|app| app.processIdentifier()),
                windows: all_windows()?,
            };
            Some(self.0.surroundings(&scene, panel_has_keyboard, deadline))
        })
    }
}

/// What macOS says without asking any app.
struct Scene {
    has_permissions: bool,
    secure_input: bool,
    /// The app in front.
    front: Option<i32>,
    windows: Vec<Window>,
}

/// The selected window and how to ask about it.
struct Selected<N> {
    id: u32,
    pid: i32,
    application: N,
    /// Stands for all apps together.
    system: N,
    /// The window as Accessibility knows it, once identified for certain. There is no public
    /// way to get it from the ID.
    window: Option<N>,
}

/// What is known about the selected window itself.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Presence {
    /// It is there and was identified.
    Identified,
    /// It is there, but not certain to be any window that Accessibility knows.
    Unidentified,
    Closed,
}

/// Passes on a reply, or an error that says something about its subject. Fails with one that
/// makes further questions pointless: the app does not reply, or macOS refuses to ask.
fn answer<T>(reply: Result<T, AXError>) -> Result<Result<T, AXError>, AXError> {
    match reply {
        Err(error @ (AXError::CannotComplete | AXError::APIDisabled)) => Err(error),
        reply => Ok(reply),
    }
}

impl<N: Node> Selected<N> {
    fn surroundings(
        &mut self,
        scene: &Scene,
        panel_has_keyboard: &AtomicBool,
        deadline: Instant,
    ) -> Surroundings {
        let unknown = Surroundings {
            has_permissions: scene.has_permissions,
            window_exists: true,
            active_window: WindowOwnership::Unknown,
            secure_focus: SecureFocus::Unknown,
            secure_input: scene.secure_input,
        };
        if !scene.has_permissions {
            return unknown;
        }
        let Some(listed) = scene
            .windows
            .iter()
            .find(|window| window.id == self.id && window.pid == self.pid)
        else {
            return Surroundings {
                window_exists: false,
                ..unknown
            };
        };
        self.application = self.application.until(deadline);
        self.system = self.system.until(deadline);
        self.window = self.window.as_ref().map(|window| window.until(deadline));
        match self.ask(listed, scene, panel_has_keyboard) {
            Ok((presence, active_window, secure_focus)) => Surroundings {
                window_exists: presence != Presence::Closed,
                active_window,
                secure_focus,
                ..unknown
            },
            // The permission check can lag behind, so believe the API itself too.
            Err(AXError::APIDisabled) => Surroundings {
                has_permissions: false,
                ..unknown
            },
            // An app that does not reply for a moment leaves the active window unknown,
            // which ends by itself.
            Err(_) => unknown,
        }
    }

    fn ask(
        &mut self,
        listed: &Window,
        scene: &Scene,
        panel_has_keyboard: &AtomicBool,
    ) -> Result<(Presence, WindowOwnership, SecureFocus), AXError> {
        let presence = self.presence(listed, &scene.windows)?;
        let mut active = self.active_window(scene, presence)?;
        // After the menus, so that a field that opened one is noticed along with it.
        let focused = answer(self.application.element(Attribute::FocusedElement))?;
        let secure_focus = secure_focus(&focused)?;
        // The panel is read as late as possible, so that the answer is not out of date.
        if active == WindowOwnership::Selected
            && !panel_has_keyboard.load(Ordering::SeqCst)
            && !self.has_keyboard(focused.as_ref().ok())?
        {
            active = WindowOwnership::Unknown;
        }
        Ok((presence, active, secure_focus))
    }

    fn presence(&mut self, listed: &Window, windows: &[Window]) -> Result<Presence, AXError> {
        // An app can keep a closed window's ID to open it again later. Accessibility then no
        // longer knows the window.
        let is_gone = match &self.window {
            Some(window) => answer(window.text(Attribute::Role))? == Err(AXError::InvalidUIElement),
            None => false,
        };
        if self.window.is_some() && !is_gone {
            return Ok(Presence::Identified);
        }
        let found = if is_only_one_there(listed, windows) {
            answer(self.application.window_with_frame(listed.frame))?.unwrap_or(None)
        } else {
            None
        };
        Ok(match found {
            Some(window) => {
                self.window = Some(window);
                Presence::Identified
            }
            None if is_gone && !listed.is_on_screen => Presence::Closed,
            None => Presence::Unidentified,
        })
    }

    /// The selected window counts as active only if nothing else of its app might be.
    fn active_window(&self, scene: &Scene, presence: Presence) -> Result<WindowOwnership, AXError> {
        match scene.front {
            None => return Ok(WindowOwnership::Unknown),
            Some(pid) if pid != self.pid => return Ok(WindowOwnership::Unselected),
            Some(_) => {}
        }
        if has_open_menu(self.pid, &scene.windows) {
            return Ok(WindowOwnership::Unknown);
        }
        let Ok(focused) = answer(self.application.element(Attribute::FocusedWindow))? else {
            return Ok(WindowOwnership::Unknown);
        };
        if presence == Presence::Identified && self.window.as_ref() == Some(&focused) {
            return Ok(WindowOwnership::Selected);
        }
        // A sheet or dialog may belong to the selected window, which nothing confirms yet.
        // Any other standard window certainly does not, provided the selected one is known.
        let is_standard = presence != Presence::Unidentified
            && answer(focused.text(Attribute::Role))?.as_deref() == Ok("AXWindow")
            && answer(focused.text(Attribute::Subrole))?.as_deref() == Ok("AXStandardWindow");
        Ok(if is_standard {
            WindowOwnership::Unselected
        } else {
            WindowOwnership::Unknown
        })
    }

    /// Whether what is typed goes to the selected window's app, whose focused element is
    /// `focused`. A panel such as Spotlight takes the keyboard while the app behind it stays
    /// in front and goes on reporting its own focus. Demonstral's recorder panel is the one
    /// exception, because using it is not leaving the window.
    ///
    /// Not to be called while the panel is known to have the keyboard. It can still turn out
    /// to, if it was clicked a moment ago.
    ///
    /// Reads no more of another app than which process it is.
    fn has_keyboard(&self, focused: Option<&N>) -> Result<bool, AXError> {
        let owner = match answer(self.system.element(Attribute::FocusedElement))? {
            // Compared first, because web content can belong to a helper process.
            Ok(element) if focused == Some(&element) => return Ok(true),
            Ok(element) => element.pid(),
            // Nothing in the app has focus, or it does not say what.
            Err(AXError::NoValue | AXError::AttributeUnsupported) => {
                answer(self.system.element(Attribute::FocusedApplication))?
                    .and_then(|application| application.pid())
            }
            Err(error) => Err(error),
        };
        let own = std::process::id() as i32;
        Ok(owner.is_ok_and(|pid| pid == self.pid || pid == own))
    }
}

/// Whether the window is on screen and no other window of its app is in the same place, so
/// that its position is enough to recognise it.
fn is_only_one_there(selected: &Window, windows: &[Window]) -> bool {
    selected.is_on_screen
        && !windows.iter().any(|window| {
            window.id != selected.id
                && window.pid == selected.pid
                && window.is_on_screen
                && window.alpha > 0.0
                && window.frame == selected.frame
        })
}

/// Menus, pop-up lists and the list of passwords that a secure field offers.
fn has_open_menu(pid: i32, windows: &[Window]) -> bool {
    let menu = CGWindowLevelForKey(CGWindowLevelKey::PopUpMenuWindowLevelKey);
    windows.iter().any(|window| {
        window.pid == pid && window.is_on_screen && window.alpha > 0.0 && window.layer == menu
    })
}

fn secure_focus<N: Node>(focused: &Result<N, AXError>) -> Result<SecureFocus, AXError> {
    Ok(match focused {
        Ok(element) => secure(answer(element.text(Attribute::Subrole))?),
        // Nothing has focus, or the app does not say. A click on such a control is flagged
        // for review instead.
        Err(AXError::NoValue | AXError::AttributeUnsupported) => SecureFocus::No,
        Err(_) => SecureFocus::Unknown,
    })
}

#[cfg(test)]
mod tests {
    use std::{cell::RefCell, rc::Rc};

    use demonstral_policy::{SuspendReason, risk};
    use objc2_core_foundation::{CGPoint, CGSize};

    use super::*;

    const APP: i32 = 100;
    const OTHER: i32 = 200;

    /// Elements are told apart by name.
    #[derive(Clone)]
    struct Fake {
        name: &'static str,
        world: Rc<RefCell<World>>,
    }

    impl PartialEq for Fake {
        fn eq(&self, other: &Self) -> bool {
            self.name == other.name
        }
    }

    /// How macOS and the apps reply. Starts with the selected window safely in use.
    struct World {
        /// The one window with the selected window's frame.
        window: Option<&'static str>,
        window_role: Result<&'static str, AXError>,
        focused_window: Result<&'static str, AXError>,
        focused_subrole: &'static str,
        app_focus: Result<&'static str, AXError>,
        system_focus: Result<&'static str, AXError>,
        system_focus_pid: i32,
        focused_app: Result<i32, AXError>,
        field_subrole: Result<&'static str, AXError>,
        /// Replies left before the app fails with this error.
        fails_after: Option<(usize, AXError)>,
        asked: usize,
    }

    impl World {
        fn reply(&mut self) -> Result<(), AXError> {
            self.asked += 1;
            match self.fails_after {
                Some((replies, error)) if self.asked > replies => Err(error),
                _ => Ok(()),
            }
        }
    }

    impl Fake {
        fn named(&self, name: &'static str) -> Self {
            Self {
                name,
                world: self.world.clone(),
            }
        }
    }

    impl Node for Fake {
        fn text(&self, attribute: Attribute) -> Result<String, AXError> {
            let mut world = self.world.borrow_mut();
            world.reply()?;
            let text = match (self.name, attribute) {
                ("selected", Attribute::Role) => world.window_role?,
                ("field", Attribute::Subrole) => world.field_subrole?,
                (_, Attribute::Role) => "AXWindow",
                (_, Attribute::Subrole) => world.focused_subrole,
                other => panic!("{other:?} was asked"),
            };
            Ok(text.into())
        }

        fn element(&self, attribute: Attribute) -> Result<Self, AXError> {
            let mut world = self.world.borrow_mut();
            world.reply()?;
            let name = match (self.name, attribute) {
                ("app", Attribute::FocusedWindow) => world.focused_window?,
                ("app", Attribute::FocusedElement) => world.app_focus?,
                ("system", Attribute::FocusedElement) => world.system_focus?,
                ("system", Attribute::FocusedApplication) => {
                    world.focused_app?;
                    "focused app"
                }
                other => panic!("{other:?} was asked"),
            };
            Ok(self.named(name))
        }

        fn window_with_frame(&self, _: CGRect) -> Result<Option<Self>, AXError> {
            let mut world = self.world.borrow_mut();
            world.reply()?;
            Ok(world.window.map(|name| self.named(name)))
        }

        fn pid(&self) -> Result<i32, AXError> {
            let world = self.world.borrow();
            match self.name {
                "focused app" => world.focused_app,
                _ => Ok(world.system_focus_pid),
            }
        }

        fn until(&self, _: Instant) -> Self {
            self.clone()
        }
    }

    struct Test {
        world: Rc<RefCell<World>>,
        selected: Selected<Fake>,
        scene: Scene,
        panel_has_keyboard: AtomicBool,
    }

    impl Test {
        fn new() -> Self {
            let world = Rc::new(RefCell::new(World {
                window: Some("selected"),
                window_role: Ok("AXWindow"),
                focused_window: Ok("selected"),
                focused_subrole: "AXStandardWindow",
                app_focus: Ok("field"),
                system_focus: Ok("field"),
                system_focus_pid: APP,
                focused_app: Ok(APP),
                field_subrole: Err(AXError::NoValue),
                fails_after: None,
                asked: 0,
            }));
            let application = Fake {
                name: "app",
                world: world.clone(),
            };
            Self {
                selected: Selected {
                    id: 1,
                    pid: APP,
                    system: application.named("system"),
                    application,
                    window: None,
                },
                world,
                scene: Scene {
                    has_permissions: true,
                    secure_input: false,
                    front: Some(APP),
                    windows: vec![window(1, 0, 0.0)],
                },
                panel_has_keyboard: AtomicBool::new(false),
            }
        }

        fn set(&self, change: impl FnOnce(&mut World)) {
            change(&mut self.world.borrow_mut());
        }

        fn risk(&mut self) -> Option<SuspendReason> {
            self.world.borrow_mut().asked = 0;
            risk(Some(self.selected.surroundings(
                &self.scene,
                &self.panel_has_keyboard,
                Instant::now(),
            )))
        }
    }

    #[test]
    fn the_selected_window_in_use_is_safe() {
        let mut test = Test::new();
        assert_eq!(test.risk(), None);
        // Now that the window is identified, moving it changes nothing.
        test.set(|world| world.window = None);
        assert_eq!(test.risk(), None);
    }

    #[test]
    fn an_app_that_stops_replying_costs_one_wait_and_resumes_by_itself() {
        let mut test = Test::new();
        for is_identified in [false, true] {
            if is_identified {
                assert_eq!(test.risk(), None);
            }
            let window = test.selected.window.clone();
            // Until the look gets all the replies it wants.
            for replies in 0.. {
                test.selected.window = window.clone();
                test.set(|world| world.fails_after = Some((replies, AXError::CannotComplete)));
                let risk = test.risk();
                if test.world.borrow().asked <= replies {
                    assert!(replies >= 3);
                    assert_eq!(risk, None);
                    break;
                }
                assert_eq!(risk, Some(SuspendReason::UnknownWindow));
                assert_eq!(test.world.borrow().asked, replies + 1);
            }
            test.set(|world| world.fails_after = None);
        }
    }

    #[test]
    fn a_refusal_by_the_api_means_the_permission_is_lost() {
        for replies in 0..4 {
            let mut test = Test::new();
            test.set(|world| world.fails_after = Some((replies, AXError::APIDisabled)));
            assert_eq!(test.risk(), Some(SuspendReason::PermissionLost));
        }
        let mut test = Test::new();
        test.scene.has_permissions = false;
        assert_eq!(test.risk(), Some(SuspendReason::PermissionLost));
        assert_eq!(test.world.borrow().asked, 0);
    }

    #[test]
    fn a_panel_of_another_app_with_the_keyboard_suspends() {
        // The selected app is still in front and reports the same focus as before.
        let mut test = Test::new();
        assert_eq!(test.risk(), None);
        test.set(|world| {
            world.system_focus = Ok("search");
            world.system_focus_pid = OTHER;
        });
        assert_eq!(test.risk(), Some(SuspendReason::UnknownWindow));
        // Or the panel does not say what has focus.
        test.set(|world| {
            world.system_focus = Err(AXError::NoValue);
            world.focused_app = Ok(OTHER);
        });
        assert_eq!(test.risk(), Some(SuspendReason::UnknownWindow));
        for error in [AXError::NoValue, AXError::Failure] {
            test.set(|world| world.focused_app = Err(error));
            assert_eq!(test.risk(), Some(SuspendReason::UnknownWindow));
        }
        test.set(|world| {
            world.system_focus = Err(AXError::Failure);
            world.focused_app = Ok(APP);
        });
        assert_eq!(test.risk(), Some(SuspendReason::UnknownWindow));
    }

    #[test]
    fn the_keyboard_may_be_in_the_app_or_in_the_recorder_panel() {
        let mut test = Test::new();
        test.set(|world| {
            world.system_focus = Ok("recorder panel");
            world.system_focus_pid = std::process::id() as i32;
        });
        assert_eq!(test.risk(), None);
        // Web content in a helper process, which the app itself reports as focused.
        test.set(|world| {
            world.system_focus = Ok("field");
            world.system_focus_pid = OTHER;
        });
        assert_eq!(test.risk(), None);
        // An app that never says what has focus.
        test.set(|world| {
            world.app_focus = Err(AXError::NoValue);
            world.system_focus = Err(AXError::NoValue);
        });
        assert_eq!(test.risk(), None);
    }

    #[test]
    fn nothing_is_asked_about_the_keyboard_while_the_recorder_panel_has_it() {
        let mut test = Test::new();
        // Asking the system would fail the look.
        test.set(|world| world.system_focus = Err(AXError::CannotComplete));
        assert_eq!(test.risk(), Some(SuspendReason::UnknownWindow));
        let asked = test.world.borrow().asked;
        *test.panel_has_keyboard.get_mut() = true;
        assert_eq!(test.risk(), None);
        assert_eq!(test.world.borrow().asked, asked - 1);
        // The other checks still apply.
        test.set(|world| world.field_subrole = Ok("AXSecureTextField"));
        assert_eq!(test.risk(), Some(SuspendReason::SecureField));
        test.set(|world| world.focused_window = Ok("another"));
        test.set(|world| world.field_subrole = Err(AXError::NoValue));
        assert_eq!(test.risk(), Some(SuspendReason::OutsideScope));
    }

    #[test]
    fn a_failed_check_of_a_field_needs_an_explicit_resume() {
        let mut test = Test::new();
        test.set(|world| world.field_subrole = Err(AXError::Failure));
        assert_eq!(test.risk(), Some(SuspendReason::PolicyUnavailable));
    }

    #[test]
    fn only_the_selected_window_itself_counts_as_active() {
        use SuspendReason as R;
        let mut test = Test::new();
        assert_eq!(test.risk(), None);
        for (focused, subrole, reason) in [
            (Ok("another"), "AXStandardWindow", R::OutsideScope),
            (Ok("dialog"), "AXDialog", R::UnknownWindow),
            (Err(AXError::NoValue), "", R::UnknownWindow),
        ] {
            test.set(|world| {
                world.focused_window = focused;
                world.focused_subrole = subrole;
            });
            assert_eq!(test.risk(), Some(reason));
        }
        test.set(|world| world.focused_window = Ok("selected"));
        test.scene.windows.push(window(2, 101, 0.0));
        assert_eq!(test.risk(), Some(R::UnknownWindow));
        test.scene.windows.pop();
        for (front, reason) in [(Some(OTHER), R::OutsideScope), (None, R::UnknownWindow)] {
            test.scene.front = front;
            assert_eq!(test.risk(), Some(reason));
        }
    }

    #[test]
    fn a_window_that_cannot_be_identified_is_unknown() {
        let mut test = Test::new();
        test.set(|world| world.window = None);
        assert_eq!(test.risk(), Some(SuspendReason::UnknownWindow));
        // Two in the same place: it must not even try.
        test.set(|world| world.window = Some("selected"));
        test.scene.windows.push(window(2, 0, 0.0));
        assert_eq!(test.risk(), Some(SuspendReason::UnknownWindow));
        assert!(test.selected.window.is_none());
    }

    #[test]
    fn a_closed_window_is_noticed_and_can_come_back() {
        let mut test = Test::new();
        assert_eq!(test.risk(), None);
        // The app keeps the ID for later.
        test.scene.windows[0].is_on_screen = false;
        test.set(|world| {
            world.window_role = Err(AXError::InvalidUIElement);
            world.focused_window = Err(AXError::NoValue);
        });
        assert_eq!(test.risk(), Some(SuspendReason::WindowClosed));
        // Opened again.
        test.scene.windows[0].is_on_screen = true;
        test.set(|world| world.focused_window = Ok("selected"));
        assert_eq!(test.risk(), None);
        // Closed for good. An app that quit is not asked anything.
        test.scene.windows.clear();
        assert_eq!(test.risk(), Some(SuspendReason::WindowClosed));
        assert_eq!(test.world.borrow().asked, 0);
    }

    #[test]
    fn a_secure_field_is_noticed_even_with_its_menu_open() {
        let mut test = Test::new();
        test.set(|world| world.field_subrole = Ok("AXSecureTextField"));
        assert_eq!(test.risk(), Some(SuspendReason::SecureField));
        test.scene.windows.push(window(2, 101, 0.0));
        assert_eq!(test.risk(), Some(SuspendReason::SecureField));
    }

    fn window(id: u32, layer: i32, x: f64) -> Window {
        Window {
            id,
            pid: 100,
            layer,
            frame: CGRect {
                origin: CGPoint { x, y: 0.0 },
                size: CGSize {
                    width: 400.0,
                    height: 300.0,
                },
            },
            alpha: 1.0,
            is_on_screen: true,
            title: None,
        }
    }

    #[test]
    fn a_window_is_not_recognised_by_position_if_another_is_there_too() {
        let selected = window(1, 0, 0.0);
        let hidden = Window {
            is_on_screen: false,
            ..window(2, 0, 0.0)
        };
        let other_app = Window {
            pid: 200,
            ..window(3, 0, 0.0)
        };
        let fine = [selected.clone(), window(4, 0, 50.0), hidden, other_app];
        assert!(is_only_one_there(&selected, &fine));
        assert!(!is_only_one_there(
            &selected,
            &[selected.clone(), window(2, 0, 0.0)]
        ));
        let minimised = Window {
            is_on_screen: false,
            ..selected
        };
        assert!(!is_only_one_there(&minimised, &[]));
    }

    #[test]
    fn an_open_menu_of_the_same_app_is_noticed() {
        // The layer that `docs/capture-trial.md` found menus at.
        let menu = window(2, 101, 0.0);
        assert!(has_open_menu(100, &[window(1, 0, 0.0), menu.clone()]));
        assert!(!has_open_menu(200, &[menu]));
        assert!(!has_open_menu(100, &[window(1, 0, 0.0), window(3, 3, 0.0)]));
    }

    #[test]
    fn a_failed_focus_check_is_not_taken_for_a_safe_field() {
        let nothing = secure_focus::<Fake>(&Err(AXError::NoValue));
        assert_eq!(nothing, Ok(SecureFocus::No));
        for error in [
            AXError::CannotComplete,
            AXError::APIDisabled,
            AXError::Failure,
        ] {
            let failed = secure_focus::<Fake>(&Err(error));
            assert_eq!(failed, Ok(SecureFocus::Unknown));
        }
    }

    /// Runs against live macOS, with or without permissions.
    #[test]
    fn a_window_that_does_not_exist_is_never_safe() {
        let missing = AppWindow {
            id: u32::MAX,
            pid: i32::MAX,
            app: demonstral_policy::App {
                bundle_id: None,
                name: String::new(),
            },
            title: None,
            frame: crate::Frame {
                x: 0.0,
                y: 0.0,
                width: 0.0,
                height: 0.0,
            },
            is_on_screen: false,
        };
        assert!(
            demonstral_policy::risk(Watcher::new(&missing).look(&AtomicBool::new(false))).is_some()
        );
    }
}
