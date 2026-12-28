//! Durable, owner-only files.
//!
//! On macOS `File::sync_all` uses `F_FULLFSYNC`, so synced data survives power loss.

use std::{
    fs::{self, DirBuilder, File, OpenOptions, Permissions},
    io::{self, Write},
    os::unix::fs::{DirBuilderExt, OpenOptionsExt, PermissionsExt},
    path::Path,
};

/// Creates a directory, and any missing parents, that only the user can access.
/// Also corrects the permissions of a directory that already exists.
pub fn create_private_dir(path: &Path) -> io::Result<()> {
    DirBuilder::new().recursive(true).mode(0o700).create(path)?;
    fs::set_permissions(path, Permissions::from_mode(0o700))
}

/// Creates a new file that only the user can access.
pub fn create_private_file(path: &Path) -> io::Result<File> {
    OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(path)
}

/// Makes the names in a directory durable, after creating or renaming an entry.
pub fn sync_dir(path: &Path) -> io::Result<()> {
    File::open(path)?.sync_all()
}

/// Replaces `dir/name` in one step. After a crash or an error the file holds either
/// all of the old content or all of the new.
pub fn replace(dir: &Path, name: &str, content: &[u8]) -> io::Result<()> {
    let temporary = dir.join(format!(".{name}.tmp"));
    // Left behind only if an earlier attempt was cut short.
    match fs::remove_file(&temporary) {
        Err(error) if error.kind() != io::ErrorKind::NotFound => return Err(error),
        _ => {}
    }
    let written = create_private_file(&temporary)
        .and_then(|mut file| {
            crash_point();
            file.write_all(content)?;
            file.sync_all()
        })
        .and_then(|()| {
            crash_point();
            fs::rename(&temporary, dir.join(name))
        });
    if written.is_err() {
        let _ = fs::remove_file(&temporary);
    }
    written?;
    crash_point();
    sync_dir(dir)
}

/// Removes a file, or a directory with everything in it, unless it is gone already.
pub fn remove(path: &Path) -> io::Result<()> {
    crash_point();
    let removed = match fs::symlink_metadata(path) {
        Ok(metadata) if metadata.is_dir() => fs::remove_dir_all(path),
        Ok(_) => fs::remove_file(path),
        Err(error) => Err(error),
    };
    match removed {
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        removed => removed,
    }
}

/// Between two changes on disk, where tests can end what is running as a crash would.
#[cfg(not(test))]
fn crash_point() {}

#[cfg(test)]
use crash::point as crash_point;

#[cfg(test)]
pub mod crash {
    use std::{
        cell::Cell,
        panic::{AssertUnwindSafe, catch_unwind, resume_unwind},
    };

    thread_local! {
        static REMAINING: Cell<Option<usize>> = const { Cell::new(None) };
    }

    struct Crash;

    pub fn point() {
        match REMAINING.get() {
            Some(0) => {
                REMAINING.set(None);
                resume_unwind(Box::new(Crash));
            }
            Some(remaining) => REMAINING.set(Some(remaining - 1)),
            None => {}
        }
    }

    /// Runs `work` until it has passed `points` crash points. Then it ends without cleaning
    /// up, except that locks are released, as they are when a process ends. `None` if it
    /// crashed.
    pub fn after<T>(points: usize, work: impl FnOnce() -> T) -> Option<T> {
        REMAINING.set(Some(points));
        let result = catch_unwind(AssertUnwindSafe(work));
        REMAINING.set(None);
        match result {
            Ok(result) => Some(result),
            Err(cause) if cause.is::<Crash>() => None,
            Err(cause) => resume_unwind(cause),
        }
    }
}

/// Total size of the files in a directory. Does not follow symbolic links.
pub fn size_of_dir(path: &Path) -> io::Result<u64> {
    let mut total = 0;
    for entry in fs::read_dir(path)? {
        let entry = entry?;
        let metadata = entry.metadata()?;
        total += if metadata.is_dir() {
            size_of_dir(&entry.path())?
        } else {
            metadata.len()
        };
    }
    Ok(total)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_failed_replacement_keeps_the_old_content() {
        let dir = tempfile::tempdir().unwrap();
        replace(dir.path(), "a.json", b"old").unwrap();

        fs::set_permissions(dir.path(), Permissions::from_mode(0o500)).unwrap();
        assert!(replace(dir.path(), "a.json", b"new").is_err());
        fs::set_permissions(dir.path(), Permissions::from_mode(0o700)).unwrap();

        assert_eq!(fs::read(dir.path().join("a.json")).unwrap(), b"old");
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 1);
    }

    #[test]
    fn an_abandoned_temporary_file_does_not_block_replacement() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join(".a.json.tmp"), b"half").unwrap();
        replace(dir.path(), "a.json", b"new").unwrap();
        assert_eq!(fs::read(dir.path().join("a.json")).unwrap(), b"new");
    }
}
