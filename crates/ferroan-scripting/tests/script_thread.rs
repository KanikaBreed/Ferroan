// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: GPL-3.0-or-later

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::fs;
use std::path::Path;

use ferroan_scripting::{ScriptThread, THREAD_NAME};

#[test]
fn script_thread_starts_and_joins() {
    let mut thread = ScriptThread::start().unwrap();
    assert_eq!(thread.name(), THREAD_NAME);
    assert!(!thread.finished());
    thread.stop().unwrap();
    assert!(thread.finished());
    thread.stop().unwrap();
}

#[test]
fn crate_is_a_member_and_links_nothing() {
    let manifest = Path::new(env!("CARGO_MANIFEST_DIR"));
    assert!(!manifest.join("build.rs").exists());
    let own = fs::read_to_string(manifest.join("Cargo.toml")).unwrap();
    let own_lower = own.to_ascii_lowercase();
    assert!(!own_lower.contains("slua"));
    assert!(!own_lower.contains("lua"));
    assert!(!own.contains("cc "));
    assert!(!own.contains("cc="));

    let workspace = manifest.join("../../Cargo.toml");
    let workspace_text = fs::read_to_string(&workspace).unwrap();
    assert!(workspace_text.contains("unsafe_code = \"forbid\""));
    assert!(workspace_text.contains("\"crates/ferroan-scripting\""));

    // Cargo resolves target-specific, renamed, workspace and table-form
    // declarations before reporting the dependency's package name and kind.
    let metadata = std::process::Command::new(env!("CARGO"))
        .args(["metadata", "--no-deps", "--locked", "--format-version", "1"])
        .current_dir(manifest)
        .output()
        .unwrap();
    assert!(
        metadata.status.success(),
        "{}",
        String::from_utf8_lossy(&metadata.stderr)
    );
    let metadata: serde_json::Value = serde_json::from_slice(&metadata.stdout).unwrap();
    for package in metadata["packages"].as_array().unwrap() {
        if package["name"] == "ferroan-scene" {
            continue;
        }
        for dep in package["dependencies"].as_array().unwrap() {
            assert!(
                dep["name"] != "ferroan-scripting" || dep["kind"] == "dev",
                "{} has a production dependency on ferroan-scripting",
                package["name"]
            );
        }
    }
}
