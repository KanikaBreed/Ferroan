// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! A target directory whose path contains a space still combines archives.
//!
//! The whole file is Linux-only. Windows CI denies warnings, and the archive
//! helpers would be unused there. The downstream executable test stays on
//! every runner.

#![cfg(target_os = "linux")]
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::Command;

include!("../archive_mri.rs");

#[test]
fn a_spaced_target_directory_combines_archives() {
    let root =
        std::env::temp_dir().join(format!("ferroan-mri-{}-target space", std::process::id()));
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(&root).unwrap();
    let left = archive(&root, "a", "int ferroan_mri_a;");
    let right = archive(&root, "b", "int ferroan_mri_b;");
    let combined = root.join("libferroan_slua.a");
    combine_mri(&root, &combined, &[left, right]).unwrap();
    let listed = Command::new("nm")
        .arg(&combined)
        .output()
        .unwrap_or_else(|error| panic!("nm: {error}"));
    assert!(listed.status.success(), "nm status {}", listed.status);
    let text = String::from_utf8_lossy(&listed.stdout);
    assert!(text.contains("ferroan_mri_a"), "{text}");
    assert!(text.contains("ferroan_mri_b"), "{text}");
    let _ = fs::remove_dir_all(&root);
}

fn archive(dir: &Path, name: &str, source: &str) -> PathBuf {
    let object = dir.join(format!("{name}.o"));
    let archive = dir.join(format!("lib{name}.a"));
    let mut compiled = Command::new("gcc")
        .args(["-c", "-x", "c", "-o"])
        .arg(&object)
        .arg("-")
        .stdin(std::process::Stdio::piped())
        .spawn()
        .unwrap_or_else(|error| panic!("gcc: {error}"));
    {
        let mut stdin = compiled.stdin.take().unwrap();
        stdin.write_all(source.as_bytes()).unwrap();
    }
    let status = compiled.wait().unwrap();
    assert!(status.success(), "gcc status {status}");
    let packed = Command::new("ar")
        .arg("crs")
        .arg(&archive)
        .arg(&object)
        .status()
        .unwrap();
    assert!(packed.success(), "ar status {packed}");
    archive
}
