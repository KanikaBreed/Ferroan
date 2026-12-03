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
fn crate_is_a_member_and_does_not_vendor_the_engine() {
    let manifest = Path::new(env!("CARGO_MANIFEST_DIR"));
    assert!(manifest.join("build.rs").is_file());
    let own = fs::read_to_string(manifest.join("Cargo.toml")).unwrap();
    let own_lower = own.to_ascii_lowercase();
    assert!(!own_lower.contains("slua"));
    assert!(!own_lower.contains("lua"));
    assert!(!own.contains("cc "));
    assert!(!own.contains("cc="));
    assert!(own.contains("unsafe_code = \"deny\""));

    let workspace = manifest.join("../../Cargo.toml");
    let workspace_text = fs::read_to_string(&workspace).unwrap();
    assert!(workspace_text.contains("unsafe_code = \"forbid\""));
    assert!(workspace_text.contains("\"crates/ferroan-scripting\""));

    let root = manifest.join("../..");
    let mut found = Vec::new();
    collect_cargo(&root, &mut found);
    let own_cargo = manifest.join("Cargo.toml");
    let link_cargo = root.join("tools/script-link/Cargo.toml");
    // The client library does not link the engine. Its tests do, so an object
    // say can run the default script and compare the circuit datagram.
    let client_cargo = root.join("crates/ferroan-client/Cargo.toml");
    let link_text = fs::read_to_string(&link_cargo).unwrap();
    assert!(
        link_text.contains("ferroan-scripting"),
        "tools/script-link must depend on ferroan-scripting"
    );
    for path in found {
        if same_file(&path, &own_cargo)
            || same_file(&path, &workspace)
            || same_file(&path, &link_cargo)
        {
            continue;
        }
        let text = fs::read_to_string(&path).unwrap();
        if same_file(&path, &client_cargo) {
            assert!(
                client_links_scripting_only_for_tests(&text),
                "ferroan-client may name ferroan-scripting only as a dev-dependency"
            );
            continue;
        }
        for line in text.lines() {
            let trimmed = line.trim();
            if trimmed.starts_with('#') {
                continue;
            }
            assert!(
                !trimmed.contains("ferroan-scripting"),
                "{} depends on ferroan-scripting",
                path.display()
            );
        }
    }
}

/// `ferroan-client`'s library target must not name the engine. The test
/// target may, and it must, so the object-say check can run the default script.
fn client_links_scripting_only_for_tests(text: &str) -> bool {
    let mut section = String::new();
    let mut saw = false;
    for line in text.lines() {
        let trimmed = line.trim();
        if trimmed.starts_with('#') {
            continue;
        }
        if trimmed.starts_with('[') && trimmed.ends_with(']') && trimmed.len() >= 2 {
            section = trimmed[1..trimmed.len() - 1].to_owned();
            continue;
        }
        if trimmed.contains("ferroan-scripting") {
            if section != "dev-dependencies" {
                return false;
            }
            saw = true;
        }
    }
    saw
}

fn same_file(left: &Path, right: &Path) -> bool {
    match (fs::canonicalize(left), fs::canonicalize(right)) {
        (Ok(left), Ok(right)) => left == right,
        _ => false,
    }
}

fn collect_cargo(dir: &Path, out: &mut Vec<std::path::PathBuf>) {
    let entries = fs::read_dir(dir).unwrap();
    for entry in entries {
        let entry = entry.unwrap();
        let name = entry.file_name();
        if name == ".git" || name == "target" || name == ".scratch" {
            continue;
        }
        let path = entry.path();
        if name == "Cargo.toml" {
            out.push(path);
            continue;
        }
        if path.is_dir() {
            collect_cargo(&path, out);
        }
    }
}
