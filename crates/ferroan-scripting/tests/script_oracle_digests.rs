// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT

//! Every script-oracle recording set's digest (Q432).
//!
//! `tools/script-oracle` writes one `<set>.sha256` beside each recording
//! `<set>.txt`: the SHA-256 of that file alone, so two rows that add sets
//! never edit the same digest line. This test walks the fixtures directory
//! instead of listing the sets, and holds three things: every `<set>.sha256` it
//! finds must match its recording; every `<set>.txt` that is not a `*-cases.txt`
//! input must have its `<set>.sha256`; and the count must not fall below the
//! twenty-eight the tool records. So neither a digest lost from those
//! twenty-eight nor a digest never written at all passes unseen, and no row has
//! to keep a list here. `verify` adds the other half, failing on any file in
//! the directory no set writes.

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
    // The twenty-eight sets the oracle records. The digests split at eleven
    // (Q432; timers landed with Q258 before the split) and every set since
    // joined after it: Q337's `vec`, Q360's three `json*` sets, Q361's
    // `json-set`, Q339's `rot`, Q260's `sensors`, Q418's `ossl`, Q363's
    // `listmatch`, Q343's `hash`, Q270's `service`, Q265's `variables`,
    // Q342's `base64`, Q268's `permrestore`, Q572's `damage`, Q567's
    // `local-time` and Q344's `rsa-colour`, the last this row's own and the
    // only set the branch adds. `damage` joined on both sides without raising
    // the floor, which left this branch's floor of twenty-six one short of the
    // twenty-seven its own tree held until this merge re-swept it against the
    // merged directory; the count is the directory's own and not a remembered
    // one: it was read from `Sets/` and from the recordings beside it before
    // this line was written. A floor one short of the count would let a set go
    // missing without failing. A set is only ever added, so fewer means a
    // digest went missing.
    assert!(sets >= 28, "found {sets} recording sets");
    assert!(
        !names.iter().any(|name| name == "digest.txt"),
        "the joined digest.txt is gone (Q432); each set has its own .sha256"
    );
    // The loop above keys on the `.sha256` names, so on its own a recording that
    // lands with no digest beside it is never read and `sets` does not move.
    // This requires the sibling, which is what the recipe already tells every row
    // to write. The files that are inputs and not recordings end in `-cases.txt`
    // (`int-cases.txt`, `vec-cases.txt`, `rot-cases.txt`, `ossl-cases.txt` and
    // `hash-cases.txt`), the convention the tool's own `Inputs` lists follow, so the
    // rule needs no list a row has to keep and no count that goes stale as sets
    // join.
    for name in &names {
        let Some(stem) = name.strip_suffix(".txt") else {
            continue;
        };
        if stem.ends_with("-cases") {
            continue;
        }
        assert!(
            names.contains(&format!("{stem}.sha256")),
            "{name} has no {stem}.sha256: a recording the oracle wrote is not checked by the walk above"
        );
    }
}
