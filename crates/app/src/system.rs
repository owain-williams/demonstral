//! What the screens use from outside GPUI, so that tests can stand in for macOS.

use std::{any::Any, path::Path, sync::Arc, time::Instant};

use demonstral_engine::Shot;
use demonstral_platform::{
    AppWindow, Checked, Focused, Frame, Guard, Handler, HotKey, Missed, NoShot, Observer, Outline,
    Permission, Selection, Shortcut,
};
use demonstral_storage::{BlockedAppsStore, SessionStore};

#[derive(Clone)]
pub struct Services {
    pub store: SessionStore,
    pub blocked_apps: BlockedAppsStore,
    pub system: Arc<dyn System>,
}

/// Checks once whether one of the selected windows is safely in use. Can take a moment.
pub type Check = Box<dyn FnMut() -> Checked + Send>;

/// When the oldest press or scroll was that is still to be passed on. Never waits.
pub type Waiting = Box<dyn Fn() -> Option<Instant> + Send>;

/// What records the selected windows.
pub struct Watch {
    pub check: Check,
    pub waiting: Waiting,
    pub camera: Camera,
    pub focus: FocusWatch,
    /// The mouse is observed until this is dropped.
    pub observer: Box<dyn Observing>,
    /// Has another window recorded from now on. Only for one that the user has added.
    pub extend: Box<dyn Fn(&AppWindow)>,
}

/// Takes screenshots of the selected window in use. Everything here can be called from any thread.
pub struct Camera {
    /// Takes one now. Can take a moment.
    pub take: Box<dyn FnMut() -> Result<Shot, NoShot> + Send>,
    /// To be made after each one, before it is used.
    pub check: Check,
    pub waiting: Waiting,
}

/// Tells where the keyboard focus is in the selected window in use. Can be used from any thread.
pub struct FocusWatch {
    pub focus: Box<dyn Focusing>,
    pub waiting: Waiting,
}

pub trait Focusing: Send {
    /// Can take a moment. Call it only while recording.
    fn look(&mut self) -> Focused;
    /// Has the next look report the control that has the focus, even if it was reported before.
    fn forget(&mut self);
}

impl Focusing for Guard {
    fn look(&mut self) -> Focused {
        self.focused()
    }

    fn forget(&mut self) {
        self.forget_focus();
    }
}

pub trait Observing {
    /// Input that would be lost if observing ended now. Never waits.
    fn unfinished(&self) -> Vec<Missed>;
}

impl Observing for Observer {
    fn unfinished(&self) -> Vec<Missed> {
        Observer::unfinished(self)
    }
}

/// What the screens need from macOS. Only what `watch` returns observes
/// input or reads a window's pixels.
pub trait System: Send + Sync {
    fn is_granted(&self, permission: Permission) -> bool;
    /// May show a macOS prompt.
    fn request(&self, permission: Permission);
    /// The windows of other apps, before any exclusion is applied.
    fn windows(&self) -> Vec<AppWindow>;
    /// Outlines an area of the screen until the result is dropped. Main thread only.
    fn outline(&self, frame: Frame, color: [f64; 3]) -> Option<Box<dyn Any>>;
    /// Starts to observe the mouse in these windows, and prepares to guard their recording and to
    /// take screenshots of them. Only for a recording that the user has started.
    fn watch(&self, windows: &[AppWindow], handler: Handler) -> Watch;
    /// Calls `pressed` whenever this shortcut is pressed in any app, until the result is dropped.
    /// `None` if that is not possible. Main thread only.
    fn shortcut(&self, key: HotKey, pressed: Box<dyn Fn()>) -> Option<Box<dyn Any>>;
    /// Gives the keyboard back to the app that had it before the recorder panel, which stays on
    /// screen. Main thread only, and not while GPUI is busy.
    fn leave_panel(&self);
    /// Shows a folder in Finder. Returns whether that was possible.
    fn reveal(&self, path: &Path) -> bool;
    /// Whether the user asked macOS for less motion.
    fn reduces_motion(&self) -> bool;
}

pub struct Mac;

impl System for Mac {
    fn is_granted(&self, permission: Permission) -> bool {
        demonstral_platform::is_granted(permission)
    }

    fn request(&self, permission: Permission) {
        demonstral_platform::request(permission);
    }

