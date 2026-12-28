//! Saves the authored workflow, one write at a time and always the latest version.

use std::sync::{Mutex, MutexGuard};

use demonstral_model::Workflow;
use demonstral_storage::{Result, SessionId, SessionStore};

pub struct Saver {
    store: SessionStore,
    id: SessionId,
    /// The latest version, until it is saved.
    waiting: Mutex<Option<Workflow>>,
    /// Held while writing. The store refuses two writes at once.
    writing: Mutex<()>,
}

impl Saver {
    pub fn new(store: SessionStore, id: SessionId) -> Self {
        Self {
            store,
            id,
            waiting: Mutex::new(None),
            writing: Mutex::new(()),
        }
    }

    /// Replaces what waits to be saved. Does not write anything.
    pub fn put(&self, workflow: Workflow) {
        *self.waiting() = Some(workflow);
    }

    pub fn is_waiting(&self) -> bool {
        self.waiting().is_some()
    }

    /// Writes what is waiting, after any write under way. If that fails, it keeps waiting.
    /// Call it away from the UI thread.
    pub fn save(&self) -> Result<()> {
        let _writing = self.writing.lock().expect("saving does not panic");
        let Some(workflow) = self.waiting().take() else {
            return Ok(());
        };
        let saved = self.store.save_workflow(self.id, &workflow);
        if saved.is_err() {
            // Unless there is a later version by now.
            self.waiting().get_or_insert(workflow);
        }
        saved
    }

    fn waiting(&self) -> MutexGuard<'_, Option<Workflow>> {
        self.waiting
            .lock()
            .expect("nothing panics while holding this")
    }
}
