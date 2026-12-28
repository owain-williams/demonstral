//! Saves the authored workflow, one write at a time and always the latest version, and
//! deletes steps in between.

use std::sync::{Mutex, MutexGuard};

use demonstral_model::{StepId, Workflow};
use demonstral_storage::{Result, Saved, Session, SessionId, SessionStore};

pub struct Saver {
    store: SessionStore,
    id: SessionId,
    /// The latest version, until it is saved.
    waiting: Mutex<Option<Workflow>>,
    /// Held while writing. The store refuses two writes at once. Holds the steps that were
    /// deleted, because a version from before that could still be put here.
    writing: Mutex<Vec<StepId>>,
}

impl Saver {
    pub fn new(store: SessionStore, id: SessionId) -> Self {
        Self {
            store,
            id,
            waiting: Mutex::new(None),
            writing: Mutex::new(Vec::new()),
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
    /// Returns `None` if there was nothing to write. Call it away from the UI thread.
    pub fn save(&self) -> Result<Option<Saved>> {
        self.write(&self.writing())
    }

    /// Permanently deletes a step, after saving what is waiting, and returns what is left.
    /// Call it away from the UI thread.
    pub fn delete(&self, step: StepId) -> Result<Session> {
        let mut deleted = self.writing();
        // The store decides what to delete by what is saved.
        self.write(&deleted)?;
        let session = self.store.delete_step(self.id, step)?;
        deleted.push(step);
        Ok(session)
    }

    fn write(&self, deleted: &[StepId]) -> Result<Option<Saved>> {
        let Some(mut workflow) = self.waiting().take() else {
            return Ok(None);
        };
        for step in deleted {
            workflow.remove_step(*step);
        }
        let saved = self.store.save_workflow(self.id, &workflow);
        if saved.is_err() {
            // Unless there is a later version by now.
            self.waiting().get_or_insert(workflow);
        }
        saved.map(Some)
    }

    fn writing(&self) -> MutexGuard<'_, Vec<StepId>> {
        self.writing.lock().expect("saving does not panic")
    }

    fn waiting(&self) -> MutexGuard<'_, Option<Workflow>> {
        self.waiting
            .lock()
            .expect("nothing panics while holding this")
    }
}
