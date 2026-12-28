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
//! The JSON follows the schemas in `schemas/bundle`. Only the export time in the manifest differs
//! between two exports of the same revision by the same version of Demonstral.
//!
//! Must not depend on GPUI or macOS capture code (enforced by `demonstral-boundaries`).
#![forbid(unsafe_code)]

mod build;
mod contract;
mod markdown;
mod publish;

use std::{fmt, io, path::Path, time::SystemTime};

use demonstral_model::{EventId, Requirement, StepId};
use demonstral_storage::{SessionId, SessionStore};

use publish::Staging;

/// Why nothing was exported. Whatever was at the destination is unchanged.
///
/// Messages never include captured or authored text, so they are safe to log.
#[derive(Debug)]
pub enum Error {
    /// The review is not complete.
    Remaining(Vec<Requirement>),
    /// Something with this name is there already.
    DestinationExists,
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
            Self::DestinationExists => f.write_str(
                "There is already something with this name, and it was left unchanged. Choose \
                 another name or folder.",
            ),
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

/// Writes the saved state of a session as a bundle to a new folder, and then marks the session as
/// completed. The folder appears only once it is whole.
///
/// The inner result says whether the session could be marked: the bundle is there either way.
///
/// Reads and writes many files, so call it away from the UI thread.
pub fn export(
    store: &SessionStore,
    id: SessionId,
    destination: &Path,
    exported_at: SystemTime,
) -> Result<demonstral_storage::Result<()>> {
    let session = store.open(id).map_err(Error::Session)?;
    let remaining = session.workflow.remaining();
    if !remaining.is_empty() {
        return Err(Error::Remaining(remaining));
    }
    let mut staging = Staging::new(destination)?;
    build::write(store, &session, exported_at, &mut staging)?;
    staging.publish(destination)?;
    Ok(store.mark_exported(id, &session.workflow))
}

/// The guide as an export of the saved state would write it. The review need not be complete.
/// Writes nothing, and fails where an export would, for example because of an unreadable image.
///
/// Reads every image, so call it away from the UI thread.
pub fn preview(store: &SessionStore, id: SessionId) -> Result<String> {
    let session = store.open(id).map_err(Error::Session)?;
    build::write(
        store,
        &session,
        SystemTime::UNIX_EPOCH,
        &mut Staging::none(),
    )
}

#[cfg(test)]
mod tests;
