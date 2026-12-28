//! Who may use a session folder.
//!
//! The lock is on the folder itself, not on a file in it, because files are replaced and a
//! lock does not carry over to the replacement. The system releases it when the process ends
//! for any reason, so a held lock on a session that is being recorded means a live recording.

use std::{
    fs::{self, File, TryLockError},
    path::Path,
};

use crate::error::{Error, Result, While};

/// Holds a session until it is dropped.
#[derive(Debug)]
pub struct Lock(File);

impl Drop for Lock {
    fn drop(&mut self) {
        // Closing the file is not enough: a process that is being started at this moment has a
        // copy of it, which would hold the lock a little longer.
        let _ = self.0.unlock();
    }
}

/// For changing a session. Hold the lock until every change is written.
pub fn exclusive(dir: &Path) -> Result<Lock> {
    lock(dir, File::try_lock)
}

/// For reading more than one file of a session, so that nothing changes in between.
pub fn shared(dir: &Path) -> Result<Lock> {
    lock(dir, File::try_lock_shared)
}

fn lock(
    dir: &Path,
    try_lock: fn(&File) -> std::result::Result<(), fs::TryLockError>,
) -> Result<Lock> {
    let folder = File::open(dir).doing("open the session")?;
    match try_lock(&folder) {
        Ok(()) => Ok(Lock(folder)),
        Err(TryLockError::WouldBlock) => Err(Error::InUse),
        Err(TryLockError::Error(error)) => Err(error).doing("lock the session"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_copy_of_the_file_does_not_keep_the_lock() {
        let dir = tempfile::tempdir().unwrap();
        let lock = exclusive(dir.path()).unwrap();
        // As a process that is being started has.
        let _copy = lock.0.try_clone().unwrap();
        assert!(matches!(shared(dir.path()), Err(Error::InUse)));
        drop(lock);
        exclusive(dir.path()).unwrap();
    }
}
