//! What the screens use from outside GPUI, so that tests can stand in for macOS.

use std::{any::Any, sync::Arc, time::Instant};

use demonstral_engine::Shot;
use demonstral_platform::{
    AppWindow, Frame, Guard, Handler, Missed, NoShot, Observer, Outline, Permission, Shortcut,
};
use demonstral_policy::Surroundings;
use demonstral_storage::{BlockedAppsStore, SessionStore};

#[derive(Clone)]
pub struct Services {
    pub store: SessionStore,
    pub blocked_apps: BlockedAppsStore,
    pub system: Arc<dyn System>,
}

/// Checks once whether a selected window is safely in use. Can take a moment.
pub type Check = Box<dyn FnMut() -> Surroundings + Send>;

/// What records one window.
pub struct Watch {
    pub check: Check,
    pub camera: Camera,
    /// The window's title now, if it has one. Quick enough for the UI thread.
    pub title: Box<dyn Fn() -> Option<String>>,
    /// Clicks are observed until this is dropped.
    pub observer: Box<dyn Observing>,
}

/// Takes screenshots of one window. Everything here can be called from any thread.
pub struct Camera {
    /// Takes one now. Can take a moment.
    pub take: Box<dyn FnMut() -> Result<Shot, NoShot> + Send>,
    /// To be made after each one, before it is used.
    pub check: Check,
    /// When the oldest press was that is still to be passed on. Never waits.
    pub waiting: Box<dyn Fn() -> Option<Instant> + Send>,
}

pub type OnPress = Box<dyn Fn() + Send>;

pub trait Observing {
    /// Clicks that would be lost if observing ended now. Never waits.
    fn unfinished(&self) -> Vec<Missed>;
}

impl Observing for Observer {
    fn unfinished(&self) -> Vec<Missed> {
        Observer::unfinished(self)
    }
}

/// What setting up and making a recording needs from macOS. Only what `watch` returns observes
/// input or reads a window's pixels.
pub trait System: Send + Sync {
    fn is_granted(&self, permission: Permission) -> bool;
    /// May show a macOS prompt.
    fn request(&self, permission: Permission);
    /// The windows of other apps, before any exclusion is applied.
    fn windows(&self) -> Vec<AppWindow>;
    /// Outlines an area of the screen until the result is dropped. Main thread only.
    fn outline(&self, frame: Frame, color: [f64; 3]) -> Option<Box<dyn Any>>;
    /// Calls `on_press` whenever Control-Option-Command-P is pressed, in any app, until the
    /// result is dropped. `None` if macOS refuses. Main thread only.
    fn shortcut(&self, on_press: OnPress) -> Option<Box<dyn Any>>;
    /// Starts to observe clicks in this window, and prepares to guard its recording and to take
    /// screenshots of it. Only for
    /// a recording that the user has started.
    fn watch(&self, window: &AppWindow, handler: Handler) -> Watch;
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

    fn shortcut(&self, on_press: OnPress) -> Option<Box<dyn Any>> {
        Some(Box::new(Shortcut::register(on_press)?))
    }

    fn watch(&self, window: &AppWindow, handler: Handler) -> Watch {
        let observer = Observer::start(window.id, window.pid, handler);
        let check = || -> Check {
            let mut guard = Guard::new(window.id, window.pid);
            let is_working = observer.status();
            Box::new(move || {
                let mut surroundings = guard.surroundings();
                // macOS turns off the observer when a permission is withdrawn, which can show
                // before the permission check does.
                surroundings.has_permissions &= is_working();
                surroundings
            })
        };
        let camera = demonstral_platform::Camera::new(window.id, window.pid);
        let (id, pid) = (window.id, window.pid);
        Watch {
            check: check(),
            camera: Camera {
                take: Box::new(move || camera.take()),
                check: check(),
                waiting: Box::new(observer.waiting()),
            },
            title: Box::new(move || demonstral_platform::window_title(id, pid)),
            observer: Box::new(observer),
        }
    }
}

