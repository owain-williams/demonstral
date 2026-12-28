//! Shows a file or folder in Finder.

use std::path::Path;

use objc2_app_kit::NSWorkspace;
use objc2_foundation::{NSArray, NSURL};

/// Opens a Finder window with the file or folder selected. Returns whether that was possible:
/// Finder does not report whether it did so.
pub fn reveal(path: &Path) -> bool {
    let url = if path.is_dir() {
        NSURL::from_directory_path(path)
    } else {
        NSURL::from_file_path(path)
    };
    let Some(url) = url else {
        return false;
    };
    let urls = NSArray::from_retained_slice(&[url]);
    NSWorkspace::sharedWorkspace().activateFileViewerSelectingURLs(&urls);
    true
}
