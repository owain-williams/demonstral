//! The bundle as a ZIP file. Nothing in it depends on when, where or from which files it was made.

use std::{
    fs::{self, File},
    io::{self, Read, Write},
    path::Path,
};

use serde_json::Value;
use zip::{
    CompressionMethod, DateTime, ZipArchive, ZipWriter, result::ZipError, write::SimpleFileOptions,
};

use crate::{
    Error, Result,
    check::Problem,
    destination::{Occupied, is_our_path, parse_manifest},
    files::sha256,
};

/// In every bundle, also without any screenshot.
const SCREENSHOTS: &str = "screenshots/";
/// Far more than any manifest needs. A ZIP file from elsewhere can claim any size.
const LARGEST_MANIFEST: u64 = 64 * 1024 * 1024;

/// Packs files, given by path and hash, from a folder in the order they are given.
pub fn write(
    folder: &Path,
    entries: &[(&str, &str)],
    to: &Path,
    is_cancelled: &dyn Fn() -> bool,
) -> Result<()> {
    let options = SimpleFileOptions::default()
        // The images are compressed already.
        .compression_method(CompressionMethod::Stored)
        // The earliest that the format knows.
        .last_modified_time(DateTime::default());
    let mut archive = ZipWriter::new(File::create_new(to)?);
    archive
        .add_directory(SCREENSHOTS, options.unix_permissions(0o755))
        .map_err(io::Error::from)?;
    for (path, _) in entries {
        may_go_on(is_cancelled)?;
        let content = fs::read(folder.join(path))?;
        archive
            .start_file(*path, options.unix_permissions(0o644))
            .map_err(io::Error::from)?;
        archive.write_all(&content)?;
    }
    archive.finish().map_err(io::Error::from)?.sync_all()?;
    Ok(())
}

/// Reads everything back, and compares it with what should be there.
pub fn verify(
    path: &Path,
    entries: &[(&str, &str)],
    is_cancelled: &dyn Fn() -> bool,
) -> Result<()> {
    let wrong = |_: ZipError| Problem::new("The ZIP file", "was not written correctly");
    let mut archive = ZipArchive::new(File::open(path)?).map_err(wrong)?;
    if archive.len() != entries.len() + 1 {
        return Err(Problem::new("The ZIP file", "was not written correctly").into());
    }
    for (path, hash) in entries {
        may_go_on(is_cancelled)?;
        let mut content = Vec::new();
        let mut entry = archive.by_name(path).map_err(wrong)?;
        let is_read = entry.read_to_end(&mut content).is_ok();
        if !is_read || sha256(&content) != *hash {
            return Err(Problem::new(*path, "was not written correctly").into());
        }
    }
    Ok(())
}

fn may_go_on(is_cancelled: &dyn Fn() -> bool) -> Result<()> {
    if is_cancelled() {
        return Err(Error::Cancelled);
    }
    Ok(())
}

/// The ID of the workflow that a ZIP file is an export of, and what speaks against replacing it.
/// `None` if it is not an export.
pub fn identify(file: File) -> Option<(Value, Option<Occupied>)> {
    let mut archive = ZipArchive::new(file).ok()?;
    let mut manifest = Vec::new();
    let entry = archive.by_name("manifest.json").ok()?;
    entry
        .take(LARGEST_MANIFEST)
        .read_to_end(&mut manifest)
        .ok()?;
    let manifest = parse_manifest(&manifest)?;
    let has_only_ours = archive.offset() == 0
        && archive.comment().is_empty()
        && archive
            .file_names()
            .all(|name| name.is_ok_and(|name| name == SCREENSHOTS || is_our_path(&name)));
    let extra = (!has_only_ours).then_some(Occupied::OtherFiles);
    Some((manifest["workflowId"].clone(), extra))
}
