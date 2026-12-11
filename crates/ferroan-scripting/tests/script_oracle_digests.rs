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
//! thirty-one the tool records. So neither a digest lost from those
//! thirty-one nor a digest never written at all passes unseen, and no row has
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
    // The thirty-one sets the oracle records. The digests split at eleven
    // (Q432; timers landed with Q258 before the split), and Q337's `vec` and
    // Q360's three `json*` sets joined before this test was carried onto main;
    // Q361's `json-set` joined with that merge, Q339's `rot` with the next,
    // Q260's `sensors` and Q418's `ossl` joined before that, Q343's `hash`
    // and Q270's `service` before this merge and Q265's `variables` with it,
    // Q342's `base64` after the merge that carried this wording and without
    // raising the floor - the directory held twenty-four against the floor's
    // twenty-three - Q268's `permrestore` on main raised it to twenty-five,
    // Q572's `damage` joined without raising it, which left main carrying
    // twenty-five against the twenty-six its own tree holds, and this merge
    // carries Q266's `restoredqueue` and Q567's `local-time`, each adding a
    // set, so the directory holds twenty-eight and the floor is twenty-eight.
    // The thirteenth merge carries Q432c's `scale` from main, which joined
    // without raising main's floor of twenty-seven, so the directory holds
    // twenty-nine and the floor is twenty-nine.
    // The fourteenth merge carries Q261's `link` from main, whose carry-up
    // raised main's floor to twenty-eight, so the directory holds thirty and
    // the floor is thirty.
    // The seventeenth merge carries Q353's `ossl-aes` from main, whose floor
    // is thirty, beside this branch's `restoredqueue`, so the directory holds
    // thirty-one and the floor is thirty-one.
    // The count is the directory's own and not a remembered one: the floor main
    // carried was nineteen against the twenty its own tree holds, and this
    // branch's own first commit raised the floor to twenty-four with the set it
    // added. A set is only ever added, so fewer means a digest went missing.
    assert!(sets >= 31, "found {sets} recording sets");
    assert!(
        !names.iter().any(|name| name == "digest.txt"),
        "the joined digest.txt is gone (Q432); each set has its own .sha256"
    );
    // The loop above keys on the `.sha256` names, so on its own a recording that
    // lands with no digest beside it is never read and `sets` does not move.
    // This requires the sibling, which is what the recipe already tells every row
    // to write. The seven files that are inputs and not recordings end in
    // `-cases.txt` (`hash-cases.txt`, `int-cases.txt`, `local-time-cases.txt`,
    // `ossl-cases.txt`, `rot-cases.txt`, `scale-cases.txt` and `vec-cases.txt`),
    // the convention the tool's own `Inputs` lists follow, so the rule needs no
    // list a row has to keep.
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
