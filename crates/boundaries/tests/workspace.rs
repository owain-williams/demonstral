//! Applies the boundary rules to this workspace.

use std::{collections::HashMap, fs, path::Path, process::Command};

use demonstral_boundaries::{
    CORE_CRATES,
    network::{Package, REVIEWED, mentions, unreviewed},
    violations,
};

/// The only supported target; without it, cargo downloads crates for all of them.
const TARGET: &str = "aarch64-apple-darwin";

fn cargo(arguments: &[&str]) -> Vec<u8> {
    let output = Command::new(env!("CARGO"))
        .args(arguments)
        .current_dir(env!("CARGO_MANIFEST_DIR"))
        .output()
        .expect("cargo runs");
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    output.stdout
}

fn metadata() -> serde_json::Value {
    let arguments = ["metadata", "--format-version", "1", "--locked"];
    let platform = ["--filter-platform", TARGET];
    serde_json::from_slice(&cargo(&[&arguments[..], &platform].concat()))
        .expect("cargo metadata prints JSON")
}

/// Everything that is built into the app, with the features it has there. Unlike the metadata,
/// the tree leaves out what only tests turn on.
fn app_packages() -> Vec<Package> {
    let metadata = metadata();
    let folders: HashMap<_, _> = metadata["packages"]
        .as_array()
        .unwrap()
        .iter()
        .map(|package| {
            let text = |key: &str| package[key].as_str().unwrap().to_owned();
            let manifest = text("manifest_path");
            let folder = Path::new(&manifest).parent().unwrap().to_owned();
            ((text("name"), format!("v{}", text("version"))), folder)
        })
        .collect();
    let tree = ["tree", "--locked", "--package", "demonstral-app"];
    let shape = ["--edges", "normal", "--target", TARGET, "--prefix", "none"];
    let format = ["--no-dedupe", "--format", "{p}|{f}"];
    let tree = String::from_utf8(cargo(&[&tree[..], &shape, &format].concat())).unwrap();
    let mut lines: Vec<_> = tree.lines().collect();
    lines.sort_unstable();
    lines.dedup();
    lines
        .into_iter()
        .map(|line| {
            let (package, features) = line.split_once('|').unwrap();
            let mut words = package.split(' ').map(str::to_owned);
            let key = (words.next().unwrap(), words.next().unwrap());
            Package {
                features: features.split(',').map(str::to_owned).collect(),
                folder: folders[&key].clone(),
                name: key.0,
                version: key.1.trim_start_matches('v').to_owned(),
            }
        })
        .collect()
}

#[test]
fn nothing_that_could_reach_a_network_is_in_the_app_without_review() {
    let packages: Vec<_> = app_packages()
        .into_iter()
        .map(|package| {
            let mentions = mentions(&package).unwrap();
            (package, mentions)
        })
        .collect();
    assert!(packages.len() > 200, "found only {}", packages.len());
    // Our own crates are checked line by line in `crates/platform/tests/sources.rs`.
    let is_ours = |(package, _): &(Package, _)| package.name.starts_with("demonstral-");
    let others: Vec<_> = packages.into_iter().filter(|p| !is_ours(p)).collect();
    let found = unreviewed(&others, REVIEWED);
    assert!(
        found.is_empty(),
        "{}\n\nDemonstral makes no connections. See docs/local-only.md for how to review this.",
        found.join("\n")
    );
}

#[test]
fn core_crates_do_not_reach_gpui_or_capture_code() {
    let found = violations(&metadata());
    assert!(found.is_empty(), "{}", found.join("\n"));
}

/// Calling a macOS framework without a binding crate takes `unsafe`, so forbidding it
/// closes the gap the dependency graph cannot see.
#[test]
fn core_crates_forbid_unsafe_code() {
    for name in CORE_CRATES {
        let directory = name.trim_start_matches("demonstral-");
        let path = Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("../{directory}/src/lib.rs"));
        let source = fs::read_to_string(&path).expect("core crate has a lib.rs");
        assert!(
            source.lines().any(|line| line == "#![forbid(unsafe_code)]"),
            "{name} must forbid unsafe code"
        );
    }
}
