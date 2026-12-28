//! Puts a bundle together out of sight, and moves it into place only when it is whole.

use std::{
    fs::{self, File, Permissions},
    io::{self, Write},
    os::unix::fs::PermissionsExt,
    path::Path,
};

use sha2::{Digest, Sha256};
use tempfile::TempDir;

use crate::{Error, Result, contract::FileEntry};

/// Removed with everything in it unless it is published.
pub struct Staging {
    /// `None` if only the paths matter and nothing is to be written.
    dir: Option<TempDir>,
    files: Vec<FileEntry>,
}

impl Staging {
    /// Next to the destination, because a folder can be moved in one step only within a disk.
    pub fn new(destination: &Path) -> Result<Self> {
        if fs::symlink_metadata(destination).is_ok() {
            return Err(Error::DestinationExists);
        }
        let parent = destination
            .parent()
            .ok_or_else(|| io::Error::from(io::ErrorKind::InvalidInput))?;
        let dir = tempfile::Builder::new()
            .prefix(".demonstral-export-")
            // Less whatever the user's settings take away, like any other folder they make.
            .permissions(Permissions::from_mode(0o777))
            .tempdir_in(parent)?;
        Ok(Self {
            dir: Some(dir),
            files: Vec::new(),
        })
    }

    /// Works like any other, but writes nothing and cannot be published.
    pub fn none() -> Self {
        Self {
            dir: None,
            files: Vec::new(),
        }
    }

    /// Adds a file and lists it, unless the same content is there under another name. Returns the
    /// path at which the content is.
    pub fn add_shared(&mut self, path: String, content: &[u8]) -> Result<String> {
        let hash = sha256(content);
        match self.files.iter().find(|file| file.sha256 == hash) {
            Some(file) => Ok(file.path.clone()),
            None => {
                self.add(&path, content)?;
                Ok(path)
            }
        }
    }

    /// Adds a file and lists it. The path is relative to the bundle.
    pub fn add(&mut self, path: &str, content: &[u8]) -> Result<()> {
        self.add_unlisted(path, content)?;
        self.files.push(FileEntry {
            path: path.into(),
            bytes: content.len() as u64,
            sha256: sha256(content),
        });
        Ok(())
    }

    /// For the manifest, which cannot list itself.
    pub fn add_unlisted(&self, path: &str, content: &[u8]) -> Result<()> {
        let Some(dir) = &self.dir else {
            return Ok(());
        };
        let mut file = File::create_new(dir.path().join(path))?;
        file.write_all(content)?;
        file.sync_all()?;
        Ok(())
    }

    pub fn add_dir(&self, path: &str) -> Result<()> {
        if let Some(dir) = &self.dir {
            fs::create_dir(dir.path().join(path))?;
        }
        Ok(())
    }

    /// Every listed file, by path.
    pub fn files(&self) -> Vec<FileEntry> {
        let mut files = self.files.clone();
        files.sort_by(|a, b| a.path.cmp(&b.path));
        files
    }

    pub fn publish(self, destination: &Path) -> Result<()> {
        let dir = self
            .dir
            .ok_or_else(|| io::Error::from(io::ErrorKind::NotFound))?;
        // Moving a folder replaces an empty one that is in the way, so the name is claimed
        // first: this fails if anything at all is there by now.
        fs::create_dir(destination).map_err(|error| match error.kind() {
            io::ErrorKind::AlreadyExists => Error::DestinationExists,
            _ => Error::Write(error),
        })?;
        if let Err(error) = fs::rename(dir.path(), destination) {
            // Only if it is still empty.
            let _ = fs::remove_dir(destination);
            return Err(error.into());
        }
        // It is somewhere else now, so there is nothing left to remove.
        let _ = dir.keep();
        if let Some(parent) = destination.parent() {
            // The bundle is whole and in place, whether or not the disk supports this.
            let _ = File::open(parent).and_then(|dir| dir.sync_all());
        }
        Ok(())
    }
}

fn sha256(content: &[u8]) -> String {
    let hash = Sha256::digest(content);
    hash.iter().map(|byte| format!("{byte:02x}")).collect()
}
