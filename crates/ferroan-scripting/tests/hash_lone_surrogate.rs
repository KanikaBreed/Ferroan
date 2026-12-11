// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT

//! The Q590 lone-surrogate hash cases against the Phlox recording. The
//! recording is `fixtures/script-oracle/hash-lone-surrogate.txt`, written by
//! `tools/script-oracle` from a real Phlox engine on the pin: every case said
//! with `llSay` on channel 0 as the case name and the value the pin writes for
//! `(string)(expr)`, with the pin's `ShoutError` line on DEBUG_CHANNEL before
//! the say of every case whose algorithm is a lone surrogate. Each case's
//! input is a lone unpaired UTF-16 half the pin's own `llGetSubString` slices
//! out of the emoji literal (`LSLSystemAPI.cs` 15588-15601 over UTF-16 units),
//! so the expected bytes are the pin's: its bodies UTF-8-encode the .NET
//! string before digesting (15927, 15934, 15940, 15946, 15993-15994, 12439,
//! 21562), which leaves a lone half as U+FFFD's `EF BF BD`; `llHash` walks the
//! one char unit (21408-21419); and the shout carries the pin's own encoding
//! of the name (ShoutError 658-662 through CapUtf8Bytes 1573-1582). The two
//! pair controls agree on both sides before and after the fix, which is what
//! separates a lone-half divergence from a recording-pipeline error.
//!
//! The replay runs every case on the Ferroan engine with the same name and
//! expression, and the said text must match the recording byte for byte. The
//! recording's own digest (`hash-lone-surrogate.sha256`, written by the oracle
//! beside it) covers it, so the comparison is against Phlox's own answers, not
//! a Ferroan round trip.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use ferroan_scripting::{DEBUG_CHANNEL, ScriptThread};

/// The pin the recordings are of (REFERENCES.md, `OpenSim-Tranquillity`).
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

/// One recorded case: the name and expression from the cases file, the shout
/// the pin spoke before the say when the case flags one, and the say.
struct LoneCase {
    name: &'static str,
    expr: &'static str,
    shout: Option<Vec<u8>>,
    say: Vec<u8>,
}

