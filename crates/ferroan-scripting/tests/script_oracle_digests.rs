// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT

//! Every script-oracle recording set's digest (Q432).
//!
//! `tools/script-oracle` writes one `<set>.sha256` beside each recording
//! `<set>.txt`: the SHA-256 of that file alone, so two rows that add sets
//! never edit the same digest line. This test walks the fixtures directory
//! instead of listing the sets: every `<set>.sha256` it finds must match its
//! recording, and the count must not fall below the fifteen the tool records,
//! so a digest lost from those fifteen is caught without an edit. What the walk
//! cannot see is a recording that lands with no `<set>.sha256` beside it — the
//! loop keys on the digest names, so such a file is never read and the count
//! does not move — and two other checks cover that case: `tools/script-oracle`'s
//! `verify`, which fails on any file no set writes, and a row's own replay test,
//! which per the recipe reads `<set>.sha256` and so does not compile without it.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::fs;
use std::path::Path;

use sha2::{Digest, Sha256};

fn sha256_hex(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

#[test]
fn every_recording_set_matches_its_digest() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/script-oracle");
    let mut names: Vec<String> = fs::read_dir(&dir)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().into_string().unwrap())
        .collect();
    names.sort();
    let mut sets = 0;
    for name in &names {
        let Some(stem) = name.strip_suffix(".sha256") else {
            continue;
        };
        let digest = fs::read_to_string(dir.join(name)).unwrap();
        let recording = fs::read(dir.join(format!("{stem}.txt")))
            .unwrap_or_else(|error| panic!("{name} has no {stem}.txt: {error}"));
        assert_eq!(
            digest,
            format!("{}\n", sha256_hex(&recording)),
            "{stem}.txt does not match {name}"
        );
        sets += 1;
    }
    // The fifteen sets the oracle records. The digests split at eleven (Q432;
    // timers landed with Q258 before the split), and Q337's `vec` and Q360's
    // three `json*` sets joined before this test was carried onto main, so the
    // floor is fifteen. A set is only ever added, so fewer means a digest went
    // missing.
    assert!(sets >= 15, "found {sets} recording sets");
    assert!(
        !names.iter().any(|name| name == "digest.txt"),
        "the joined digest.txt is gone (Q432); each set has its own .sha256"
    );
}
