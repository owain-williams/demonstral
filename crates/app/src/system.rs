//! What the screens use from outside GPUI, so that tests can stand in for macOS.

use std::{any::Any, sync::Arc, time::Instant};

use demonstral_engine::Shot;
use demonstral_platform::{
    AppWindow, Frame, Guard, Handler, Missed, Moment, NoShot, Observer, Outline, Permission,
    Selected, Selection,
};
use demonstral_storage::{BlockedAppsStore, SessionStore};

#[derive(Clone)]
pub struct Services {
    pub store: SessionStore,
    pub blocked_apps: BlockedAppsStore,
    pub system: Arc<dyn System>,
}

/// Checks once whether a selected window is safely in use. Can take a moment.
pub type Check = Box<dyn FnMut() -> Moment + Send>;

/// What records the selected windows.
pub struct Watch {
    pub check: Check,
    pub camera: Camera,
    /// Clicks are observed until this is dropped.
    pub observer: Box<dyn Observing>,
    /// Adds a window to those recorded. Only for one that the user has just chosen to add.
    pub extend: Box<dyn Fn(&AppWindow)>,
}

/// Takes screenshots of the selected windows. Everything here can be called from any thread.
pub struct Camera {
    /// Takes one of a window now, by its ID. Can take a moment.
    pub take: Box<dyn FnMut(u32) -> Result<Shot, NoShot> + Send>,
    /// To be made after each one, before it is used.
    pub check: Check,
    /// When the oldest press was that is still to be passed on. Never waits.
    pub waiting: Box<dyn Fn() -> Option<Instant> + Send>,
}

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
    /// Starts to observe clicks in these windows, and prepares to guard their recording and to
    /// take screenshots of them. Only for a recording that the user has started.
    fn watch(&self, windows: &[AppWindow], handler: Handler) -> Watch;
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
        let selection = Selection::new(windows.iter().map(Selected::from));
        let observer = Observer::start(selection.clone(), handler);
        let check = || -> Check {
            let mut guard = Guard::new(selection.clone());
            let is_working = observer.status();
            Box::new(move || {
                let mut moment = guard.check();
                // macOS turns off the observer when a permission is withdrawn, which can show
                // before the permission check does.
                moment.surroundings.has_permissions &= is_working();
                moment
            })
        };
        let mut camera = demonstral_platform::Camera::new(selection.clone());
        Watch {
            check: check(),
            camera: Camera {
                take: Box::new(move |id| camera.take(id)),
                check: check(),
                waiting: Box::new(observer.waiting()),
            },
            observer: Box::new(observer),
            extend: Box::new(move |window| selection.add(window.into())),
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

    use demonstral_engine::{Mapping, Scope, ScreenPoint, SelectedWindow, WindowContext};
    use demonstral_platform::{Found, Input};
    use demonstral_policy::{App, Surroundings, WindowOwnership};

    use super::*;

    /// Reports whatever a test puts in it, and remembers what it was asked to do.
    #[derive(Default)]
    pub struct FakeMac(Arc<Mutex<State>>);

    pub struct State {
        pub granted: Vec<Permission>,
        pub requested: Vec<Permission>,
        pub windows: Vec<AppWindow>,
        pub outlines: Arc<Mutex<Vec<Frame>>>,
        /// What the guard finds, apart from which window is active.
        pub surroundings: Surroundings,
        /// The active window. If it is not recorded, that overrides `surroundings`.
        pub active: u32,
        /// The windows being recorded.
        pub recorded: Vec<u32>,
        /// Present only while clicks are observed.
        handler: Arc<Mutex<Option<Handler>>>,
        /// Clicks that have not been dealt with.
        pub unfinished: Vec<Missed>,
        /// What the window shows, as one colour.
        pub shows: u8,
        /// Changes what it shows after every screenshot.
        pub is_moving: bool,
        /// Why there is no screenshot.
        pub no_shot: Option<NoShot>,
        /// The windows that screenshots were taken of so far.
        pub shots: Vec<u32>,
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
                active: 1,
                recorded: Vec::new(),
                handler: Arc::default(),
                unfinished: Vec::new(),
                shows: 1,
                is_moving: false,
                no_shot: None,
                shots: Vec::new(),
                during_shot: None,
            }
        }
    }

    impl State {
        fn moment(&self) -> Moment {
            let mut surroundings = self.surroundings;
            let is_recorded = self.recorded.contains(&self.active);
            if surroundings.active.permits_capture() && !is_recorded {
                surroundings.active = WindowOwnership::Unselected;
            }
            let active = self.windows.iter().find(|window| window.id == self.active);
            let is_known = |window: &&AppWindow| {
                let mut recorded = self
                    .windows
                    .iter()
                    .filter(|w| self.recorded.contains(&w.id));
                recorded.any(|recorded| recorded.pid == window.pid)
            };
            Moment {
                surroundings,
                window: active
                    .filter(|_| surroundings.active.permits_capture())
                    .map(selected),
                addable: active
                    .filter(|_| surroundings.active == WindowOwnership::Unselected && !is_recorded)
                    .filter(is_known)
                    .map(|window| window.id),
            }
        }
    }

    /// A window as the guard describes it.
    pub fn selected(window: &AppWindow) -> SelectedWindow {
        SelectedWindow {
            id: window.id,
            context: WindowContext {
                app: window.app.name.clone(),
                title: window.title.clone(),
            },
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
                look: &mut look,
            });
            self.input(Input::Up {
                pressed_at: at,
                at,
                is_click: true,
            });
            was_seen
        }

        fn take(&self, id: u32) -> Result<Shot, NoShot> {
            let during = self.state().during_shot.take();
            if let Some(during) = during {
                during();
            }
            let mut state = self.state();
            assert!(state.recorded.contains(&id));
            state.shots.push(id);
            if let Some(problem) = state.no_shot.clone() {
                return Err(problem);
            }
            let shows = state.shows;
            state.shows = shows.wrapping_add(state.is_moving.into());
            Ok(Shot {
                scope: Scope::Window(id),
                width: 4,
                height: 2,
                mapping: Mapping {
                    origin: ScreenPoint { x: 1., y: 50. },
                    scale: 2.,
                },
                window: ScreenPoint { x: 1., y: 50. },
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
            self.state().recorded = windows.iter().map(|window| window.id).collect();
            let observed = self.state().handler.clone();
            *observed.lock().unwrap() = Some(handler);
            let check = || -> Check {
                let state = self.0.clone();
                Box::new(move || state.lock().unwrap().moment())
            };
            let (mac, state) = (Self(self.0.clone()), self.0.clone());
            let extended = self.0.clone();
            Watch {
                check: check(),
                camera: Camera {
                    take: Box::new(move |id| mac.take(id)),
                    check: check(),
                    waiting: Box::new(move || {
                        let unfinished = &state.lock().unwrap().unfinished;
                        unfinished.first().map(|missed| missed.from)
                    }),
                },
                observer: Box::new(Observed(observed, self.0.clone())),
                extend: Box::new(move |window| {
                    extended.lock().unwrap().recorded.push(window.id);
                }),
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
