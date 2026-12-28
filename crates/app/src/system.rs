//! What the screens use from outside GPUI, so that tests can stand in for macOS.

use std::{any::Any, sync::Arc};

use demonstral_platform::{
    AppWindow, Frame, Guard, Handler, Missed, Observer, Outline, Permission,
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
    /// Clicks are observed until this is dropped.
    pub observer: Box<dyn Observing>,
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

/// What setting up and making a recording needs from macOS. Only `watch` observes input, and
/// nothing reads a window's pixels.
pub trait System: Send + Sync {
    fn is_granted(&self, permission: Permission) -> bool;
    /// May show a macOS prompt.
    fn request(&self, permission: Permission);
    /// The windows of other apps, before any exclusion is applied.
    fn windows(&self) -> Vec<AppWindow>;
    /// Outlines an area of the screen until the result is dropped. Main thread only.
    fn outline(&self, frame: Frame, color: [f64; 3]) -> Option<Box<dyn Any>>;
    /// Starts to observe clicks in this window, and prepares to guard its recording. Only for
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

    fn watch(&self, window: &AppWindow, handler: Handler) -> Watch {
        let mut guard = Guard::new(window.id, window.pid);
        let observer = Observer::start(window.id, window.pid, handler);
        let is_working = observer.status();
        Watch {
            check: Box::new(move || {
                let mut surroundings = guard.surroundings();
                // macOS turns off the observer when a permission is withdrawn, which can show
                // before the permission check does.
                surroundings.has_permissions &= is_working();
                surroundings
            }),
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
        /// Clicks that have not been dealt with.
        pub unfinished: Vec<Missed>,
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
                unfinished: Vec::new(),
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
                look: &mut look,
            });
            self.input(Input::Up {
                pressed_at: at,
                is_click: true,
            });
            was_seen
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

        fn watch(&self, _: &AppWindow, handler: Handler) -> Watch {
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
            let state = self.0.clone();
            Watch {
                check: Box::new(move || state.lock().unwrap().surroundings),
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
