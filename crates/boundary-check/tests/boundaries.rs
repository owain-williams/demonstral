use std::process::Command;

use boundary_check::{PORTABLE_CRATES, violations};
use serde_json::{Value, json};

#[test]
fn this_workspace_respects_its_boundaries() {
    let output = Command::new(env!("CARGO"))
        .args([
            "metadata",
            "--format-version=1",
            "--locked",
            "--all-features",
        ])
        .current_dir(env!("CARGO_MANIFEST_DIR"))
        .output()
        .expect("cargo metadata runs");
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let metadata = serde_json::from_slice(&output.stdout).expect("cargo metadata prints JSON");
    let found = violations(&metadata);
    assert!(found.is_empty(), "{}", found.join("\n"));
}

/// Metadata for a workspace of the portable crates plus `edges`.
fn metadata(edges: &[(&str, &str)]) -> Value {
    let mut names = PORTABLE_CRATES.to_vec();
    for (from, to) in edges {
        names.extend([*from, *to]);
    }
    names.sort();
    names.dedup();
    let nodes: Vec<Value> = names
        .iter()
        .map(|name| {
            let dependencies: Vec<&str> = edges
                .iter()
                .filter(|(from, _)| from == name)
                .map(|(_, to)| *to)
                .collect();
            json!({ "id": name, "dependencies": dependencies })
        })
        .collect();
    let packages: Vec<Value> = names
        .iter()
        .map(|name| json!({ "id": name, "name": name }))
        .collect();
    json!({
        "packages": packages,
        "resolve": { "nodes": nodes },
        "workspace_members": PORTABLE_CRATES,
    })
}

#[test]
fn harmless_dependencies_are_allowed() {
    let metadata = metadata(&[
        ("demonstral-engine", "demonstral-policy"),
        ("demonstral-storage", "serde"),
    ]);
    assert_eq!(violations(&metadata), Vec::<String>::new());
}

#[test]
fn every_portable_crate_is_checked_for_gpui_and_capture_code() {
    for portable in PORTABLE_CRATES {
        for forbidden in [
            "gpui",
            "gpui_platform",
            "parallax-gpui-util",
            "demonstral-platform-macos",
            "objc2-screen-capture-kit",
            "core-graphics",
        ] {
            assert_eq!(
                violations(&metadata(&[(portable, forbidden)])),
                [format!("forbidden dependency: {portable} -> {forbidden}")]
            );
        }
    }
}

#[test]
fn transitive_dependencies_are_reported_with_their_path() {
    let metadata = metadata(&[("demonstral-model", "helper"), ("helper", "gpui")]);
    assert_eq!(
        violations(&metadata),
        ["forbidden dependency: demonstral-model -> helper -> gpui"]
    );
}

#[test]
fn a_missing_portable_crate_is_a_violation() {
    let mut metadata = metadata(&[]);
    metadata["workspace_members"] = json!(PORTABLE_CRATES[1..]);
    assert_eq!(
        violations(&metadata),
        ["demonstral-engine is not a workspace member"]
    );
}
