//! Storage errors, worded for the user.
//!
//! Messages never include captured or authored text, so they are safe to log.

use std::{fmt, io};

use demonstral_engine::{InvalidTransition, SessionState};

pub type Result<T> = std::result::Result<T, Error>;

#[derive(Debug)]
pub enum Error {
    /// Reading or writing failed. The text says what was being done.
    Io(&'static str, io::Error),
    /// The session's files do not make sense. Holds what is wrong.
    Damaged(String),
    /// The session was written by a newer version of Demonstral.
    NewerVersion {
        found: u32,
        supported: u32,
    },
    /// Another part of Demonstral, or another copy of it, is recording or changing this
    /// session.
    InUse,
    NameRequired,
    InvalidTransition(InvalidTransition),
    /// The change needs a running recording, or must wait until recording has ended.
    WrongTime(SessionState),
    /// What was exported is not what the session holds now.
    ChangedSinceExport,
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io(doing, error) => write!(f, "Could not {doing}: {error}."),
            Self::Damaged(detail) => write!(f, "Its files are damaged: {detail}."),
            Self::NewerVersion { found, supported } => write!(
                f,
                "It was saved by a newer version of Demonstral (format {found}; this version \
                 reads up to {supported}). Update Demonstral to open it."
            ),
            Self::InUse => f.write_str("It is being recorded or changed at the moment."),
            Self::NameRequired => f.write_str("Enter a name."),
            Self::InvalidTransition(error) => error.fmt(f),
            Self::WrongTime(state) => {
                write!(f, "This is not possible while the session is {state:?}.")
            }
            Self::ChangedSinceExport => f.write_str("It was changed while it was being exported."),
        }
    }
}

impl std::error::Error for Error {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Io(_, error) => Some(error),
            Self::InvalidTransition(error) => Some(error),
            _ => None,
        }
    }
}

impl From<InvalidTransition> for Error {
    fn from(error: InvalidTransition) -> Self {
        Self::InvalidTransition(error)
    }
}

/// Adds what was being done to an I/O error, as in "Could not *read the session*".
pub(crate) trait While<T> {
    fn doing(self, what: &'static str) -> Result<T>;
}

impl<T> While<T> for io::Result<T> {
    fn doing(self, what: &'static str) -> Result<T> {
        self.map_err(|error| Error::Io(what, error))
    }
}
