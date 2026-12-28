//! Collects the files of a bundle while it is put together.

use sha2::{Digest, Sha256};

use crate::{Error, Result, contract::FileEntry, publish::Staging};

/// Lists every file, and writes it if there is somewhere to write it to. That way a preview goes
/// through exactly the same steps as an export.
pub struct Files<'a> {
    staging: Option<&'a Staging>,
    is_cancelled: &'a dyn Fn() -> bool,
    listed: Vec<FileEntry>,
}

impl<'a> Files<'a> {
    pub fn new(staging: Option<&'a Staging>, is_cancelled: &'a dyn Fn() -> bool) -> Self {
        Self {
            staging,
            is_cancelled,
            listed: Vec::new(),
        }
    }

    pub fn may_go_on(&self) -> Result<()> {
        if (self.is_cancelled)() {
            return Err(Error::Cancelled);
        }
        Ok(())
    }

    /// Adds a file and lists it, unless the same content is there under another name. Returns the
    /// path at which the content is.
    pub fn add_shared(&mut self, path: String, content: &[u8]) -> Result<String> {
        let hash = sha256(content);
        match self.listed.iter().find(|file| file.sha256 == hash) {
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
        self.listed.push(FileEntry {
            path: path.into(),
            bytes: content.len() as u64,
            sha256: sha256(content),
        });
        Ok(())
    }

    /// For the manifest, which cannot list itself.
    pub fn add_unlisted(&self, path: &str, content: &[u8]) -> Result<()> {
        self.may_go_on()?;
        match self.staging {
            Some(staging) => staging.write(path, content),
            None => Ok(()),
        }
    }

    /// Every listed file, by path.
    pub fn listed(&self) -> Vec<FileEntry> {
        let mut files = self.listed.clone();
        files.sort_by(|a, b| a.path.cmp(&b.path));
        files
    }
}

pub fn sha256(content: &[u8]) -> String {
    let hash = Sha256::digest(content);
    hash.iter().map(|byte| format!("{byte:02x}")).collect()
}
