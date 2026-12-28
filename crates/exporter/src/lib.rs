//! Exporter: turns a reviewed workflow into a deterministic, portable bundle.
//!
//! ```text
//! <folder the user chose>/
//! ├── manifest.json   what is in the bundle, with hashes, and how it was recorded
//! ├── workflow.json   the reviewed steps
//! ├── workflow.md     the same for people and models
//! ├── events.jsonl    the recorded events of these steps
//! └── screenshots/    named by step
//! ```
//!
//! A ZIP export is the same in one file. A text-only export is a single Markdown file, which names
//! the screenshots it leaves out. The same review and the same checks come before each of them.
//!
//! The JSON follows the schemas in `schemas/bundle`. Only the export time in the manifest differs
//! between two exports of the same revision by the same version of Demonstral.
//!
//! Must not depend on GPUI or macOS capture code (enforced by `demonstral-boundaries`).
#![forbid(unsafe_code)]

mod archive;
mod build;
mod check;
mod contract;
mod destination;
mod draw;
mod files;
mod markdown;
mod publish;
mod text_only;

use std::{
    fmt, io,
    path::{Path, PathBuf},
    time::SystemTime,
};

use demonstral_model::{Annotations, EventId, Requirement, StepId};
use demonstral_storage::{Asset, Pixels, Session, SessionId, SessionStore};

use build::Built;
use check::Contents;
use contract::FileEntry;
use files::{Files, sha256};
use publish::Staging;

pub use check::Problem;
pub use contract::Counts;
pub use destination::{Destination, Occupied, inspect};
pub use draw::{annotate, label_area, label_fits, unknown_letters, visible_area};
pub use markdown::Section;

/// What an export consists of.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Format {
    /// The bundle.
    Folder,
    /// The bundle, packed into one file.
    Zip,
    /// One Markdown file without images.
    Text,
}

impl Format {
    pub const ALL: [Self; 3] = [Self::Folder, Self::Zip, Self::Text];

    /// What the name of the file ends with, if it is one.
    pub fn extension(self) -> Option<&'static str> {
        match self {
            Self::Folder => None,
            Self::Zip => Some("zip"),
            Self::Text => Some("md"),
        }
    }
}

/// Why nothing was exported. Whatever was at the destination is unchanged.
///
/// Messages never include captured or authored text, so they are safe to log.
#[derive(Debug)]
pub enum Error {
    /// The review is not complete.
    Remaining(Vec<Requirement>),
    /// Something with this name is there already.
    DestinationExists(Occupied),
    /// The disk cannot put the new bundle in the place of the old one in a single step.
    CannotReplace,
    /// Asked for by the user.
    Cancelled,
    /// This is not what the user was shown.
    ChangedSincePreview,
    /// The result would not be a valid bundle.
    Invalid(Problem),
    /// The session could not be read.
    Session(demonstral_storage::Error),
    /// A screenshot is listed as evidence but could not be read.
    Image(StepId, Moment, demonstral_storage::Error),
    /// A step refers to an event that was not recorded.
    MissingEvent(StepId, EventId),
    /// The bundle could not be written.
    Write(io::Error),
}

pub type Result<T> = std::result::Result<T, Error>;

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Remaining(_) => f.write_str("The review is not complete."),
            Self::DestinationExists(occupied) => write!(
                f,
                "{occupied}. It was left unchanged. Choose another name or folder."
            ),
            Self::CannotReplace => f.write_str(
                "This disk cannot replace an export in one step, so the earlier export was left \
                 unchanged. Choose another name or folder.",
            ),
            Self::Cancelled => f.write_str("The export was cancelled."),
            Self::ChangedSincePreview => {
                f.write_str("What would be exported is no longer what the preview showed.")
            }
            Self::Invalid(problem) => write!(f, "The bundle would not be valid: {problem}."),
            Self::Session(error) => error.fmt(f),
            Self::Image(step, moment, error) => write!(
                f,
                "The image from {} {step} cannot be exported. {error} Exclude or delete the step \
                 to export the others.",
                moment.name()
            ),
            Self::MissingEvent(step, event) => write!(
                f,
                "{step} refers to {event}, which was not recorded. Exclude or delete the step to \
                 export the others."
            ),
            Self::Write(error) => write!(f, "Could not write the bundle: {error}."),
        }
    }
}