    fn windows(&self) -> Vec<AppWindow> {
        demonstral_platform::app_windows()
    }

    fn outline(&self, frame: Frame, color: [f64; 3]) -> Option<Box<dyn Any>> {
        Some(Box::new(Outline::new(frame, color)?))
    }

    fn watch(&self, windows: &[AppWindow], handler: Handler) -> Watch {
        let selection = Selection::new(windows.iter().map(|window| (window.id, window.pid)));
        let observer = Observer::start(selection.clone(), handler);
        let check = || -> Check {
            let mut guard = Guard::new(selection.clone());
            let is_working = observer.status();
            Box::new(move || {
                let mut checked = guard.check();
                // macOS turns off the observer when a permission is withdrawn, which can show
                // before the permission check does.
                if !is_working() {
                    checked.surroundings.has_permissions = false;
                    checked.active = None;
                }
                checked
            })
        };
        let mut camera = demonstral_platform::Camera::new(selection.clone());
        Watch {
            check: check(),
            waiting: Box::new(observer.waiting()),
            camera: Camera {
                take: Box::new(move || camera.take()),
                check: check(),
                waiting: Box::new(observer.waiting()),
            },
            focus: FocusWatch {
                focus: Box::new(Guard::new(selection.clone())),
                waiting: Box::new(observer.waiting()),
            },
            observer: Box::new(observer),
            extend: Box::new(move |window| selection.add(window.id, window.pid)),
        }
    }

    fn shortcut(&self, key: HotKey, pressed: Box<dyn Fn()>) -> Option<Box<dyn Any>> {
        Some(Box::new(Shortcut::register(key, pressed)?))
    }

    fn leave_panel(&self) {
        demonstral_platform::leave_panel();
    }

    fn reveal(&self, path: &Path) -> bool {
        demonstral_platform::reveal(path)
    }

    fn reduces_motion(&self) -> bool {
        demonstral_platform::reduces_motion()
    }
}

#[cfg(test)]
pub mod fake {
    use std::{
        cell::RefCell,
        path::PathBuf,
        rc::Rc,
        sync::{Mutex, MutexGuard},
        time::Instant,
    };

    use demonstral_engine::{Button, Mapping, Scope, ScreenPoint};
    use demonstral_platform::{ActiveWindow, Found, Input};
    use demonstral_policy::{App, Surroundings};

    use super::*;

    type Shortcut = (HotKey, Rc<dyn Fn()>);

    thread_local! {
        /// What the shortcuts call, while there are any.
        static SHORTCUTS: RefCell<Vec<Shortcut>> = const { RefCell::new(Vec::new()) };
    }

    /// Presses Control-Option-Command-P. Returns whether anyone noticed.
    pub fn press_shortcut() -> bool {
        press_hot_key(HotKey::Pause)
    }

    pub fn press_hot_key(key: HotKey) -> bool {
        let pressed = SHORTCUTS.with_borrow(|all| {
            let mut found = all.iter().filter(|(registered, _)| *registered == key);
            found.next().map(|(_, pressed)| pressed.clone())
        });
        pressed.map(|pressed| pressed()).is_some()
    }

    /// Reports whatever a test puts in it, and remembers what it was asked to do.
    #[derive(Default)]
    pub struct FakeMac(Arc<Mutex<State>>);

    pub struct State {
        pub granted: Vec<Permission>,
        pub requested: Vec<Permission>,
        pub windows: Vec<AppWindow>,
        pub outlines: Arc<Mutex<Vec<Frame>>>,
        /// What the guard finds.
        pub surroundings: Surroundings,
        /// The window in use, if the surroundings are safe. Its title is that in `windows`.
        pub active: u32,
        /// The window in use instead of a selected one.
        pub unselected: Option<u32>,
        /// The windows being recorded.
        pub watched: Vec<u32>,
        /// Present only while clicks are observed.
        handler: Arc<Mutex<Option<Handler>>>,
        /// Clicks that have not been dealt with.
        pub unfinished: Vec<Missed>,
        /// What a look at the focus finds, unless that was reported already.
        pub focused: Focused,
        /// What was reported.
        reported: Option<Focused>,
        /// Looks at the focus so far.
        pub looks: usize,
        /// What the window shows, as one colour.
        pub shows: u8,
        /// Its width and height, in pixels.
        pub size: (u32, u32),
        /// What the window shows instead of one colour. Has to be of that size.
        pub picture: Option<Arc<Vec<u8>>>,
        /// Changes what it shows after every screenshot.
        pub is_moving: bool,
        /// Why there is no screenshot.
        pub no_shot: Option<NoShot>,
        /// Screenshots taken so far.
        pub shots: usize,
        /// Another app has the shortcut.
        pub is_shortcut_taken: bool,
        /// The same for the one that goes to the recorder panel.
        pub is_panel_shortcut_taken: bool,
        /// How often the keyboard was given back.
        pub panel_left: usize,
        /// Folders shown in Finder.
        pub revealed: Vec<PathBuf>,
        /// Runs once, during the next screenshot.
        pub during_shot: Option<Box<dyn FnOnce() + Send>>,
        pub reduces_motion: bool,
    }