/// The recording, parsed and checked against its own header: the pin, the
/// engine, the script hash the fixture's `hash-lone-surrogate.lsl` hashes to,
/// an empty queue, and the say/shout order the cases file declares.
fn lone_recording() -> Vec<LoneCase> {
    let text = include_str!("../../../fixtures/script-oracle/hash-lone-surrogate.txt");
    let digest = include_str!("../../../fixtures/script-oracle/hash-lone-surrogate.sha256");
    assert_eq!(
        sha256_hex(text.as_bytes()),
        digest.trim(),
        "the digest does not cover the recording"
    );
    let cases = include_str!("../../../fixtures/script-oracle/hash-lone-surrogate-cases.txt");
    let script = include_str!("../../../fixtures/script-oracle/hash-lone-surrogate.lsl");
    let mut script_hash: Option<String> = None;
    let mut queue: Option<usize> = None;
    let mut said: Vec<(i32, Vec<u8>)> = Vec::new();
    for line in text.lines() {
        let mut words = line.split(' ');
        match words.next() {
            Some("pin") => assert_eq!(
                words.next(),
                Some(PIN),
                "hash-lone-surrogate.txt is not the recording at the pin"
            ),
            Some("engine") => assert_eq!(
                words.next(),
                Some("InWorldz.Phlox"),
                "hash-lone-surrogate.txt was not recorded on the pinned Phlox engine"
            ),
            Some("script") => script_hash = words.next().map(str::to_owned),
            Some("said") => {
                let channel: i32 = words.next().unwrap().parse().unwrap();
                let bytes = hex_decode(words.next().unwrap());
                assert!(words.next().is_none(), "a said line has extra words");
                said.push((channel, bytes));
            }
            Some("queue") => queue = words.next().and_then(|n| n.parse::<usize>().ok()),
            _ => panic!("unknown line in hash-lone-surrogate.txt: {line}"),
        }
    }
    assert_eq!(
        script_hash.as_deref(),
        Some(sha256_hex(script.as_bytes()).as_str()),
        "hash-lone-surrogate.txt is not the recording of hash-lone-surrogate.lsl"
    );
    assert_eq!(queue, Some(0), "the recording left events in the queue");

    // The chat comes in case order: a shouted case carries its DEBUG_CHANNEL
    // line immediately before its channel-0 say. Walk the two lists together.
    let mut at = 0usize;
    let mut out = Vec::new();
    for line in cases.lines() {
        let mut fields = line.split('\t');
        let name = fields.next().unwrap();
        let expr = fields
            .next()
            .unwrap_or_else(|| panic!("a case line has no expression: {line}"));
        let flag = fields
            .next()
            .unwrap_or_else(|| panic!("a case line has no shout flag: {line}"));
        assert!(
            fields.next().is_none(),
            "a case line has extra fields: {line}"
        );
        assert!(
            flag == "0" || flag == "1",
            "the {name} shout flag is {flag}"
        );
        let shout = if flag == "1" {
            let (channel, bytes) = said
                .get(at)
                .unwrap_or_else(|| panic!("the {name} shout is missing"));
            at += 1;
            assert_eq!(
                *channel, DEBUG_CHANNEL,
                "the {name} shout is not on DEBUG_CHANNEL"
            );
            assert!(
                bytes.starts_with(b"Script error: "),
                "the {name} shout does not carry the pin's prefix"
            );
            Some(bytes.clone())
        } else {
            None
        };
        let (channel, bytes) = said
            .get(at)
            .unwrap_or_else(|| panic!("the {name} say is missing"));
        at += 1;
        assert_eq!(*channel, 0, "the {name} say was not said on channel 0");
        out.push(LoneCase {
            name,
            expr,
            shout,
            say: bytes.clone(),
        });
    }
    assert_eq!(at, said.len(), "every recorded line belongs to a case");
    assert!(!out.is_empty());
    out
}

/// Every recorded case, replayed on the Ferroan engine: the default-script run
/// says the recorded text byte for byte, and a shouting case's first chat is
/// the pin's shout — the recorded bytes, on the recorded channel. The run's
/// one say per run is the FirstSay sink's shape the hash replay compares the
/// same way; the say a shouting case's script writes after the shout is the
/// pin's empty value on the pin's side and is not a Ferroan chat there, as
/// `the_hash_cases_match_the_phlox_recording` documents for the hash set's own
/// shouting cases. The pair controls are cases like any other: their recorded
/// bytes are the whole emoji's value, which the fix must leave untouched.
#[test]
fn the_lone_surrogate_hash_cases_match_the_phlox_recording() {
    let recording = lone_recording();
    let mut worker = ScriptThread::start().unwrap();
    let mut replayed = 0;
    for case in &recording {
        replayed += 1;
        let source = format!(
            "default{{state_entry(){{llSay(0, \"{} \" + (string)({}));}}}}",
            case.name, case.expr
        );
        let (run, _) = worker
            .run_script(source.as_bytes(), true)
            .unwrap_or_else(|error| panic!("case {}: {error}", case.name));
        if let Some(shout) = &case.shout {
            assert_eq!(
                run.channel, DEBUG_CHANNEL,
                "case {} did not shout on DEBUG_CHANNEL",
                case.name
            );
            assert_eq!(
                run.message,
                *shout,
                "case {}: Ferroan shouts {:?}, the Phlox recording says {:?}",
                case.name,
                String::from_utf8_lossy(&run.message),
                String::from_utf8_lossy(shout)
            );
        } else {
            assert_eq!(
                run.channel, 0,
                "case {} did not say on channel 0",
                case.name
            );
            assert_eq!(
                run.message,
                case.say,
                "case {}: Ferroan says {:?}, the Phlox recording says {:?}",
                case.name,
                String::from_utf8_lossy(&run.message),
                String::from_utf8_lossy(&case.say)
            );
        }
    }
    worker.stop().unwrap();
    assert_eq!(replayed, recording.len(), "the replay walked every case");
}
