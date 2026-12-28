//! What is at the place where an export is to go.

use std::{
    fmt,
    fs::{self, File},
    io,
    path::Path,
};

use demonstral_model::StepId;
use demonstral_storage::SessionId;
use serde_json::Value;

use crate::{Error, Format, Moment, Result, archive, contract::FORMAT, screenshot_path, text_only};

/// A place that an export can go to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Destination {
    /// Nothing is there.
    Free,
    /// An earlier export of the same workflow in the same format and nothing else. It can be
    /// replaced once the user has agreed.
    SameWorkflow,
}

/// What is in the way.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Occupied {
    /// An earlier export of the same workflow, which the user has not agreed to replace.
    SameWorkflow,
    OtherWorkflow,
    /// The same workflow, together with something that does not come from Demonstral.
    OtherFiles,
    /// A text-only export of the same workflow in which something is different now.
    Edited,
    /// Any other file, folder or link.
    Unrelated,
}

impl fmt::Display for Occupied {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::SameWorkflow => "There is an earlier export of this demonstration with this name",
            Self::OtherWorkflow => "There is an export of another demonstration with this name",
            Self::OtherFiles => {
                "The earlier export with this name also holds files that Demonstral did not make"
            }
            Self::Edited => "The earlier export with this name has been edited",
            Self::Unrelated => "There is already something else with this name",
        })
    }
}

/// Looks at a destination without changing anything. It is an error if no export of this workflow
/// in this format may go there.
pub fn inspect(path: &Path, workflow: SessionId, format: Format) -> Result<Destination> {
    let metadata = match fs::symlink_metadata(path) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Destination::Free),
        metadata => metadata?,
    };
    // Not through a link: what it leads to has another name.
    let is_right_kind = match format {
        Format::Folder => metadata.is_dir(),
        Format::Zip | Format::Text => metadata.is_file(),
    };
    // Whose it is, and what is wrong with it if it is that of this workflow.
    let found = match format {
        _ if !is_right_kind => None,
        Format::Folder => match manifest(path) {
            Some(manifest) => {
                let extra = (!has_only_ours(path)?).then_some(Occupied::OtherFiles);
                Some((manifest["workflowId"].clone(), extra))
            }
            None => None,
        },
        Format::Zip => File::open(path).ok().and_then(archive::identify),
        Format::Text => fs::read(path).ok().and_then(|text| {
            let (workflow, is_unchanged) = text_only::identify(&text)?;
            Some((workflow.into(), (!is_unchanged).then_some(Occupied::Edited)))
        }),
    };
    let occupied = match found {
        None => Occupied::Unrelated,
        Some((id, _)) if id != *workflow.to_string() => Occupied::OtherWorkflow,
        Some((_, Some(problem))) => problem,
        Some((_, None)) => return Ok(Destination::SameWorkflow),
    };
    Err(Error::DestinationExists(occupied))
}

/// `None` if this is not a bundle.
fn manifest(bundle: &Path) -> Option<Value> {
    let path = bundle.join("manifest.json");
    if !fs::symlink_metadata(&path).ok()?.is_file() {
        return None;
    }
    parse_manifest(&fs::read(path).ok()?)
}

/// `None` if this is not the manifest of a bundle.
pub fn parse_manifest(content: &[u8]) -> Option<Value> {
    let manifest: Value = serde_json::from_slice(content).ok()?;
    (manifest["format"] == FORMAT).then_some(manifest)
}

const FILES: [&str; 4] = [
    "manifest.json",
    "workflow.json",
    "workflow.md",
    "events.jsonl",
];

/// Whether a bundle can have a file with this path.
pub fn is_our_path(path: &str) -> bool {
    match path.strip_prefix("screenshots/") {
        Some(name) => is_screenshot(name),
        None => FILES.contains(&path),
    }
}

/// Whether everything in a bundle has a name that Demonstral gives. Goes by the names and not by
/// the manifest, which anyone can have changed.
fn has_only_ours(bundle: &Path) -> io::Result<bool> {
    for (folder, is_ours) in [
        ("", (|name| FILES.contains(&name)) as fn(&str) -> bool),
        ("screenshots", is_screenshot),
    ] {
        let entries = match fs::read_dir(bundle.join(folder)) {
            Err(error) if error.kind() == io::ErrorKind::NotFound => continue,
            entries => entries?,
        };
        for entry in entries {
            let entry = entry?;
            let kind = entry.file_type()?;
            let name = entry.file_name();
            let is_ours = name.to_str().is_some_and(|name| {
                let is_known = |name: &str| match name {
                    "screenshots" => folder.is_empty(),
                    // Finder leaves this in folders that it has shown.
                    ".DS_Store" => true,
                    name => is_ours(name),
                };
                match sidecar_of(name) {
                    Some(name) => kind.is_file() && is_known(name),
                    None if name == "screenshots" => kind.is_dir() && is_known(name),
                    None => kind.is_file() && is_known(name),
                }
            });
            if !is_ours {
                return Ok(false);
            }
        }
    }
    Ok(true)
}

/// The name of the file or folder that this one belongs to, if it is one of those in which macOS
/// keeps extended attributes on disks that have no other place for them, such as exFAT.
pub fn sidecar_of(name: &str) -> Option<&str> {
    name.strip_prefix("._")
}

fn is_screenshot(name: &str) -> bool {
    [Moment::Before, Moment::After].into_iter().any(|moment| {
        let step = name.strip_suffix(&format!("-{}.png", moment.name()));
        step.and_then(|step| step.parse::<StepId>().ok())
            .is_some_and(|step| screenshot_path(step, moment) == format!("screenshots/{name}"))
    })
}
