//! The windows the user selected, shared by everything that records them.

use std::sync::{Arc, Mutex, MutexGuard};

use crate::AppWindow;

/// One window that the user selected.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Selected {
    pub id: u32,
    pub pid: i32,
    /// The name of its app.
    pub app: String,
}

impl From<&AppWindow> for Selected {
    fn from(window: &AppWindow) -> Self {
        Self {
            id: window.id,
            pid: window.pid,
            app: window.app.name.clone(),
        }
    }
}

/// The scope of a recording. Clones share it, so a window added to one is added to all.
///
/// It applies no privacy exclusion: ask `demonstral-policy` before adding a window.
#[derive(Clone, Debug, Default)]
pub struct Selection(Arc<Mutex<State>>);

#[derive(Debug, Default)]
struct State {
    windows: Vec<Selected>,
    /// The window that was active last, until it is found to have closed.
    last_active: Option<u32>,
}

impl Selection {
    pub fn new(windows: impl IntoIterator<Item = Selected>) -> Self {
        let selection = Self::default();
        for window in windows {
            selection.add(window);
        }
        selection
    }

    /// Adds a window, once. From here on it is captured whenever it is active.
    pub fn add(&self, window: Selected) {
        let mut state = self.state();
        if !state.windows.iter().any(|known| known.id == window.id) {
            state.windows.push(window);
        }
    }

    pub(crate) fn windows(&self) -> Vec<Selected> {
        self.state().windows.clone()
    }

    pub(crate) fn last_active(&self) -> Option<u32> {
        self.state().last_active
    }

    pub(crate) fn set_active(&self, id: u32) {
        self.state().last_active = Some(id);
    }

    /// The window that was active last has closed. True only for the first to notice, so that
    /// a second one cannot suspend the recording again after the user has resumed it.
    pub(crate) fn take_closed(&self, id: u32) -> bool {
        self.state()
            .last_active
            .take_if(|last| *last == id)
            .is_some()
    }

    fn state(&self) -> MutexGuard<'_, State> {
        self.0.lock().expect("nothing panics while holding this")
    }
}
