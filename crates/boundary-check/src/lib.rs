//! Checks the crate boundaries: the portable crates must not reach GPUI, the
//! platform adapter or macOS capture bindings, directly or transitively.
#![forbid(unsafe_code)]

use std::collections::{HashMap, HashSet};

use serde_json::Value;

/// Crates that must build and test without GPUI or macOS capture code.
pub const PORTABLE_CRATES: [&str; 5] = [
    "demonstral-engine",
    "demonstral-exporter",
    "demonstral-model",
    "demonstral-policy",
    "demonstral-storage",
];

/// Bindings to the frameworks used for input, windows, screenshots and
/// accessibility. Matched as prefixes of the normalised package name.
const FORBIDDEN_PREFIXES: [&str; 14] = [
    "accessibility",
    "block2",
    "cidre",
    "cocoa",
    "core-graphics",
    "core-media",
    "core-video",
    "demonstral-platform",
    "gpui",
    "icrate",
    "metal",
    "objc",
    "scap",
    "screencapturekit",
];

fn is_forbidden(package: &str) -> bool {
    let package = package.replace('_', "-");
    // Forks republish GPUI under other prefixes, such as `parallax-gpui`.
    package.split('-').any(|word| word == "gpui")
        || FORBIDDEN_PREFIXES
            .iter()
            .any(|prefix| package.starts_with(prefix))
}

/// Returns one message per violation in the output of `cargo metadata`.
///
/// Normal, build and development dependencies on every platform all count. A
/// missing portable crate is a violation, so renaming one cannot disable its check.
pub fn violations(metadata: &Value) -> Vec<String> {
    let names: HashMap<&str, &str> = array(&metadata["packages"])
        .map(|package| (string(&package["id"]), string(&package["name"])))
        .collect();
    let dependencies: HashMap<&str, Vec<&str>> = array(&metadata["resolve"]["nodes"])
        .map(|node| {
            let ids = array(&node["dependencies"]).map(string).collect();
            (string(&node["id"]), ids)
        })
        .collect();
    let members: Vec<&str> = array(&metadata["workspace_members"]).map(string).collect();

    let mut violations = Vec::new();
    for portable in PORTABLE_CRATES {
        let Some(root) = members.iter().copied().find(|id| names[id] == portable) else {
            violations.push(format!("{portable} is not a workspace member"));
            continue;
        };
        let mut seen = HashSet::from([root]);
        let mut pending = vec![vec![root]];
        while let Some(path) = pending.pop() {
            for &dependency in &dependencies[path[path.len() - 1]] {
                if !seen.insert(dependency) {
                    continue;
                }
                let mut path = path.clone();
                path.push(dependency);
                if is_forbidden(names[dependency]) {
                    let chain: Vec<&str> = path.iter().map(|id| names[id]).collect();
                    violations.push(format!("forbidden dependency: {}", chain.join(" -> ")));
                } else {
                    pending.push(path);
                }
            }
        }
    }
    violations
}

fn array(value: &Value) -> impl Iterator<Item = &Value> {
    value
        .as_array()
        .expect("cargo metadata: expected an array")
        .iter()
}

fn string(value: &Value) -> &str {
    value.as_str().expect("cargo metadata: expected a string")
}
