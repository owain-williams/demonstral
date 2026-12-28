//! What the screens use from outside GPUI, so that tests can stand in for macOS.

use std::{any::Any, sync::Arc};

use demonstral_platform::{AppWindow, Frame, Outline, Permission};
use demonstral_storage::{BlockedAppsStore, SessionStore};

#[derive(Clone)]
pub struct Services {
    pub store: SessionStore,
    pub blocked_apps: BlockedAppsStore,
    pub system: Arc<dyn System>,
}

/// What setting up a recording needs from macOS. There is deliberately nothing here that
/// observes input or reads a window's pixels.
pub trait System: Send + Sync {
    fn is_granted(&self, permission: Permission) -> bool;
    /// May show a macOS prompt.
    fn request(&self, permission: Permission);
    /// The windows of other apps, before any exclusion is applied.
    fn windows(&self) -> Vec<AppWindow>;
    /// Outlines an area of the screen until the result is dropped. Main thread only.
    fn outline(&self, frame: Frame, color: [f64; 3]) -> Option<Box<dyn Any>>;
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
}

#[cfg(test)]
pub mod fake {
    use std::{
        path::Path,
        sync::{Mutex, MutexGuard},
    };

    use demonstral_policy::App;

    use super::*;

    /// Reports whatever a test puts in it, and remembers what it was asked to do.
    #[derive(Default)]
    pub struct FakeMac(Mutex<State>);

    #[derive(Default)]
    pub struct State {
        pub granted: Vec<Permission>,
        pub requested: Vec<Permission>,
        pub windows: Vec<AppWindow>,
        pub outlines: Arc<Mutex<Vec<Frame>>>,
    }

    impl FakeMac {
        pub fn state(&self) -> MutexGuard<'_, State> {
            self.0.lock().unwrap()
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
