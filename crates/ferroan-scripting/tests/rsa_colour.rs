// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT

//! The P4.F1.10 RSA and colour cases (Q344) against the Phlox recording.
//!
//! The recording is `fixtures/script-oracle/rsa-colour.txt`, written by
//! `tools/script-oracle` from a real Phlox engine on the pin: one `llSay` on
//! channel 0 per case, the case name and the answer, and the answer written
//! as the bytes the pin said. `rsa-colour.lsl` is the script the recording is
//! of and `rsa-colour-cases.txt` the name and expression of every said line,
//! both from the tool's one case list; `rsa-colour.sha256` is the digest the
//! oracle writes beside the recording.
//!
//! The replay here runs **that source**, not a reconstruction of it, so what
//! it compares is the pin's answer to the exact script the pin ran. Every
//! case is checked against its own recorded bytes in list order, and the
//! digest is checked first so a recording edited by hand cannot pass.
//!
//! Two of the row's names need the recording to say something about them.
//! `llSRGB2Linear` is the one spelling the pinned SLua compiler does not
//! declare, so the script calls `llsRGB2Linear`, which the pin forwards to it
//! at `LSLSystemAPI.cs` 21550; the replay therefore exercises the same body
//! through the name both engines accept. And the three `verify` cases that
//! break the chain on purpose - another algorithm's signature, another datum,
//! the key as the data - must answer 0, which is what makes the hash and the
//! data part of the comparison rather than the key alone. `docs/found/Q344.md` records both.
//!
//! The PEM-layout cases of the FIX round - five on each side - read the same
//! two keys under a one-line body, a 76-column wrap, an indented body and
//! trailing text, and as two blocks in one argument, which the runtime
//! refuses; the replay compares all ten against the pin's own answers, and
//! `docs/found/Q344.md` records what .NET 10.0.15 was measured to answer for
//! each layout. The four PKCS#1-label cases of the second first-pass review
//! round - the same pair under `RSA PRIVATE KEY` and `RSA PUBLIC KEY`, two on
//! each side - are compared the same way: the pin signs the same deterministic
//! signature under the private label, refuses the public label on the sign
//! side, and verifies 1 under both. The eighteen cases of the marker-and-count
//! FIX round of 11 December - ten on the sign side, eight on the verify side -
//! compare the same way: the character allowed before a begin marker, what may
//! follow the end marker (two or more glued characters refuse, exactly one
//! still reads, and the scan carries on past a refused block to a valid one
//! behind it), and the `ENCRYPTED PRIVATE KEY` block's place in the count in
//! either order, twice over and alone.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use ferroan_scripting::ScriptThread;

/// The pin the recording is of (REFERENCES.md, `OpenSim-Tranquillity`).
const PIN: &str = "7dbaf74dd6d4c520d31875b7e37a31fade29323a";

