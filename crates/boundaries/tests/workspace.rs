//! Applies the boundary rules to this workspace.

use std::{fs, path::Path, process::Command};

use demonstral_boundaries::{CORE_CRATES, violations};

fn metadata() -> serde_json::Value {
    let output = Command::new(env!("CARGO"))
        .args(["metadata", "--format-version", "1", "--locked"])
        // The only supported target; without this, cargo downloads crates for all of them.
        .args(["--filter-platform", "aarch64-apple-darwin"])
        .current_dir(env!("CARGO_MANIFEST_DIR"))
        .output()
        .expect("cargo runs");
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    serde_json::from_slice(&output.stdout).expect("cargo metadata prints JSON")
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
