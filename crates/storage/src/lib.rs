//! Storage: durable local sessions, assets and recovery.
//!
//! Must not depend on GPUI or macOS capture code (enforced by `demonstral-boundaries`).
#![forbid(unsafe_code)]

use std::path::{Path, PathBuf};

/// Directory that holds every session, given the user's home directory.
/// This only names the location; it does not create it.
pub fn sessions_dir(home: &Path) -> PathBuf {
    home.join("Library/Application Support/Demonstral/Sessions")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sessions_live_in_application_support() {
        assert_eq!(
            sessions_dir(Path::new("/Users/example")),
            Path::new("/Users/example/Library/Application Support/Demonstral/Sessions")
        );
    }
}