#[cfg(test)]
pub mod fake {
    use std::{
        path::Path,
        sync::{Mutex, MutexGuard},
        time::Instant,
    };

    use demonstral_engine::{Mapping, Scope, ScreenPoint};
    use demonstral_platform::{Found, Input};
    use demonstral_policy::App;

    use super::*;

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
        /// Present only while clicks are observed.
        handler: Arc<Mutex<Option<Handler>>>,
        /// Another app has the shortcut.
        pub shortcut_is_taken: bool,
        /// Present only while the shortcut is registered.
        shortcut: Arc<Mutex<Option<OnPress>>>,
        /// Clicks that have not been dealt with.
        pub unfinished: Vec<Missed>,
        /// What the window shows, as one colour.
        pub shows: u8,
        /// Changes what it shows after every screenshot.
        pub is_moving: bool,
        /// Why there is no screenshot.
        pub no_shot: Option<NoShot>,
        /// Screenshots taken so far.
        pub shots: usize,
        /// Runs once, during the next screenshot.
        pub during_shot: Option<Box<dyn FnOnce() + Send>>,
    }

    impl Default for State {
        fn default() -> Self {
            Self {
                granted: Vec::new(),
                requested: Vec::new(),
                windows: Vec::new(),
                outlines: Arc::default(),
                surroundings: Surroundings::SAFE,
                handler: Arc::default(),
                shortcut_is_taken: false,
                shortcut: Arc::default(),
                unfinished: Vec::new(),
                shows: 1,
                is_moving: false,
                no_shot: None,
                shots: 0,
                during_shot: None,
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

        /// Presses the shortcut. Returns whether it is registered.
        pub fn press_shortcut(&self) -> bool {
            let shortcut = self.state().shortcut.clone();
            let shortcut = shortcut.lock().unwrap();
            shortcut.as_ref().map(|on_press| on_press()).is_some()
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
                look: &mut look,
            });
            self.input(Input::Up {
                pressed_at: at,
                at,
                is_click: true,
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
            Ok(Shot {
                scope: Scope::Window(1),
                width: 4,
                height: 2,
                mapping: Mapping {
                    origin: ScreenPoint { x: 1., y: 50. },
                    scale: 2.,
                },
                pixels: [shows, 0, 0, 255].repeat(8),
            })
        }

        /// The outlines on screen now.
        pub fn outlines(&self) -> Vec<Frame> {
            self.state().outlines.lock().unwrap().clone()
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

        fn shortcut(&self, on_press: OnPress) -> Option<Box<dyn Any>> {
            struct Registered(Arc<Mutex<Option<OnPress>>>);
            impl Drop for Registered {
                fn drop(&mut self) {
                    *self.0.lock().unwrap() = None;
                }
            }
            let state = self.state();
            if state.shortcut_is_taken {
                return None;
            }
            *state.shortcut.lock().unwrap() = Some(on_press);
            Some(Box::new(Registered(state.shortcut.clone())))
        }

        fn watch(&self, window: &AppWindow, handler: Handler) -> Watch {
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
            let observed = self.state().handler.clone();
            *observed.lock().unwrap() = Some(handler);
            let check = || -> Check {
                let state = self.0.clone();
                Box::new(move || state.lock().unwrap().surroundings)
            };
            let (mac, state) = (Self(self.0.clone()), self.0.clone());
            Watch {
                check: check(),
                camera: Camera {
                    take: Box::new(move || mac.take()),
                    check: check(),
                    waiting: Box::new(move || {
                        let unfinished = &state.lock().unwrap().unfinished;
                        unfinished.first().map(|missed| missed.from)
                    }),
                },
                title: {
                    let (state, id) = (self.0.clone(), window.id);
                    Box::new(move || {
                        let state = state.lock().unwrap();
                        let window = state.windows.iter().find(|window| window.id == id)?;
                        window.title.clone()
                    })
                },
                observer: Box::new(Observed(observed, self.0.clone())),
            }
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
