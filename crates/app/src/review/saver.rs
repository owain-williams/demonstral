//! Saves the authored workflow and removes what was deleted or redacted, one write at a time and always the latest
//! version.

use std::sync::{Mutex, MutexGuard};

use demonstral_model::Workflow;
use demonstral_storage::{Removal, Result, SessionId, SessionStore};

pub struct Saver {
    store: SessionStore,
    id: SessionId,
    /// The latest version, until it is saved.
    waiting: Mutex<Option<Unsaved>>,
    /// Held while writing. The store refuses two writes at once.
    writing: Mutex<()>,
}

struct Unsaved {
    workflow: Workflow,
    /// What was deleted or redacted since the last save.
    removal: Removal,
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
        self.put_removal(workflow, Removal::default());
    }

    /// Does the same after something was deleted or redacted, which has to go from storage too.
    pub fn put_removal(&self, workflow: Workflow, removal: Removal) {
        let mut waiting = self.waiting();
        let mut all = waiting
            .take()
            .map(|earlier| earlier.removal)
            .unwrap_or_default();
        all.then(removal);
        *waiting = Some(Unsaved {
            workflow,
            removal: all,
        });
    }

    pub fn is_waiting(&self) -> bool {
        self.waiting().is_some()
    }

    /// Whether something that was deleted or redacted waits to be removed.
    pub fn is_removal_waiting(&self) -> bool {
        let waiting = self.waiting();
        waiting
            .as_ref()
            .is_some_and(|unsaved| !unsaved.removal.is_empty())
    }

    /// Writes what is waiting, after any write under way. If that fails, it keeps waiting.
    /// Call it away from the UI thread.
    pub fn save(&self) -> Result<()> {
        let _writing = self.writing.lock().expect("saving does not panic");
        let Some(unsaved) = self.waiting().take() else {
            return Ok(());
        };
        let saved = self
            .store
            .remove(self.id, &unsaved.workflow, unsaved.removal.clone());
        if saved.is_err() {
            let mut waiting = self.waiting();
            match &mut *waiting {
                // There is a later version by now, but the same still has to go first.
                Some(later) => {
                    let mut removal = unsaved.removal;
                    removal.then(std::mem::take(&mut later.removal));
                    later.removal = removal;
                }
                None => *waiting = Some(unsaved),
            }
        }
        saved
    }

    /// Runs `read` on the session while nothing here writes to it. Saving waits until it is done,
    /// also when the app quits. Call it away from the UI thread.
    pub fn while_not_writing<T>(&self, read: impl FnOnce(&SessionStore, SessionId) -> T) -> T {
        let _writing = self.writing.lock().expect("saving does not panic");
        read(&self.store, self.id)
    }

    fn waiting(&self) -> MutexGuard<'_, Option<Unsaved>> {
        self.waiting
            .lock()
            .expect("nothing panics while holding this")
    }
}
