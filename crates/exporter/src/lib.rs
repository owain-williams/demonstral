//! Exporter: publishes reviewed workflows as self-contained bundles.
#![forbid(unsafe_code)]

use std::path::{Component, Path};

use demonstral_model::SchemaVersion;

/// Bundle format written by this version of Demonstral.
pub const BUNDLE_SCHEMA: SchemaVersion = SchemaVersion::new(1, 0);

/// Whether a path may appear in a bundle: relative, and unable to leave it.
pub fn is_safe_bundle_path(path: &str) -> bool {
    !path.is_empty()
        && !path.contains('\\')
        && Path::new(path)
            .components()
            .all(|part| matches!(part, Component::Normal(_)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bundle_paths_stay_inside_the_bundle() {
        assert!(is_safe_bundle_path("workflow.json"));
        assert!(is_safe_bundle_path("screenshots/step-001-before.png"));
        for unsafe_path in [
            "",
            "/etc/passwd",
            "../secret.png",
            "screenshots/../../secret.png",
            "./workflow.json",
            "screenshots\\..\\secret.png",
        ] {
            assert!(!is_safe_bundle_path(unsafe_path), "{unsafe_path:?}");
        }
    }
}