    impl Default for State {
        fn default() -> Self {
            Self {
                granted: Vec::new(),
                requested: Vec::new(),
                windows: Vec::new(),
                outlines: Arc::default(),
                surroundings: Surroundings::SAFE,
                active: 1,
                unselected: None,
                watched: Vec::new(),
                handler: Arc::default(),
                unfinished: Vec::new(),
                focused: Focused::Nowhere,
                reported: None,
                looks: 0,
                shows: 1,
                size: (4, 2),
                picture: None,
                is_moving: false,
                no_shot: None,
                shots: 0,
                is_shortcut_taken: false,
                is_panel_shortcut_taken: false,
                panel_left: 0,
                revealed: Vec::new(),
                during_shot: None,
                reduces_motion: false,
            }
        }
    }

    impl FakeMac {
        pub fn state(&self) -> MutexGuard<'_, State> {
            self.0.lock().unwrap()
        }

        pub fn is_observing(&self) -> bool {
            self.state().handler.lock().unwrap().is_some()
        }

        /// Passes on input, if it is observed.
        pub fn input(&self, input: Input) {
            let handler = self.state().handler.clone();
            if let Some(handler) = &mut *handler.lock().unwrap() {
                handler(input);
            }
        }

        /// Clicks, and returns whether anyone looked at what was clicked.
        pub fn click(&self, at: Instant, found: Found) -> bool {
            let mut was_seen = false;
            let mut look = || {
                was_seen = true;
                found.clone()
            };
            self.input(Input::Down {
                at,
                point: ScreenPoint { x: 31., y: 100. },
                button: Button::Main,
                is_second: false,
                look: &mut look,
            });
            self.input(Input::Up {
                pressed_at: at,
                at,
                open_until: at,
            });
            was_seen
        }

        fn take(&self) -> Result<Shot, NoShot> {
            let during = self.state().during_shot.take();
            if let Some(during) = during {
                during();
            }
            let mut state = self.state();
            state.shots += 1;
            if let Some(problem) = state.no_shot.clone() {
                return Err(problem);
            }
            let shows = state.shows;
            state.shows = shows.wrapping_add(state.is_moving.into());
            let (width, height) = state.size;
            Ok(Shot {
                scope: Scope::Window(state.active),
                width,
                height,
                mapping: Mapping {
                    origin: ScreenPoint { x: 1., y: 50. },
                    scale: 2.,
                },
                window: ScreenPoint { x: 1., y: 50. },
                pixels: match &state.picture {
                    Some(picture) => picture.to_vec(),
                    None => [shows, 0, 0, 255].repeat((width * height) as usize),
                },
            })
        }

        fn check(&self) -> Checked {
            let state = self.state();
            let is_safe = state.surroundings.risk().is_none();
            let mut windows = state.windows.iter();
            let window = windows.find(|window| window.id == state.active);
            Checked {
                surroundings: state.surroundings,
                active: is_safe.then(|| ActiveWindow {
                    id: state.active,
                    title: window.and_then(|window| window.title.clone()),
                }),
                unselected: state.unselected,
            }
        }

