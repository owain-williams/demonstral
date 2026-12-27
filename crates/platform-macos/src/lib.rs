//! macOS platform adapter. All macOS permission, input, screenshot and
//! accessibility code belongs here and nowhere else.
//!
//! No capture is implemented yet: this crate observes no input and reads no
//! window content.

/// Whether this build can record.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CaptureSupport {
    NotImplemented,
}

pub fn capture_support() -> CaptureSupport {
    CaptureSupport::NotImplemented
}
