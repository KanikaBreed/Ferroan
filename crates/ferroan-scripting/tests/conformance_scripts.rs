// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! P4.28a1: the four conformance cases of the Phase 4 plan's conformance
//! paragraph, run as shipped on Ferroan's `Executor` host through the shim.
//!
//! The scripts are read from the pinned `slua` tree the build stages under
//! `OUT_DIR` (`slua-src/tests/conformance`), at `a02d459aa0cb64a4c2b3dd4d841e67ba4a01d9b1`
//! (docs/REFERENCES.md). They are not edited. The digest file records what
//! the pin ships, and the pass is the script's `OK`, which
//! `tests/SLConformance.test.cpp` at that pin requires of the bare VM. The
//! host is not that bare VM: the shim's test-only part registers `integer`,
//! `collectgarbage`, `give_uuid` and `give_quaternion`, the environment
//! carries the constant globals and the `luaopen_ll` testing helpers, and
//! `LLEvents` and `LLTimers` stay with the `Executor`.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::path::PathBuf;

use ferroan_scripting::ScriptThread;
use sha2::{Digest, Sha256};

/// The scripts the four P4.28a1 cases run, in the order the digest file
/// lists them. `uuid.lua` and `quaternion.lua` call the test-only `give_uuid`
/// and `give_quaternion`; the other two copy no C function.
const SCRIPTS: [&str; 4] = [
    "uuid_table_keys.lua",
    "uuid.lua",
    "quaternion.lua",
    "slfunctions.lua",
];

fn pinned_script(name: &str) -> Vec<u8> {
    let path = PathBuf::from(env!("OUT_DIR"))
        .join("slua-src")
        .join("tests")
        .join("conformance")
        .join(name);
    std::fs::read(&path).unwrap_or_else(|error| panic!("{}: {error}", path.display()))
}

fn sha256(bytes: &[u8]) -> String {
    let digest = Sha256::digest(bytes);
    digest.iter().map(|byte| format!("{byte:02x}")).collect()
}

fn fixture(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../fixtures/slua-conformance")
        .join(name)
}

#[test]
fn the_four_scripts_are_the_pinned_ones() {
    let digest = std::fs::read_to_string(fixture("digest.sha256")).unwrap();
    let mut rows = digest
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty() && !line.starts_with('#'));
    for name in SCRIPTS {
        let row = rows
            .next()
            .unwrap_or_else(|| panic!("missing digest row for {name}"));
        let (want, listed) = row
            .split_once("  ")
            .unwrap_or_else(|| panic!("bad digest row {row}"));
        assert_eq!(listed.trim(), name);
        assert_eq!(sha256(&pinned_script(name)), want, "{name}");
    }
    assert!(
        rows.next().is_none(),
        "the digest file lists a fifth script"
    );
}

fn runs_ok(name: &str) {
    let script = pinned_script(name);
    let mut worker = ScriptThread::start().unwrap();
    let run = worker.run_conformance(&script).unwrap_or_else(|error| {
        panic!("{name} did not pass: {error}");
    });
    assert_eq!(run.result, b"OK", "{name} did not return OK");
    worker.stop().unwrap();
}

#[test]
fn uuid_table_keys_passes_with_ok() {
    runs_ok("uuid_table_keys.lua");
}

#[test]
fn push_uuid_string_passes_with_ok() {
    runs_ok("uuid.lua");
}

#[test]
fn push_quaternion_passes_with_ok() {
    runs_ok("quaternion.lua");
}

#[test]
fn slfunctions_passes_with_ok() {
    runs_ok("slfunctions.lua");
}