        /// The outlines on screen now.
        pub fn outlines(&self) -> Vec<Frame> {
            self.state().outlines.lock().unwrap().clone()
        }
    }

    impl Focusing for FakeMac {
        fn look(&mut self) -> Focused {
            let mut state = self.state();
            state.looks += 1;
            let focused = state.focused.clone();
            if state.reported.as_ref() == Some(&focused) {
                return Focused::Unchanged;
            }
            let is_found = matches!(focused, Focused::Nowhere | Focused::Moved { .. });
            state.reported = is_found.then(|| focused.clone());
            focused
        }

        fn forget(&mut self) {
            self.state().reported = None;
        }
    }

    impl System for FakeMac {
        fn is_granted(&self, permission: Permission) -> bool {
            self.state().granted.contains(&permission)
        }

        fn request(&self, permission: Permission) {
            self.state().requested.push(permission);
        }

        fn windows(&self) -> Vec<AppWindow> {
            self.state().windows.clone()
        }

        fn outline(&self, frame: Frame, _: [f64; 3]) -> Option<Box<dyn Any>> {
            struct Shown(Arc<Mutex<Vec<Frame>>>, Frame);
            impl Drop for Shown {
                fn drop(&mut self) {
                    let mut shown = self.0.lock().unwrap();
                    let index = shown.iter().position(|frame| *frame == self.1).unwrap();
                    shown.remove(index);
                }
            }
            let outlines = self.state().outlines.clone();
            outlines.lock().unwrap().push(frame);
            Some(Box::new(Shown(outlines, frame)))
        }

        fn watch(&self, windows: &[AppWindow], handler: Handler) -> Watch {
            struct Observed(Arc<Mutex<Option<Handler>>>, Arc<Mutex<State>>);
            impl Observing for Observed {
                fn unfinished(&self) -> Vec<Missed> {
                    self.1.lock().unwrap().unfinished.clone()
                }
            }
            impl Drop for Observed {
                fn drop(&mut self) {
                    *self.0.lock().unwrap() = None;
                }
            }
            self.state().watched = windows.iter().map(|window| window.id).collect();
            let observed = self.state().handler.clone();
            *observed.lock().unwrap() = Some(handler);
            let check = || -> Check {
                let mac = Self(self.0.clone());
                Box::new(move || mac.check())
            };
            let mac = Self(self.0.clone());
            let extended = Self(self.0.clone());
            let waiting = || -> Waiting {
                let state = self.0.clone();
                Box::new(move || {
                    let unfinished = &state.lock().unwrap().unfinished;
                    unfinished.first().map(|missed| missed.from)
                })
            };
            Watch {
                check: check(),
                waiting: waiting(),
                camera: Camera {
                    take: Box::new(move || mac.take()),
                    check: check(),
                    waiting: waiting(),
                },
                focus: FocusWatch {
                    focus: Box::new(Self(self.0.clone())),
                    waiting: waiting(),
                },
                observer: Box::new(Observed(observed, self.0.clone())),
                extend: Box::new(move |window| extended.state().watched.push(window.id)),
            }
        }

        fn shortcut(&self, key: HotKey, pressed: Box<dyn Fn()>) -> Option<Box<dyn Any>> {
            struct Registered(HotKey);
            impl Drop for Registered {
                fn drop(&mut self) {
                    SHORTCUTS.with_borrow_mut(|all| all.retain(|(key, _)| *key != self.0));
                }
            }
            let is_taken = match key {
                HotKey::Pause => self.state().is_shortcut_taken,
                HotKey::Panel => self.state().is_panel_shortcut_taken,
            };
            if is_taken {
                return None;
            }
            SHORTCUTS.with_borrow_mut(|all| all.push((key, pressed.into())));
            Some(Box::new(Registered(key)))
        }

        fn leave_panel(&self) {
            self.state().panel_left += 1;
        }

        fn reveal(&self, path: &Path) -> bool {
            self.state().revealed.push(path.into());
            true
        }

        fn reduces_motion(&self) -> bool {
            self.state().reduces_motion
        }
    }

    pub fn services(root: &Path, system: Arc<FakeMac>) -> Services {
        Services {
            store: SessionStore::new(root),
            blocked_apps: BlockedAppsStore::new(root.join("Settings")),
            system,
        }
    }

    pub fn window(id: u32, bundle_id: &str, app: &str, title: &str) -> AppWindow {
        AppWindow {
            id,
            pid: 100,
            app: App {
                bundle_id: Some(bundle_id.into()),
                name: app.into(),
            },
            title: Some(title.into()),
            frame: Frame {
                x: f64::from(id),
                y: 50.,
                width: 400.,
                height: 300.,
            },
            is_on_screen: true,
        }
    }
}
