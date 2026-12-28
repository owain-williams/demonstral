//! Platform adapter: the only crate allowed to contain macOS capture code.
//!
//! No capture is implemented yet. The adapter says so explicitly, so that the app
//! never implies otherwise.

/// Whether this build can record.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CaptureSupport {
    /// This build contains no capture code.
    NotImplemented,
}

pub fn capture_support() -> CaptureSupport {
    CaptureSupport::NotImplemented
}
