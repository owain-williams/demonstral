//! What is at the place where a bundle is to go.

use std::{fmt, fs, io, path::Path};

use demonstral_model::StepId;
use demonstral_storage::SessionId;
use serde_json::Value;

use crate::{Error, Moment, Result, contract::FORMAT, screenshot_path};

/// A place that a bundle can go to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Destination {
    /// Nothing is there.
    Free,
    /// An earlier bundle of the same workflow and nothing else. It can be replaced once the user
    /// has agreed.
    SameWorkflow,
}

/// What is in the way.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Occupied {
    /// An earlier bundle of the same workflow, which the user has not agreed to replace.
    SameWorkflow,
    OtherWorkflow,
    /// The same workflow, together with something that does not come from Demonstral.
    OtherFiles,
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
            Self::Unrelated => "There is already something else with this name",
        })
    }
}

/// Looks at a destination without changing anything. It is an error if no bundle of this
/// workflow may go there.
pub fn inspect(path: &Path, workflow: SessionId) -> Result<Destination> {
    let metadata = match fs::symlink_metadata(path) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Destination::Free),
        metadata => metadata?,
    };
    let occupied = |by| Err(Error::DestinationExists(by));
    // Not through a link: what it leads to has another name.
    if !metadata.is_dir() {
        return occupied(Occupied::Unrelated);
    }
    let Some(manifest) = manifest(path) else {
        return occupied(Occupied::Unrelated);
    };
    if manifest["workflowId"] != *workflow.to_string() {
        return occupied(Occupied::OtherWorkflow);
    }
    if !has_only_ours(path)? {
        return occupied(Occupied::OtherFiles);
    }
    Ok(Destination::SameWorkflow)
}

/// `None` if this is not a bundle.
fn manifest(bundle: &Path) -> Option<Value> {
    let path = bundle.join("manifest.json");
    if !fs::symlink_metadata(&path).ok()?.is_file() {
        return None;
    }
    let manifest: Value = serde_json::from_slice(&fs::read(path).ok()?).ok()?;
    (manifest["format"] == FORMAT).then_some(manifest)
}

/// Whether everything in a bundle has a name that Demonstral gives. Goes by the names and not by
/// the manifest, which anyone can have changed.
fn has_only_ours(bundle: &Path) -> io::Result<bool> {
    const FILES: [&str; 4] = [
        "manifest.json",
        "workflow.json",
        "workflow.md",
        "events.jsonl",
    ];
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
