//! The last line of a text-only export, by which Demonstral recognises it later. There is no
//! manifest to do that, and text that looks like an export can be part of somebody's own notes.

use demonstral_storage::SessionId;

use crate::{
    files::sha256,
    markdown::{Section, join},
};

const START: &str = "<!-- demonstral-text-export 1.0 workflow=";
const HASH: &str = " sha256=";
const END: &str = " -->\n";

/// Adds that line to the last part.
pub fn seal(mut parts: Vec<Section>, workflow: SessionId) -> Vec<Section> {
    if let Some(last) = parts.last_mut() {
        last.markdown.push('\n');
    }
    let hash = sha256(join(&parts).as_bytes());
    if let Some(last) = parts.last_mut() {
        let line = format!("{START}{workflow}{HASH}{hash}{END}");
        last.markdown.push_str(&line);
    }
    parts
}

/// The workflow that a file is an export of, and whether it is still as it was exported. `None`
/// if it is not an export.
pub fn identify(file: &[u8]) -> Option<(String, bool)> {
    let text = std::str::from_utf8(file).ok()?;
    let start = text.trim_end_matches('\n').rfind('\n')? + 1;
    let (before, line) = text.split_at(start);
    let (workflow, hash) = line
        .strip_prefix(START)?
        .strip_suffix(END)?
        .split_once(HASH)?;
    Some((workflow.into(), sha256(before.as_bytes()) == hash))
}