impl std::error::Error for Error {}

impl From<io::Error> for Error {
    fn from(error: io::Error) -> Self {
        Self::Write(error)
    }
}

/// Which side of an interaction a screenshot shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Moment {
    Before,
    After,
}

impl Moment {
    fn name(self) -> &'static str {
        match self {
            Self::Before => "before",
            Self::After => "after",
        }
    }
}

/// Path of a step's screenshot, relative to the bundle root.
pub fn screenshot_path(step: StepId, moment: Moment) -> String {
    format!("screenshots/{step}-{}.png", moment.name())
}

/// An image as it will be in the bundle.
#[derive(Clone, Debug)]
pub struct PreviewImage {
    /// Relative to the bundle root.
    pub path: String,
    pub width: u32,
    pub height: u32,
    source: Source,
    sha256: String,
}

/// What an image of a bundle is made from.
#[derive(Clone, Debug)]
struct Source {
    asset: Asset,
    annotations: Annotations,
    /// Pixels per point.
    scale: f64,
}

impl Source {
    /// The captured image, and the one for the bundle, which has the annotations and nothing
    /// outside the crop.
    fn read(
        &self,
        store: &SessionStore,
        session: SessionId,
    ) -> demonstral_storage::Result<((u32, u32), Pixels)> {
        let captured = store.read_pixels(session, &self.asset)?;
        let size = (captured.width, captured.height);
        let image = annotate(captured, &self.annotations, self.scale, false).ok_or_else(|| {
            let problem = format!("The crop of {} is outside the image", self.asset.id);
            demonstral_storage::Error::Damaged(problem)
        })?;
        Ok((size, image))
    }
}

/// What to do if an earlier export of the same workflow is at the destination.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Existing {
    Keep,
    /// Only after the user has agreed to it.
    Replace,
}

/// What became of an export that succeeded. It is there whatever this says.
#[derive(Debug)]
pub struct Exported {
    /// Whether the session could be marked as completed.
    pub marked: demonstral_storage::Result<()>,
    /// Where the replaced export still is, if it could not be removed.
    pub leftover: Option<PathBuf>,
}

/// Exactly what an export of the saved state of a session will write, checked but not written.
/// It is the only way to export.
#[derive(Debug)]
pub struct Preview {
    id: SessionId,
    revision: u32,
    counts: Counts,
    guide: Vec<Section>,
    text: Vec<Section>,
    images: Vec<PreviewImage>,
    files: Vec<FileEntry>,
}

impl Preview {
    /// Everything has to be done but the final confirmation, because this is what the user has to
    /// see for that.
    ///
    /// Reads many files, so call it away from the UI thread. `is_cancelled` is asked often.
    pub fn new(
        store: &SessionStore,
        id: SessionId,
        is_cancelled: &dyn Fn() -> bool,
    ) -> Result<Self> {
        let session = store.open(id).map_err(Error::Session)?;
        let remaining = session.workflow.remaining();
        if remaining.iter().any(|r| *r != Requirement::Confirmation) {
            return Err(Error::Remaining(remaining));
        }
        let built = Self::build(store, &session, is_cancelled)?;
        Contents::read(&built)?.check()?;
        Ok(Self::of(built))
    }

    /// The same before the review is complete. Fails where an export would because something
    /// cannot be read, but is not checked otherwise: what is still to be done can make it invalid.
    pub fn draft(
        store: &SessionStore,
        id: SessionId,
        is_cancelled: &dyn Fn() -> bool,
    ) -> Result<Self> {
        let session = store.open(id).map_err(Error::Session)?;
        Ok(Self::of(Self::build(store, &session, is_cancelled)?))
    }

