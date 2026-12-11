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
    // The thirty-three sets the oracle records. The digests split at eleven
    // (Q432; timers landed with Q258 before the split), and Q337's `vec` and
    // Q360's three `json*` sets joined before this test was carried onto main;
    // Q361's `json-set` joined with that merge, Q339's `rot` with the next,
    // Q260's `sensors` and Q418's `ossl` joined before that, Q343's `hash`
    // and Q270's `service` before the merge that carried this wording,
    // Q265's `variables` with it, Q342's `base64` after that merge and without
    // raising the floor - the directory held twenty-four against the floor's
    // twenty-three - Q268's `permrestore` raised it to twenty-five, Q572's
    // `damage` joined without raising it, Q567's `local-time` raised it to
    // twenty-seven, Q432c's `scale` joined without raising it, Q261's `link`
    // raised the floor main carried to twenty-eight, and this merge brings two
    // rows' sets beside them at once: Q353's `ossl-aes` from main and Q344's
    // `rsa-colour` from this branch. Each side raised the floor to thirty on its
    // own tree, where thirty was that tree's count, and the two additions do not
    // overlap, so the merged directory holds thirty-one. Q340's `random`
    // joined main's tree of thirty-one without raising the floor main
    // carried, and the fifth merge round - which takes main's thirty-first
    // beside this row's own thirty-first - re-sweeps the floor in its
    // follow-up commit to the merged directory's own thirty-two. origin/main
    // moved a second time before the round closed - Q481's `gamecontrol`
    // joining main's tree of thirty-two - and the chase re-sweeps the floor
    // to the merged directory's own thirty-three. The count is the
    // directory's own and not a remembered one: it was read from the recordings
    // beside it and re-swept against the merged directory at this merge, because
    // a floor one short of the count would let a set go missing without failing.
    // A set is only ever added, so fewer means a digest went missing.
    assert!(sets >= 33, "found {sets} recording sets");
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
