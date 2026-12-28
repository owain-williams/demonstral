//! Puts an export together out of sight, and moves it into place only when it is whole.

use std::{
    collections::BTreeSet,
    fs::{self, File},
    io::{self, Write},
    path::{Path, PathBuf},
};

use demonstral_storage::SessionId;
use rustix::{
    fs::{CWD, RenameFlags, renameat_with},
    io::Errno,
};
use tempfile::TempDir;

use crate::{
    Error, Existing, Format, Result, archive,
    check::Problem,
    contract::FileEntry,
    destination::{Destination, Occupied, inspect, sidecar_of},
    files::sha256,
};

/// The bundle, which is always put together as a folder first.
const FOLDER: &str = "bundle";
/// The export, if it is a single file.
const FILE: &str = "file";

/// A hidden folder. Removed with everything in it that is not published.
pub struct Staging {
    dir: TempDir,
}

impl Staging {
    /// Next to the destination, because something can be moved in one step only within a disk.
    pub fn new(destination: &Path) -> Result<Self> {
        let parent = destination
            .parent()
            .ok_or_else(|| io::Error::from(io::ErrorKind::InvalidInput))?;
        let dir = tempfile::Builder::new()
            .prefix(".demonstral-export-")
            .tempdir_in(parent)?;
        let staging = Self { dir };
        fs::create_dir(staging.folder())?;
        fs::create_dir(staging.folder().join("screenshots"))?;
        Ok(staging)
    }

    pub fn folder(&self) -> PathBuf {
        self.dir.path().join(FOLDER)
    }

    fn file(&self) -> PathBuf {
        self.dir.path().join(FILE)
    }

    /// Where an export in this format is until it is published.
    fn product(&self, format: Format) -> PathBuf {
        match format {
            Format::Folder => self.folder(),
            Format::Zip | Format::Text => self.file(),
        }
    }

    /// The path is relative to the bundle.
    pub fn write(&self, path: &str, content: &[u8]) -> Result<()> {
        let mut file = File::create_new(self.folder().join(path))?;
        file.write_all(content)?;
        file.sync_all()?;
        Ok(())
    }

    /// Packs the bundle, once it is written and verified, and reads the result back.
    pub fn pack(
        &self,
        files: &[FileEntry],
        manifest: &[u8],
        is_cancelled: &dyn Fn() -> bool,
    ) -> Result<()> {
        let hash = sha256(manifest);
        let listed = files.iter().map(|file| (&*file.path, &*file.sha256));
        let mut entries: Vec<_> = listed.chain([("manifest.json", &*hash)]).collect();
        entries.sort_unstable();
        archive::write(&self.folder(), &entries, &self.file(), is_cancelled)?;
        archive::verify(&self.file(), &entries, is_cancelled)
    }

    /// Writes a text-only export, and reads it back.
    pub fn write_text(&self, text: &str) -> Result<()> {
        let mut file = File::create_new(self.file())?;
        file.write_all(text.as_bytes())?;
        file.sync_all()?;
        if fs::read(self.file())? != text.as_bytes() {
            return Err(Problem::new("The text-only file", "was not written correctly").into());
        }
        Ok(())
    }

    /// Reads everything back, and compares it with what should be there.
    pub fn verify(&self, files: &[FileEntry], manifest: &[u8]) -> Result<()> {
        let hash = sha256(manifest);
        let listed = files.iter().map(|file| (&*file.path, &*file.sha256));
        let mut expected = BTreeSet::from(["screenshots".to_owned()]);
        for (path, hash) in listed.chain([("manifest.json", &*hash)]) {
            let content = fs::read(self.folder().join(path));
            if !content.is_ok_and(|content| sha256(&content) == hash) {
                return Err(Problem::new(path, "was not written correctly").into());
            }
            expected.insert(path.into());
        }
        for folder in ["", "screenshots/"] {
            for entry in fs::read_dir(self.folder().join(folder))? {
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

    /// Moves the export into place in one step. Returns where the export that it replaced still
    /// is, if that could not be removed.
    pub fn publish(
        self,
        destination: &Path,
        workflow: SessionId,
        format: Format,
        existing: Existing,
    ) -> Result<Option<PathBuf>> {
        // It may no longer be what it was when the user decided.
        let leftover = match (inspect(destination, workflow, format)?, existing) {
            (Destination::Free, _) => {
                let product = self.product(format);
                match format {
                    Format::Folder => move_folder(&product, destination)?,
                    Format::Zip | Format::Text => move_file(&product, destination)?,
                }
                None
            }
            (Destination::SameWorkflow, Existing::Replace) => {
                self.replace(destination, workflow, format)?
            }
            (Destination::SameWorkflow, Existing::Keep) => {
                return Err(Error::DestinationExists(Occupied::SameWorkflow));
            }
        };
        if let Some(parent) = destination.parent() {
            // The export is whole and in place, whether or not the disk supports this.
            let _ = File::open(parent).and_then(|dir| dir.sync_all());
        }
        Ok(leftover)
    }

    /// Swaps the two, so that at every moment one whole export is in place, and then removes the
    /// old one.
    fn replace(
        self,
        destination: &Path,
        workflow: SessionId,
        format: Format,
    ) -> Result<Option<PathBuf>> {
        let product = self.product(format);
        swap(&product, destination)?;
        // Something else could have been put there at the last moment, and must not be removed.
        let replaced = inspect(&product, workflow, format);
        if !matches!(replaced, Ok(Destination::SameWorkflow)) {
            if swap(&product, destination).is_err() {
                let _ = self.dir.keep();
                let place = format!("what was there before is now at {}", product.display());
                return Err(Error::Write(io::Error::other(place)));
            }
            return Err(Error::DestinationExists(Occupied::Unrelated));
        }
        let path = self.dir.path().to_owned();
        Ok(self.dir.close().is_err().then_some(path))
    }
}

/// Fails if anything at all is there by now.
fn move_folder(from: &Path, destination: &Path) -> Result<()> {
    // Moving a folder replaces an empty one that is in the way, so the name is claimed first.
    fs::create_dir(destination).map_err(not_free)?;
    if let Err(error) = fs::rename(from, destination) {
        // Only if it is still empty.
        let _ = fs::remove_dir(destination);
        return Err(error.into());
    }
    Ok(())
}

/// Fails if anything at all is there by now.
fn move_file(from: &Path, destination: &Path) -> Result<()> {
    match renameat_with(CWD, from, CWD, destination, RenameFlags::NOREPLACE) {
        Ok(()) => return Ok(()),
        // Not every disk can do this. Then the name is claimed first.
        Err(Errno::NOTSUP | Errno::OPNOTSUPP | Errno::INVAL) => {}
        Err(error) => return Err(not_free(error.into())),
    }
    File::create_new(destination).map_err(not_free)?;
    if let Err(error) = fs::rename(from, destination) {
        if fs::symlink_metadata(destination).is_ok_and(|file| file.is_file() && file.len() == 0) {
            let _ = fs::remove_file(destination);
        }
        return Err(error.into());
    }
    Ok(())
}

fn not_free(error: io::Error) -> Error {
    match error.kind() {
        io::ErrorKind::AlreadyExists => Error::DestinationExists(Occupied::Unrelated),
        _ => Error::Write(error),
    }
}

fn swap(a: &Path, b: &Path) -> Result<()> {
    renameat_with(CWD, a, CWD, b, RenameFlags::EXCHANGE).map_err(|error| match error {
        // Moving the old export away first would leave nothing in place after a crash.
        Errno::NOTSUP | Errno::OPNOTSUPP | Errno::INVAL => Error::CannotReplace,
        error => Error::Write(error.into()),
    })
}
