//! What the screens use from outside GPUI, so that tests can stand in for macOS.

use std::{
    any::Any,
    sync::{Arc, atomic::AtomicBool},
};

use demonstral_platform::{AppWindow, Frame, Outline, Permission, Watcher};
use demonstral_policy::Surroundings;
use demonstral_storage::{BlockedAppsStore, SessionStore};

#[derive(Clone)]
pub struct Services {
    pub store: SessionStore,
    pub blocked_apps: BlockedAppsStore,
    pub system: Arc<dyn System>,
}

/// What setting up and guarding a recording needs from macOS. There is deliberately nothing here that
/// observes input or reads a window's pixels.
pub trait System: Send + Sync {
    fn is_granted(&self, permission: Permission) -> bool;
    /// May show a macOS prompt.
    fn request(&self, permission: Permission);
    /// The windows of other apps, before any exclusion is applied.
    fn windows(&self) -> Vec<AppWindow>;
    /// Outlines an area of the screen until the result is dropped. Main thread only.
    fn outline(&self, frame: Frame, color: [f64; 3]) -> Option<Box<dyn Any>>;
    /// Prepares to watch over a window while it is recorded.
    fn watch(&self, window: &AppWindow) -> Box<dyn Watch>;
}

/// Sees whether a window is safely in use.
pub trait Watch: Send {
    /// `None` if macOS cannot say. Can take a while, so call it in the background.
    /// `panel_has_keyboard` is kept up to date by the UI thread.
    fn look(&mut self, panel_has_keyboard: &AtomicBool) -> Option<Surroundings>;
}

impl Watch for Watcher {
    fn look(&mut self, panel_has_keyboard: &AtomicBool) -> Option<Surroundings> {
        Watcher::look(self, panel_has_keyboard)
    }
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

    fn watch(&self, window: &AppWindow) -> Box<dyn Watch> {
        Box::new(Watcher::new(window))
    }
}

#[cfg(test)]
pub mod fake {
    use std::{
        path::Path,
        sync::{Mutex, MutexGuard, atomic::Ordering},
    };

    use demonstral_policy::{App, SecureFocus, WindowOwnership};

    use super::*;

    /// Reports whatever a test puts in it, and remembers what it was asked to do.
    #[derive(Default)]
    pub struct FakeMac(Arc<Mutex<State>>);

    pub struct State {
        pub granted: Vec<Permission>,
        pub requested: Vec<Permission>,
        pub windows: Vec<AppWindow>,
        pub outlines: Arc<Mutex<Vec<Frame>>>,
        /// What a guard sees, apart from permissions. `None` when it cannot look.
        pub surroundings: Option<Surroundings>,
        /// What the last look was told.
        pub panel_has_keyboard: bool,
    }

    /// The chosen window is in use, and nothing secret is being typed.
    pub const SAFE: Surroundings = Surroundings {
        has_permissions: true,
        window_exists: true,
        active_window: WindowOwnership::Selected,
        secure_focus: SecureFocus::No,
        secure_input: false,
    };

    impl Default for State {
        fn default() -> Self {
            Self {
                granted: Vec::new(),
                requested: Vec::new(),
                windows: Vec::new(),
                outlines: Arc::default(),
                surroundings: Some(SAFE),
                panel_has_keyboard: false,
            }
        }
    }

    struct FakeWatch(Arc<Mutex<State>>);

    impl Watch for FakeWatch {
        fn look(&mut self, panel_has_keyboard: &AtomicBool) -> Option<Surroundings> {
            let mut state = self.0.lock().unwrap();
            state.panel_has_keyboard = panel_has_keyboard.load(Ordering::SeqCst);
            Some(Surroundings {
                has_permissions: state.granted.len() == Permission::ALL.len(),
                ..state.surroundings?
            })
        }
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

        fn watch(&self, _: &AppWindow) -> Box<dyn Watch> {
            Box::new(FakeWatch(self.0.clone()))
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
