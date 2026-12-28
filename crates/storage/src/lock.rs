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

/// For changing a session. Hold the file until every change is written.
pub fn exclusive(dir: &Path) -> Result<File> {
    lock(dir, File::try_lock)
}

/// For reading more than one file of a session, so that nothing changes in between.
pub fn shared(dir: &Path) -> Result<File> {
    lock(dir, File::try_lock_shared)
}

fn lock(
    dir: &Path,
    try_lock: fn(&File) -> std::result::Result<(), fs::TryLockError>,
) -> Result<File> {
    let folder = File::open(dir).doing("open the session")?;
    match try_lock(&folder) {
        Ok(()) => Ok(folder),
        Err(TryLockError::WouldBlock) => Err(Error::InUse),
        Err(TryLockError::Error(error)) => Err(error).doing("lock the session"),
    }
}
