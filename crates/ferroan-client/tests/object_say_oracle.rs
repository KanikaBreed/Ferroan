// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: GPL-3.0-or-later

#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::{fs, path::Path, process::Command};

/// A relative reference can name different revisions during build and capture.
#[test]
#[ignore = "requires dotnet and FERROAN_REF pointing to Pin9"]
fn reject_split_relative_reference_before_build() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let scratch = root.join(".scratch");
    fs::create_dir_all(&scratch).unwrap();
    let temp = scratch.join(format!("object-say-roots-{}", uuid::Uuid::new_v4()));
    let source = Path::new(&std::env::var_os("FERROAN_REF").expect("reference root"))
        .join("OpenSim-Tranquillity");
    let runtime = temp.join("runtime");
    let build = temp.join("build");
    for (parent, revision) in [(&runtime, "41f18f983b"), (&build, "41f18f983b^")] {
        let reference = parent.join("ref/OpenSim-Tranquillity");
        fs::create_dir_all(reference.parent().unwrap()).unwrap();
        assert!(
            Command::new("git")
                .args(["clone", "--local", "--no-checkout"])
                .arg(&source)
                .arg(&reference)
                .status()
                .unwrap()
                .success()
        );
        assert!(
            Command::new("git")
                .arg("-C")
                .arg(&reference)
                .args(["checkout", "--quiet", "--detach", revision])
                .status()
                .unwrap()
                .success()
        );
        fs::create_dir(parent.join("work")).unwrap();
    }
    let project = "ObjectSayOracle.csproj";
    let copy = build.join("work").join(project);
    fs::copy(root.join("tools/object-say-oracle").join(project), &copy).unwrap();
    let output = Command::new("dotnet")
        .args(["msbuild", "-target:Build"])
        .arg(copy)
        .env("FERROAN_REF", "../ref")
        .env_remove("FerroanRef")
        .current_dir(runtime.join("work"))
        .output()
        .unwrap();
    assert!(!output.status.success());
    let log = String::from_utf8_lossy(&output.stdout);
    assert!(
        log.contains("reference root must be an absolute path"),
        "{log}"
    );
    fs::remove_dir_all(temp).unwrap();
}
