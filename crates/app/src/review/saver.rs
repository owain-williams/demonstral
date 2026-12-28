//! Saves the authored workflow and deletes steps, one write at a time and always the latest
//! version.

use std::sync::{Mutex, MutexGuard};

use demonstral_model::{EventId, Workflow};
use demonstral_storage::{Result, SessionId, SessionStore};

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
    /// The recorded events of steps that were deleted from it.
    deleted_events: Vec<EventId>,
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
        self.put_deletion(workflow, Vec::new());
    }

    /// Does the same after a step was deleted, whose recorded events have to go as well.
    pub fn put_deletion(&self, workflow: Workflow, mut events: Vec<EventId>) {
        let mut waiting = self.waiting();
        if let Some(earlier) = waiting.take() {
            events.extend(earlier.deleted_events);
        }
        *waiting = Some(Unsaved {
            workflow,
            deleted_events: events,
        });
    }

    pub fn is_waiting(&self) -> bool {
        self.waiting().is_some()
    }

    /// Whether recorded events of a deleted step wait to be removed.
    pub fn is_deletion_waiting(&self) -> bool {
        let waiting = self.waiting();
        waiting
            .as_ref()
            .is_some_and(|unsaved| !unsaved.deleted_events.is_empty())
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
            .delete_events(self.id, &unsaved.workflow, &unsaved.deleted_events);
        if saved.is_err() {
            let mut waiting = self.waiting();
            match &mut *waiting {
                // There is a later version by now, but the same events still have to go.
                Some(later) => later.deleted_events.extend(unsaved.deleted_events),
                None => *waiting = Some(unsaved),
            }
        }
        saved
    }

    fn waiting(&self) -> MutexGuard<'_, Option<Unsaved>> {
        self.waiting
            .lock()
            .expect("nothing panics while holding this")
    }
}
