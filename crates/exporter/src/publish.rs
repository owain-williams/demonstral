//! Puts a bundle together out of sight, and moves it into place only when it is whole.

use std::{
    collections::BTreeSet,
    fs::{self, File, Permissions},
    io::{self, Write},
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
};

use demonstral_storage::SessionId;
use rustix::{
    fs::{CWD, RenameFlags, renameat_with},
    io::Errno,
};
use tempfile::TempDir;

use crate::{
    Error, Existing, Result,
    check::Problem,
    contract::FileEntry,
    destination::{Destination, Occupied, inspect, sidecar_of},
    files::sha256,
};

/// Removed with everything in it unless it is published.
pub struct Staging {
    dir: TempDir,
}

impl Staging {
    /// Next to the destination, because a folder can be moved in one step only within a disk.
    pub fn new(destination: &Path) -> Result<Self> {
        let parent = destination
            .parent()
            .ok_or_else(|| io::Error::from(io::ErrorKind::InvalidInput))?;
        let dir = tempfile::Builder::new()
            .prefix(".demonstral-export-")
            // Less whatever the user's settings take away, like any other folder they make.
            .permissions(Permissions::from_mode(0o777))
            .tempdir_in(parent)?;
        fs::create_dir(dir.path().join("screenshots"))?;
        Ok(Self { dir })
    }

    /// The path is relative to the bundle.
    pub fn write(&self, path: &str, content: &[u8]) -> Result<()> {
        let mut file = File::create_new(self.dir.path().join(path))?;
        file.write_all(content)?;
        file.sync_all()?;
        Ok(())
    }

    #[cfg(test)]
    pub fn path(&self) -> &Path {
        self.dir.path()
    }

    /// Reads everything back, and compares it with what should be there.
    pub fn verify(&self, files: &[FileEntry], manifest: &[u8]) -> Result<()> {
        let hash = sha256(manifest);
        let listed = files.iter().map(|file| (&*file.path, &*file.sha256));
        let mut expected = BTreeSet::from(["screenshots".to_owned()]);
        for (path, hash) in listed.chain([("manifest.json", &*hash)]) {
            let content = fs::read(self.dir.path().join(path));
            if !content.is_ok_and(|content| sha256(&content) == hash) {
                return Err(Problem::new(path, "was not written correctly").into());
            }
            expected.insert(path.into());
        }
        for folder in ["", "screenshots/"] {
            for entry in fs::read_dir(self.dir.path().join(folder))? {
                let entry = entry?;
                let name = entry.file_name();
                let name = name.to_string_lossy();
                let path = format!("{folder}{name}");
                // macOS makes these by itself, next to a file that is expected.
                let is_sidecar = entry.file_type()?.is_file()
                    && sidecar_of(&name)
                        .is_some_and(|owner| expected.contains(&format!("{folder}{owner}")));
                if !expected.contains(&path) && !is_sidecar {
                    return Err(Problem::new(path, "does not belong in the bundle").into());
                }
            }
        }
        Ok(())
    }

    /// Moves the bundle into place in one step. Returns where the bundle that it replaced still
    /// is, if that could not be removed.
    pub fn publish(
        self,
        destination: &Path,
        workflow: SessionId,
        existing: Existing,
    ) -> Result<Option<PathBuf>> {
        // It may no longer be what it was when the user decided.
        let leftover = match (inspect(destination, workflow)?, existing) {
            (Destination::Free, _) => {
                self.move_to(destination)?;
                None
            }
            (Destination::SameWorkflow, Existing::Replace) => {
                self.replace(destination, workflow)?
            }
            (Destination::SameWorkflow, Existing::Keep) => {
                return Err(Error::DestinationExists(Occupied::SameWorkflow));
            }
        };
        if let Some(parent) = destination.parent() {
            // The bundle is whole and in place, whether or not the disk supports this.
            let _ = File::open(parent).and_then(|dir| dir.sync_all());
        }
        Ok(leftover)
    }

    fn move_to(self, destination: &Path) -> Result<()> {
        // Moving a folder replaces an empty one that is in the way, so the name is claimed
        // first: this fails if anything at all is there by now.
        fs::create_dir(destination).map_err(|error| match error.kind() {
            io::ErrorKind::AlreadyExists => Error::DestinationExists(Occupied::Unrelated),
            _ => Error::Write(error),
        })?;
        if let Err(error) = fs::rename(self.dir.path(), destination) {
            // Only if it is still empty.
            let _ = fs::remove_dir(destination);
            return Err(error.into());
        }
        // It is somewhere else now, so there is nothing left to remove.
        let _ = self.dir.keep();
        Ok(())
    }

    /// Swaps the two folders, so that at every moment one whole bundle is in place, and then
    /// removes the old one.
    fn replace(self, destination: &Path, workflow: SessionId) -> Result<Option<PathBuf>> {
        swap(self.dir.path(), destination)?;
        // Something else could have been put there at the last moment, and must not be removed.
        let replaced = inspect(self.dir.path(), workflow);
        if !matches!(replaced, Ok(Destination::SameWorkflow)) {
            if swap(self.dir.path(), destination).is_err() {
                let path = self.dir.keep();
                let place = format!("what was there before is now at {}", path.display());
                return Err(Error::Write(io::Error::other(place)));
            }
            return Err(Error::DestinationExists(Occupied::Unrelated));
        }
        let path = self.dir.path().to_owned();
        Ok(self.dir.close().is_err().then_some(path))
    }
}

fn swap(a: &Path, b: &Path) -> Result<()> {
    renameat_with(CWD, a, CWD, b, RenameFlags::EXCHANGE).map_err(|error| match error {
        // Moving the old bundle away first would leave nothing in place after a crash.
        Errno::NOTSUP | Errno::OPNOTSUPP | Errno::INVAL => Error::CannotReplace,
        error => Error::Write(error.into()),
    })
}