fn sha256_hex(bytes: &[u8]) -> String {
    use sha2::{Digest, Sha256};
    Sha256::digest(bytes)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

fn hex_decode(text: &str) -> Vec<u8> {
    assert!(
        text.len().is_multiple_of(2),
        "the hex in the recording has a half byte"
    );
    (0..text.len() / 2)
        .map(|i| u8::from_str_radix(&text[2 * i..2 * i + 2], 16).unwrap())
        .collect()
}

/// The pin's recording: the case name, the expression that produced it and
/// the bytes the pin said, in list order.
struct Recording {
    cases: Vec<(&'static str, &'static str, Vec<u8>)>,
}

fn recording() -> Recording {
    let text = include_str!("../../../fixtures/script-oracle/rsa-colour.txt");
    let cases = include_str!("../../../fixtures/script-oracle/rsa-colour-cases.txt");
    let script = include_str!("../../../fixtures/script-oracle/rsa-colour.lsl");
    let digest = include_str!("../../../fixtures/script-oracle/rsa-colour.sha256");
    assert_eq!(
        sha256_hex(text.as_bytes()),
        digest.trim(),
        "rsa-colour.sha256 does not cover rsa-colour.txt"
    );

    let mut script_hash: Option<String> = None;
    let mut queue: Option<usize> = None;
    let mut said: Vec<(i32, Vec<u8>)> = Vec::new();
    for line in text.lines() {
        let mut words = line.split(' ');
        match words.next() {
            Some("pin") => assert_eq!(
                words.next(),
                Some(PIN),
                "rsa-colour.txt is not the recording at the pin"
            ),
            Some("engine") => assert_eq!(
                words.next(),
                Some("InWorldz.Phlox"),
                "rsa-colour.txt was not recorded on the pinned Phlox engine"
            ),
            Some("script") => script_hash = words.next().map(str::to_owned),
            Some("said") => {
                let channel: i32 = words.next().unwrap().parse().unwrap();
                let bytes = hex_decode(words.next().unwrap());
                assert!(words.next().is_none(), "a said line has extra words");
                said.push((channel, bytes));
            }
            Some("queue") => queue = words.next().and_then(|n| n.parse::<usize>().ok()),
            _ => panic!("unknown line in rsa-colour.txt: {line}"),
        }
    }
    assert_eq!(
        script_hash.as_deref(),
        Some(sha256_hex(script.as_bytes()).as_str()),
        "rsa-colour.txt is not the recording of rsa-colour.lsl"
    );
    assert_eq!(queue, Some(0), "the recording left events in the queue");

    let names: Vec<(&str, &str)> = cases
        .lines()
        .map(|line| {
            line.split_once('\t')
                .unwrap_or_else(|| panic!("a case line has no tab: {line}"))
        })
        .collect();
    assert_eq!(names.len(), said.len(), "one recording line per case");
    // The count itself is not repeated here: `RunSaidCases` refuses a recording
    // whose script did not say exactly `RsaColourCases.Length` lines, and the
    // digest above covers the file the count came from.
    assert!(!names.is_empty());
    let out = names
        .iter()
        .zip(said.iter())
        .map(|((name, expr), (channel, bytes))| {
            assert_eq!(*channel, 0, "the case {name} was not said on channel 0");
            (*name, *expr, bytes.clone())
        })
        .collect();
    Recording { cases: out }
}

/// The whole recorded script, run on the Ferroan engine: every case says the
/// bytes the pin said, in order, and nothing faults on the way.
///
/// This is the byte-exact comparison the row is about. A signature is the
/// base64 text .NET's `SignData` produced over the recording's fixed test key,
/// and PKCS#1 v1.5 signing is deterministic, so one differing byte in the
/// digest, the padding or the base64 fails here.
#[test]
fn the_recorded_script_says_what_the_pin_said() {
    let rec = recording();
    let source = include_str!("../../../fixtures/script-oracle/rsa-colour.lsl");
    let mut worker = ScriptThread::start().unwrap();
    let run = worker
        .run_script_says(source.as_bytes(), true)
        .expect("the recorded script did not run");
    assert!(
        run.fault.is_none(),
        "the recorded script faulted: {:?}",
        run.fault
    );
    assert_eq!(
        run.says.len(),
        rec.cases.len(),
        "the script said {} lines, the recording holds {}",
        run.says.len(),
        rec.cases.len()
    );
    for (index, ((name, expr, said), got)) in rec.cases.iter().zip(run.says.iter()).enumerate() {
        assert_eq!(
            got.channel, 0,
            "case {index} ({name}) did not say on channel 0"
        );
        assert_eq!(
            got.message,
            *said,
            "case {index} ({name}: {expr}) - Ferroan says {:?}, the Phlox recording says {:?}",
            String::from_utf8_lossy(&got.message),
            String::from_utf8_lossy(said)
        );
    }
    worker.stop().unwrap();
}

/// True when `needle` occurs in `haystack` as a whole identifier, delimited on
/// both sides by characters that cannot be part of one - so `privKey` does not
/// match inside `privKeyOneLine`, and a layout variant cannot stand in for the
/// canonical block it was built from.
fn uses_name(haystack: &str, needle: &str) -> bool {
    let ident = |b: u8| b.is_ascii_alphanumeric() || b == b'_';
    let hb = haystack.as_bytes();
    let nb = needle.as_bytes();
    let mut i = 0;
    while i + nb.len() <= hb.len() {
        if &hb[i..i + nb.len()] == nb
            && (i == 0 || !ident(hb[i - 1]))
            && (i + nb.len() == hb.len() || !ident(hb[i + nb.len()]))
        {
            return true;
        }
        i += 1;
    }
    false
}

/// The recording holds what the row names, so a name the row drops cannot hide
/// inside it and a name it keeps cannot be missing.
#[test]
fn the_recording_covers_every_name_of_the_row() {
    let rec = recording();
    let called: Vec<&str> = rec.cases.iter().map(|(_, expr, _)| *expr).collect();
    for name in [
        "llSignRSA(",
        "llVerifyRSA(",
        "llLinear2sRGB(",
        "llsRGB2Linear(",
        "osTemperature2sRGB(",
        "iwColorConvert(",
        "iwNameToColor(",
    ] {
        assert!(
            called.iter().any(|expr| expr.contains(name)),
            "no case calls {name})"
        );
    }
    // The one spelling the pinned SLua compiler does not declare: the recording
    // reaches that body through the forward, and a case that called the
    // undeclared spelling would not compile here.
    assert!(
        !called.iter().any(|expr| expr.contains("llSRGB2Linear(")),
        "a case calls the spelling the pinned compiler does not declare"
    );
    // The four algorithms the pin's sign switch names, and the one it does not.
    for algorithm in ["SHA1", "SHA256", "SHA384", "SHA512", "SHA224"] {
        assert!(
            called
                .iter()
                .any(|expr| expr.contains(&format!("\"{algorithm}\""))),
            "no case names the algorithm {algorithm}"
        );
    }
    // Both key forms the pin's `ImportFromPem` reads, the one it refuses, the
    // six layout variants the PEM FIX round added: a one-line body, a
    // 76-column wrap and an indented body of each block, the two PKCS#1
    // blocks the label round added, and the three the marker-and-count round
    // added: the two tight blocks with no line break after the end marker and
    // the real encrypted PKCS#8 block. Each name is matched as a whole
    // identifier, so every one of them has to be called by its own name in a
    // case expression.
    for pem in [
        "privKey",
        "pubKey",
        "mismatchedPem",
        "privKeyOneLine",
        "privKeyWidth76",
        "privKeyIndented",
        "pubKeyOneLine",
        "pubKeyWidth76",
        "pubKeyIndented",
        "privKeyPkcs1",
        "pubKeyPkcs1",
        "privKeyTight",
        "pubKeyTight",
        "encryptedPem",
    ] {
        assert!(
            called.iter().any(|expr| uses_name(expr, pem)),
            "no case uses the {pem} the prelude builds"
        );
    }
}
