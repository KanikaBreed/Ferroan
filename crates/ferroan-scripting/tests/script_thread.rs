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

    let root = manifest.join("../..");
    let mut found = Vec::new();
    collect_cargo(&root, &mut found);
    let own_cargo = manifest.join("Cargo.toml");
    for path in found {
        if same_file(&path, &own_cargo) || same_file(&path, &workspace) {
            continue;
        }
        // The scene crate copies the region clock onto the script thread.
        if same_file(&path, &root.join("crates/ferroan-scene/Cargo.toml")) {
            continue;
        }
        let text = fs::read_to_string(&path).unwrap();
        // A dev-dependency is a test. The client circuit test reads the
        // worker's report that way. Production dependencies still fail here.
        let mut dev = false;
        for line in text.lines() {
            let trimmed = line.trim();
            if trimmed.starts_with('#') {
                continue;
            }
            if let Some(header) = trimmed.strip_prefix('[') {
                dev = header.contains("dev-dependencies");
                continue;
            }
            if dev {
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
