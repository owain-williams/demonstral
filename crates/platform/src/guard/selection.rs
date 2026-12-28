//! Which windows are being recorded. One list, shared by everything that records them, so that a
//! window that the user adds is in scope for all of it at the same moment.

use std::sync::{Arc, Mutex, MutexGuard};

/// The selected windows. Clones share the same list.
#[derive(Clone)]
pub struct Selection(Arc<Mutex<Selected>>);

struct Selected {
    /// IDs, each with the process it belongs to.
    windows: Vec<(u32, i32)>,
    /// The one that was found to be in use last.
    active: Option<u32>,
}

impl Selection {
    pub fn new(windows: impl IntoIterator<Item = (u32, i32)>) -> Self {
        Self(Arc::new(Mutex::new(Selected {
            windows: windows.into_iter().collect(),
            active: None,
        })))
    }

    /// Call this only for a window that the user chose.
    pub fn add(&self, id: u32, pid: i32) {
        let mut selected = self.lock();
        if !selected.windows.contains(&(id, pid)) {
            selected.windows.push((id, pid));
        }
    }

    pub(super) fn windows(&self) -> Vec<(u32, i32)> {
        self.lock().windows.clone()
    }

    pub(super) fn active(&self) -> Option<u32> {
        self.lock().active
    }

    pub(super) fn set_active(&self, id: u32) {
        self.lock().active = Some(id);
    }

    /// The window that was in use has closed, and that has been noticed.
    pub(super) fn forget_active(&self, id: u32) {
        self.lock().active.take_if(|active| *active == id);
    }

    fn lock(&self) -> MutexGuard<'_, Selected> {
        self.0.lock().expect("nothing panics while holding this")
    }
}