    fn build(
        store: &SessionStore,
        session: &Session,
        is_cancelled: &dyn Fn() -> bool,
    ) -> Result<Built> {
        let files = Files::new(None, is_cancelled);
        build::write(store, session, SystemTime::UNIX_EPOCH, files)
    }

    fn of(built: Built) -> Self {
        let Built {
            workflow_id,
            revision,
            counts,
            guide,
            text,
            images,
            files,
            ..
        } = built;
        Self {
            id: workflow_id,
            revision,
            counts,
            guide,
            text,
            images,
            files,
        }
    }

    pub fn revision(&self) -> u32 {
        self.revision
    }

    pub fn counts(&self) -> Counts {
        self.counts
    }

    /// The Markdown file of an export in this format, in parts. Their number is always the same.
    pub fn guide(&self, format: Format) -> &[Section] {
        match format {
            Format::Folder | Format::Zip => &self.guide,
            Format::Text => &self.text,
        }
    }

    /// The image that a line of the guide shows, if it shows one.
    pub fn image_in(&self, line: &str) -> Option<&PreviewImage> {
        let path = markdown::image_path(line)?;
        self.images.iter().find(|image| image.path == path)
    }

    /// Reads an image as the PNG file that will be in the bundle.
    pub fn read_image(
        &self,
        store: &SessionStore,
        image: &PreviewImage,
    ) -> demonstral_storage::Result<Vec<u8>> {
        let (_, pixels) = image.source.read(store, self.id)?;
        let encoded = pixels.encode();
        let png =
            encoded.map_err(|error| demonstral_storage::Error::Io("prepare the image", error))?;
        if sha256(&png) != image.sha256 {
            let problem = format!("{} has changed", image.source.asset.id);
            return Err(demonstral_storage::Error::Damaged(problem));
        }
        Ok(png)
    }

    /// Writes this to a folder or file, which appears there only once it is whole and checked, and
    /// then marks the session as completed. On any error, and if it is cancelled, whatever was at
    /// the destination is unchanged and nothing else is left.
    ///
    /// Reads and writes many files, so call it away from the UI thread. `is_cancelled` is asked
    /// often, for the last time right before the export is moved into place.
    pub fn export(
        &self,
        store: &SessionStore,
        destination: &Path,
        format: Format,
        existing: Existing,
        exported_at: SystemTime,
        is_cancelled: &dyn Fn() -> bool,
    ) -> Result<Exported> {
        let session = store.open(self.id).map_err(Error::Session)?;
        let remaining = session.workflow.remaining();
        if !remaining.is_empty() {
            return Err(Error::Remaining(remaining));
        }
        let found = inspect(destination, self.id, format)?;
        if (found, existing) == (Destination::SameWorkflow, Existing::Keep) {
            return Err(Error::DestinationExists(Occupied::SameWorkflow));
        }
        let staging = Staging::new(destination)?;
        // A text-only export is checked against the whole bundle too, but that is not written.
        let bundle = (format != Format::Text).then_some(&staging);
        let files = Files::new(bundle, is_cancelled);
        let built = build::write(store, &session, exported_at, files)?;
        if built.files != self.files || built.text != self.text {
            return Err(Error::ChangedSincePreview);
        }
        let contents = Contents::read(&built)?;
        contents.check()?;
        if bundle.is_some() {
            staging.verify(&built.files, &built.manifest)?;
        }
        match format {
            Format::Folder => {}
            Format::Zip => staging.pack(&built.files, &built.manifest, is_cancelled)?,
            Format::Text => staging.write_text(&contents.text)?,
        }
        if is_cancelled() {
            return Err(Error::Cancelled);
        }
        let leftover = staging.publish(destination, self.id, format, existing)?;
        Ok(Exported {
            marked: store.mark_exported(self.id, &session.workflow),
            leftover,
        })
    }
}

#[cfg(test)]
mod tests;
