//! Checks that the platform-independent crates stay that way, and that nothing in the app can
//! reach a network without having been reviewed.
//!
//! Works on what cargo resolves, so indirect dependencies are caught too.
#![forbid(unsafe_code)]

pub mod network;

use std::collections::{BTreeSet, HashMap};

use serde_json::Value;

/// Crates that must not reach GPUI or macOS capture code.
pub const CORE_CRATES: [&str; 5] = [
    "demonstral-engine",
    "demonstral-model",
    "demonstral-storage",
    "demonstral-policy",
    "demonstral-exporter",
];

/// Name prefixes of packages that core crates must not reach: our own UI and
/// platform crates, GPUI, and the bindings through which macOS input, screen and
/// accessibility APIs are called.
const FORBIDDEN_PREFIXES: [&str; 13] = [
    "demonstral-app",
    "demonstral-platform",
    "gpui",
    "accessibility",
    "ax-",
    "cidre",
    "cocoa",
    "core-graphics",
    "core-media",
    "core-video",
    "icrate",
    "objc",
    "screencapturekit",
];

/// Describes every forbidden dependency reachable from a core crate through normal,
/// build or dev dependencies. Empty means the boundaries hold.
///
/// Panics if a core crate is missing, so that renaming one cannot disable the check.
pub fn violations(metadata: &Value) -> Vec<String> {
    let names: HashMap<&str, &str> = array(&metadata["packages"])
        .iter()
        .map(|package| (string(&package["id"]), string(&package["name"])))
        .collect();
    let dependencies: HashMap<&str, Vec<&str>> = array(&metadata["resolve"]["nodes"])
        .iter()
        .map(|node| {
            let ids = array(&node["dependencies"]).iter().map(string).collect();
            (string(&node["id"]), ids)
        })
        .collect();

    let mut found = Vec::new();
    for core in CORE_CRATES {
        let root = names
            .iter()
            .find_map(|(id, name)| (*name == core).then_some(*id))
            .unwrap_or_else(|| panic!("{core} is not in the workspace"));
        let mut seen = BTreeSet::from([root]);
        let mut pending = vec![root];
        while let Some(id) = pending.pop() {
            for &dependency in &dependencies[id] {
                if !seen.insert(dependency) {
                    continue;
                }
                let name = names[dependency];
                if FORBIDDEN_PREFIXES.iter().any(|p| name.starts_with(p)) {
                    found.push(format!("{core} reaches {name} (via {})", names[id]));
                }
                pending.push(dependency);
            }
        }
    }
    found.sort();
    found
}

fn array(value: &Value) -> &Vec<Value> {
    value.as_array().expect("cargo metadata has this array")
}

fn string(value: &Value) -> &str {
    value.as_str().expect("cargo metadata has this string")
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    /// A workspace of the core crates in which `engine` depends on `helper`, and
    /// `helper` depends on `leaf`.
    fn workspace(leaf: &str) -> Value {
        let mut names = CORE_CRATES.to_vec();
        names.extend(["helper", leaf]);
        let packages: Vec<_> = names
            .iter()
            .map(|name| json!({"id": name, "name": name}))
            .collect();
        let nodes: Vec<_> = names
            .iter()
            .map(|name| {
                let dependencies = match *name {
                    "demonstral-engine" => vec!["helper"],
                    "helper" => vec![leaf],
                    _ => vec![],
                };
                json!({"id": name, "dependencies": dependencies})
            })
            .collect();
        json!({"packages": packages, "resolve": {"nodes": nodes}})
    }

    #[test]
    fn allows_ordinary_dependencies() {
        assert!(violations(&workspace("serde")).is_empty());
    }

    #[test]
    fn reports_indirect_ui_and_capture_dependencies() {
        for leaf in ["gpui", "demonstral-platform", "objc2-screen-capture-kit"] {
            assert_eq!(
                violations(&workspace(leaf)),
                [format!("demonstral-engine reaches {leaf} (via helper)")]
            );
        }
    }
}
