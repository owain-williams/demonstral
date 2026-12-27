//! Storage: where and in what format sessions are kept on this Mac.
#![forbid(unsafe_code)]

use std::path::{Path, PathBuf};

use demonstral_model::SchemaVersion;

/// Session format written by this version of Demonstral.
pub const SESSION_SCHEMA: SchemaVersion = SchemaVersion::new(1, 0);

/// Folder holding every session, inside the given user's home folder.
pub fn sessions_dir(home: &Path) -> PathBuf {
    home.join("Library/Application Support/Demonstral/Sessions")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sessions_live_in_the_users_application_support_folder() {
        assert_eq!(
            sessions_dir(Path::new("/Users/example")),
            Path::new("/Users/example/Library/Application Support/Demonstral/Sessions")
        );
    }
}
