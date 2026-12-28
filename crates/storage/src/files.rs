//! Durable, owner-only files.
//!
//! On macOS `File::sync_all` uses `F_FULLFSYNC`, so synced data survives power loss.

use std::{
    fs::{self, DirBuilder, File, OpenOptions, Permissions},
    io::{self, Write},
    ops::{Deref, DerefMut},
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
    replace_after(dir, name, content, |_| Ok(())).map(drop)
}

/// A file that is locked until this is dropped.
///
/// Closing the file would not be enough. A process that is being started at that moment, by any
/// thread, has a copy of the open file until it runs its own program, and the lock would last as
/// long as that copy.
pub struct Locked(File);

impl Locked {
    /// Takes a file that has just been locked.
    pub fn new(file: File) -> Self {
        Self(file)
    }
}

impl Drop for Locked {
    fn drop(&mut self) {
        // If this fails, closing the file still releases the lock.
        let _ = self.0.unlock();
    }
}

impl Deref for Locked {
    type Target = File;

    fn deref(&self) -> &File {
        &self.0
    }
}

impl DerefMut for Locked {
    fn deref_mut(&mut self) -> &mut File {
        &mut self.0
    }
}

/// Does the same for a file that is used as a lock. The new file is locked before it gets its
/// name, so the lock is held throughout by whoever holds both the old file and the returned one.
pub fn replace_locked(dir: &Path, name: &str, content: &[u8]) -> io::Result<Locked> {
    replace_after(dir, name, content, File::lock).map(Locked::new)
}

fn replace_after(
    dir: &Path,
    name: &str,
    content: &[u8],
    prepare: impl FnOnce(&File) -> io::Result<()>,
) -> io::Result<File> {
    let temporary = dir.join(format!(".{name}.tmp"));
    // Left behind only if an earlier attempt was cut short.
    remove(&temporary)?;
    let written = may_go_on()
        .and_then(|()| create_private_file(&temporary))
        .and_then(|mut file| {
            may_go_on()?;
            file.write_all(content)?;
            file.sync_all()?;
            prepare(&file)?;
            may_go_on()?;
            fs::rename(&temporary, dir.join(name))?;
            Ok(file)
        });
    if written.is_err() {
        let _ = remove(&temporary);
    }
    let file = written?;
    may_go_on()?;
    sync_dir(dir)?;
    Ok(file)
}

/// Removes a file, if it is there.
pub fn remove(path: &Path) -> io::Result<()> {
    may_go_on()?;
    match fs::remove_file(path) {
        Err(error) if error.kind() != io::ErrorKind::NotFound => Err(error),
        _ => Ok(()),
    }
}

/// Called before every change to a file, so that tests can stop there as a crash would.
#[cfg(not(test))]
fn may_go_on() -> io::Result<()> {
    Ok(())
}

#[cfg(test)]
use crash::may_go_on;

#[cfg(test)]
pub mod crash {
    use std::{cell::Cell, io};

    thread_local! {
        static CHANGES_LEFT: Cell<Option<u32>> = const { Cell::new(None) };
    }

    /// Runs `act`, letting it make only so many changes to files. Every later one fails,
    /// including those that would clean up, because a crashed process does not do that either.
    pub fn after<T>(changes: u32, act: impl FnOnce() -> T) -> T {
        CHANGES_LEFT.set(Some(changes));
        let result = act();
        CHANGES_LEFT.set(None);
        result
    }

    pub fn may_go_on() -> io::Result<()> {
        match CHANGES_LEFT.get() {
            None => Ok(()),
            Some(0) => Err(io::Error::other("crashed")),
            Some(left) => {
                CHANGES_LEFT.set(Some(left - 1));
                Ok(())
            }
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
