// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT

//! The four `osAES` functions (P4.F1.15, Q353) through the patched engine.
//!
//! Each call reaches `ossl.osAESEncrypt` and its three siblings under their
//! full names (D167's OSSL routing), bound by the generated registration of
//! the `ossl` table: each populate site calls `register_pure(L, "ossl")`
//! after `register_ossl`, replacing the four unported placeholders before
//! any script runs. Each answer crosses the binding's trampoline and the
//! pure-function boundary to the Rust body in `functions/ossl_aes.rs`.
//! These runs check
//! the wiring: the fixed-IV text the pin's own `Util.AESEncryptString` wrote,
//! a decrypt that returns the plaintext, a `ShoutError` that speaks and lets
//! the script go on, a kill the pin's `TerminateWithError` would stop the
//! script with, and the four answering with the OSSL master switch off.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::collections::BTreeMap;
use std::sync::Arc;
use std::sync::mpsc;
use std::time::Duration;

use ferroan_config::Config;
use ferroan_scripting::{
    CHANGED_REGION_START, DEBUG_CHANNEL, EngineLayout, HostSay, OsslGate, RanEvent, RegionNote,
    RegionSink, ScheduleError, ScriptThread, StartRouting,
};
use uuid::Uuid;

/// The longest a test waits for the script thread's scheduler loop.
const WAIT: Duration = Duration::from_secs(30);

/// The window that proves nothing more arrived.
const SETTLE: Duration = Duration::from_millis(500);

/// The pin's own output for a fixed IV, from the probe that ran the verbatim
/// `Util` methods on .NET 10.0.15 (docs/found/Q353.md):
/// `AESEncryptString("secret", "Hello, AES!", "lane-l-fixed-iv")`.
const FIXED_TEXT: &str = "0F6577FF4D4B8987EEACB7747699F44F:105a3c4e7226397de60fa6608b13d789";

fn gate(ini: &str) -> Arc<OsslGate> {
    Arc::new(
        OsslGate::new(&Config::parse(ini).expect("the [OSSL] text parses"))
            .expect("the gate reads"),
    )
}

/// The notes one region start leaves, until the sink is quiet.
fn notes(rx: &mpsc::Receiver<RegionNote>) -> Vec<RegionNote> {
    let mut out = Vec::new();
    let mut wait = WAIT;
    while let Ok(note) = rx.recv_timeout(wait) {
        out.push(note);
        wait = SETTLE;
    }
    out
}

fn says(notes: &[RegionNote]) -> Vec<HostSay> {
    notes
        .iter()
        .flat_map(|note| match note {
            RegionNote::Says(says) => says.clone(),
            _ => Vec::new(),
        })
        .collect()
}

fn test_routing() -> StartRouting {
    StartRouting {
        object: Uuid::nil(),
        flags: 0,
        layout: EngineLayout::from_region("InWorldz.Phlox", true, true),
    }
}

fn start(
    worker: &ScriptThread,
    item: u128,
    asset: Uuid,
    source: &[u8],
) -> (Result<(), ScheduleError>, Vec<RegionNote>) {
    let (tx, rx) = mpsc::channel::<RegionNote>();
    let sink: RegionSink = Box::new(move |note| {
        let _ = tx.send(note);
    });
    let result = worker
        .region_start(
            Uuid::from_u128(item),
            asset,
            source,
            CHANGED_REGION_START,
            true,
            sink,
            test_routing(),
        )
        .map(|_| ());
    (result, notes(&rx))
}

fn said(text: &str) -> HostSay {
    HostSay {
        channel: 0,
        message: text.as_bytes().to_vec(),
    }
}

fn debug_say(text: &str) -> HostSay {
    HostSay {
        channel: DEBUG_CHANNEL,
        message: text.as_bytes().to_vec(),
    }
}

/// `osAESEncryptTo` with a fixed IV string is deterministic: the text is the
/// pin's own, byte for byte, and `osAESDecryptFrom` returns the plaintext.
#[test]
fn the_fixed_iv_text_and_its_decrypt_match_the_pin() {
    let source = b"default\n{\n    state_entry()\n    {\n        string t = osAESEncryptTo(\"secret\", \"Hello, AES!\", \"lane-l-fixed-iv\");\n        string u = osAESDecryptFrom(\"secret\", t, \"lane-l-fixed-iv\");\n        llSay(0, t);\n        llSay(0, \"back \" + u);\n    }\n}\n";
    let mut worker = ScriptThread::start().unwrap();
    let (result, notes) = start(&worker, 0x3530_0001, Uuid::nil(), source);
    result.unwrap();
    assert_eq!(
        says(&notes),
        [said(FIXED_TEXT), said("back Hello, AES!")],
        "the fixed-IV text is not the pin's: {notes:?}"
    );
    worker.stop().unwrap();
}

/// A decrypt whose text has no colon answers the empty string with the
/// `ShoutError` shout on DEBUG_CHANNEL, and the script goes on.
#[test]
fn a_no_colon_decrypt_shouts_and_the_script_goes_on() {
    let source = b"default\n{\n    state_entry()\n    {\n        llSay(0, \"before\");\n        string t = osAESDecrypt(\"s\", \"nocolon\");\n        llSay(0, \"after[\" + t + \"]\");\n    }\n}\n";
    let mut worker = ScriptThread::start().unwrap();
    let (result, notes) = start(&worker, 0x3530_0002, Uuid::nil(), source);
    result.unwrap();
    assert_eq!(
        says(&notes),
        [
            said("before"),
            debug_say("Script error: osAESDecrypt: Failed to Decrypt!"),
            said("after[]")
        ],
        "the no-colon shout is not the pin's: {notes:?}"
    );
    // The exclusion is the timer row's ran note and nothing else: no
    // Fault and no Killed accompanies the pin's says, which is what
    // "the script goes on" means (Q240's `RegionNote::Ran`, as pinned
    // in `replay_continuing` below).
    assert_eq!(
        notes
            .iter()
            .filter_map(|note| match note {
                RegionNote::Ran(events) => Some(events.clone()),
                _ => None,
            })
            .collect::<Vec<_>>(),
        vec![vec![RanEvent::StateEntry]],
        "the start's ran events are not the state entry alone: {notes:?}"
    );
    assert!(
        notes
            .iter()
            .all(|note| matches!(note, RegionNote::Says(_) | RegionNote::Ran(_))),
        "the script did not go on: {notes:?}"
    );
    worker.stop().unwrap();
}

/// A decrypt whose IV part is not 16 bytes kills the script: the pin's
/// `aes.IV` setter outside the hex try throws, `TerminateWithError` stops the
/// script with the .NET message, and the kill shout carries it.
#[test]
fn a_short_iv_part_kills_the_script() {
    let source = b"default\n{\n    state_entry()\n    {\n        llSay(0, \"before\");\n        string t = osAESDecrypt(\"s\", \"00:0000000000000000\");\n        llSay(0, \"after \" + t);\n    }\n}\n";
    let asset = Uuid::parse_str("00000000-0000-0000-0000-000000035303").unwrap();
    let terminated =
        "Specified initialization vector (IV) does not match the block size for this algorithm.";
    let mut worker = ScriptThread::start().unwrap();
    let (result, notes) = start(&worker, 0x3530_0003, asset, source);
    assert_eq!(result, Err(ScheduleError::Engine(terminated.to_owned())));
    assert_eq!(
        says(&notes),
        [
            said("before"),
            debug_say(&format!(
                "Script error: Script {asset} encountered a problem and was stopped: {terminated}"
            ))
        ],
        "the IV-length kill shout is not the pin's: {notes:?}"
    );
    assert!(
        matches!(notes.last(), Some(RegionNote::Killed { message }) if message == terminated),
        "the last note is not the pin's stop: {notes:?}"
    );
    worker.stop().unwrap();
}

/// The four answer with the OSSL master switch off: they are ungated, the
/// pin's pure helpers are, and a run with `AllowOSFunctions = false` still
/// returns the text.
#[test]
fn the_four_answer_with_the_gate_off() {
    let source = b"default\n{\n    state_entry()\n    {\n        string t = osAESEncryptTo(\"secret\", \"Hello, AES!\", \"lane-l-fixed-iv\");\n        llSay(0, t);\n    }\n}\n";
    let mut worker = ScriptThread::start().unwrap();
    worker
        .set_ossl_gate(gate("[OSSL]\nAllowOSFunctions = false\n"))
        .unwrap();
    let (result, notes) = start(&worker, 0x3530_0004, Uuid::nil(), source);
    result.unwrap();
    assert_eq!(
        says(&notes),
        [said(FIXED_TEXT)],
        "the ungated encrypt did not answer with the gate off: {notes:?}"
    );
    worker.stop().unwrap();
}

// ── Against the Phlox recording ──────────────────────────────────────────

/// The pin the recording is of (REFERENCES.md, `OpenSim-Tranquillity`).
const PIN: &str = "7dbaf74dd6d4c520d31875b7e37a31fade29323a";

/// One section of `ossl-aes.txt`.
#[derive(Default)]
struct Section {
    script: Option<String>,
    asset: Option<String>,
    says: Vec<HostSay>,
    status: Option<String>,
    on_run_queue: Option<String>,
    run_state: Option<String>,
    queue: Option<String>,
}

fn sha256_hex(bytes: &[u8]) -> String {
    use sha2::{Digest, Sha256};
    Sha256::digest(bytes)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

fn hex_decode(text: &str) -> Vec<u8> {
    assert!(text.len().is_multiple_of(2), "a half byte in the recording");
    (0..text.len() / 2)
        .map(|i| u8::from_str_radix(&text[2 * i..2 * i + 2], 16).unwrap())
        .collect()
}

/// `ossl-aes.txt` by section, after checking its digest, the pin and the
/// engine. `ossl-aes.sha256` is the SHA-256 of `ossl-aes.txt` alone (Q432);
/// `tests/script_oracle_digests.rs` walks the directory and checks the same
/// digest, and this checks it again so the section compare never runs against
/// a recording whose digest moved.
fn recording() -> BTreeMap<String, Section> {
    let text = include_str!("../../../fixtures/script-oracle/ossl-aes.txt");
    let digest = include_str!("../../../fixtures/script-oracle/ossl-aes.sha256");
    assert_eq!(
        digest.trim(),
        sha256_hex(text.as_bytes()),
        "ossl-aes.sha256 is not the digest of ossl-aes.txt"
    );
    let mut sections: BTreeMap<String, Section> = BTreeMap::new();
    let mut current: Option<String> = None;
    for line in text.lines() {
        let (key, rest) = line
            .split_once(' ')
            .unwrap_or_else(|| panic!("an ossl-aes.txt line has no value: {line}"));
        if key == "pin" {
            assert_eq!(rest, PIN, "ossl-aes.txt is not the recording at the pin");
            continue;
        }
        if key == "engine" {
            assert_eq!(
                rest, "InWorldz.Phlox",
                "ossl-aes.txt is not Phlox's recording"
            );
            continue;
        }
        if key == "section" {
            current = Some(rest.to_owned());
            sections.entry(rest.to_owned()).or_default();
            continue;
        }
        let name = current.clone().expect("a line before the first section");
        let section = sections.get_mut(&name).unwrap();
        match key {
            "script" => section.script = Some(rest.to_owned()),
            "asset" => section.asset = Some(rest.to_owned()),
            "said" => {
                let (channel, bytes) = rest.split_once(' ').expect("a said line has two words");
                section.says.push(HostSay {
                    channel: channel.parse().unwrap(),
                    message: hex_decode(bytes),
                });
            }
            "status" => section.status = Some(rest.to_owned()),
            "on-run-queue" => section.on_run_queue = Some(rest.to_owned()),
            "run-state" => section.run_state = Some(rest.to_owned()),
            "queue" => section.queue = Some(rest.to_owned()),
            _ => panic!("unknown line in ossl-aes.txt: {line}"),
        }
    }
    let names: Vec<&str> = sections.keys().map(String::as_str).collect();
    assert_eq!(
        names,
        [
            "empty",
            "encrypt",
            "exact",
            "partialblock",
            "shortiv",
            "shout",
            "switchoff",
            "wrongkey"
        ],
        "ossl-aes.txt does not hold the eight sections"
    );
    sections
}

/// A section whose script finishes on its own: the recorded says and the
/// `Waiting` state, run through `region_start` on the patched engine. The
/// encrypt section's says are the shape facts the script reads at run time
/// (the length, the colon's offset, the two part lengths, that two random
/// runs differ, that a decrypt returns the plaintext), so they are the
/// pin's deterministically even though the random IV text is not.
fn replay_continuing(name: &str, lsl: &str, item: u128, gate_off: bool) {
    let recording = recording();
    let section = &recording[name];
    assert_eq!(
        section.script.as_deref(),
        Some(sha256_hex(lsl.as_bytes()).as_str()),
        "the recording is not of {name}"
    );
    assert_eq!(
        section.run_state.as_deref(),
        Some("Waiting"),
        "{name} did not record the script waiting"
    );
    let mut worker = ScriptThread::start().unwrap();
    if gate_off {
        worker
            .set_ossl_gate(gate("[OSSL]\nAllowOSFunctions = false\n"))
            .unwrap();
    }
    let (result, notes) = start(&worker, item, Uuid::nil(), lsl.as_bytes());
    result.unwrap();
    assert_eq!(
        says(&notes),
        section.says,
        "{name}: the says are not the pin's"
    );
    // The start hands the pin's says and the events it ran, and nothing
    // else. The ran note is the timer row's (Q240): a region start that
    // completed events hands them as `RegionNote::Ran` (`hand_ran`,
    // `crates/ferroan-scripting/src/thread.rs` 1113-1118), so the
    // exclusion below is that no `Fault` and no `Killed` accompanies
    // them — which is what these sections record as the script going on.
    // The ran events are the state entry alone: each script carries its
    // calls inside one state entry, and the start runs no other handler.
    assert_eq!(
        notes
            .iter()
            .filter_map(|note| match note {
                RegionNote::Ran(events) => Some(events.clone()),
                _ => None,
            })
            .collect::<Vec<_>>(),
        vec![vec![RanEvent::StateEntry]],
        "{name}: the start's ran events are not the state entry alone: {notes:?}"
    );
    assert!(
        notes
            .iter()
            .all(|note| matches!(note, RegionNote::Says(_) | RegionNote::Ran(_))),
        "{name}: the start left a note other than the pin's says and its ran events: {notes:?}"
    );
    worker.stop().unwrap();
}

#[test]
fn the_empty_guards_match_the_phlox_recording() {
    replay_continuing(
        "empty",
        include_str!("../../../fixtures/script-oracle/aes-empty.lsl"),
        0x3530_0010,
        false,
    );
}

#[test]
fn the_fixed_iv_texts_match_the_phlox_recording() {
    replay_continuing(
        "exact",
        include_str!("../../../fixtures/script-oracle/aes-exact.lsl"),
        0x3530_0011,
        false,
    );
}

#[test]
fn the_encrypt_shape_matches_the_phlox_recording() {
    replay_continuing(
        "encrypt",
        include_str!("../../../fixtures/script-oracle/aes-encrypt.lsl"),
        0x3530_0012,
        false,
    );
}

#[test]
fn the_shout_cases_match_the_phlox_recording() {
    replay_continuing(
        "shout",
        include_str!("../../../fixtures/script-oracle/aes-shout.lsl"),
        0x3530_0013,
        false,
    );
}

#[test]
fn the_gate_off_answer_matches_the_phlox_recording() {
    replay_continuing(
        "switchoff",
        include_str!("../../../fixtures/script-oracle/aes-switchoff.lsl"),
        0x3530_0014,
        true,
    );
}

/// The wrong-key kill, against the pin: the script says `"before"`, the
/// uncapped decryptor's padding throw stops it, the kill shout carries the
/// fixed asset and the padding message on DEBUG_CHANNEL, the start answers
/// the pin's termination reason, the script is `Killed` and off the run
/// queue, and the item is no longer held. `"after"` is never said.
#[test]
fn the_wrong_key_kill_matches_the_phlox_recording() {
    let recording = recording();
    let section = &recording["wrongkey"];
    let source = include_str!("../../../fixtures/script-oracle/aes-wrongkey.lsl");
    assert_eq!(
        section.script.as_deref(),
        Some(sha256_hex(source.as_bytes()).as_str()),
        "the recording is not of aes-wrongkey.lsl"
    );
    let status = section.status.as_deref().expect("a status line");
    assert!(
        status.contains("RunState=Killed") && status.contains("GeneralEnable=False"),
        "the recorded status is not a kill: {status}"
    );
    assert_eq!(section.on_run_queue.as_deref(), Some("false"));
    let terminated = status
        .split_once("terminated=")
        .map(|(_, message)| message.to_owned())
        .expect("the status records the termination reason");
    assert_eq!(terminated, "Padding is invalid and cannot be removed.");
    let asset = Uuid::parse_str(section.asset.as_deref().expect("an asset line")).unwrap();

    let item = Uuid::from_u128(0x3530_0015);
    let mut worker = ScriptThread::start().unwrap();
    let (result, notes) = start(&worker, item.as_u128(), asset, source.as_bytes());
    assert_eq!(result, Err(ScheduleError::Engine(terminated.clone())));
    assert_eq!(says(&notes), section.says, "the says are not the pin's");
    assert!(
        matches!(
            notes.last(),
            Some(RegionNote::Killed { message }) if *message == terminated
        ),
        "the last note is not the pin's stop: {notes:?}"
    );
    assert!(
        worker.region_state(item).unwrap().is_none(),
        "the stopped script is still held"
    );
    worker.stop().unwrap();
}

/// The short-IV kill, against the pin: `osAESDecrypt` whose IV part is one byte
/// throws the runtime's IV-length message out of the `aes.IV` setter (Util.cs
/// 1470, outside the hex try) and the script dies with it. The terminated text
/// is read from the recording the pin's engine wrote and the port's kill is
/// compared to it, so the message is checked against the engine rather than
/// repeated back from the port's own constant.
#[test]
fn the_short_iv_kill_matches_the_phlox_recording() {
    let recording = recording();
    let section = &recording["shortiv"];
    let source = include_str!("../../../fixtures/script-oracle/aes-shortiv.lsl");
    assert_eq!(
        section.script.as_deref(),
        Some(sha256_hex(source.as_bytes()).as_str()),
        "the recording is not of aes-shortiv.lsl"
    );
    let status = section.status.as_deref().expect("a status line");
    assert!(
        status.contains("RunState=Killed") && status.contains("GeneralEnable=False"),
        "the recorded status is not a kill: {status}"
    );
    assert_eq!(section.on_run_queue.as_deref(), Some("false"));
    let terminated = status
        .split_once("terminated=")
        .map(|(_, message)| message.to_owned())
        .expect("the status records the termination reason");
    assert_eq!(
        terminated,
        "Specified initialization vector (IV) does not match the block size for this algorithm."
    );
    let asset = Uuid::parse_str(section.asset.as_deref().expect("an asset line")).unwrap();

    let item = Uuid::from_u128(0x3530_0016);
    let mut worker = ScriptThread::start().unwrap();
    let (result, notes) = start(&worker, item.as_u128(), asset, source.as_bytes());
    assert_eq!(result, Err(ScheduleError::Engine(terminated.clone())));
    assert_eq!(says(&notes), section.says, "the says are not the pin's");
    assert!(
        matches!(
            notes.last(),
            Some(RegionNote::Killed { message }) if *message == terminated
        ),
        "the last note is not the pin's stop: {notes:?}"
    );
    assert!(
        worker.region_state(item).unwrap().is_none(),
        "the stopped script is still held"
    );
    worker.stop().unwrap();
}

/// The incomplete-block kill, against the pin: `osAESDecrypt` whose ciphertext
/// part is not a whole number of 16-byte blocks throws the runtime's
/// incomplete-block message out of the uncapped decryptor (Util.cs 1474-1479)
/// and the script dies with it. The terminated text is read from the recording
/// the pin's engine wrote, as in the short-IV case.
#[test]
fn the_partial_block_kill_matches_the_phlox_recording() {
    let recording = recording();
    let section = &recording["partialblock"];
    let source = include_str!("../../../fixtures/script-oracle/aes-partialblock.lsl");
    assert_eq!(
        section.script.as_deref(),
        Some(sha256_hex(source.as_bytes()).as_str()),
        "the recording is not of aes-partialblock.lsl"
    );
    let status = section.status.as_deref().expect("a status line");
    assert!(
        status.contains("RunState=Killed") && status.contains("GeneralEnable=False"),
        "the recorded status is not a kill: {status}"
    );
    assert_eq!(section.on_run_queue.as_deref(), Some("false"));
    let terminated = status
        .split_once("terminated=")
        .map(|(_, message)| message.to_owned())
        .expect("the status records the termination reason");
    assert_eq!(terminated, "The input data is not a complete block.");
    let asset = Uuid::parse_str(section.asset.as_deref().expect("an asset line")).unwrap();

    let item = Uuid::from_u128(0x3530_0017);
    let mut worker = ScriptThread::start().unwrap();
    let (result, notes) = start(&worker, item.as_u128(), asset, source.as_bytes());
    assert_eq!(result, Err(ScheduleError::Engine(terminated.clone())));
    assert_eq!(says(&notes), section.says, "the says are not the pin's");
    assert!(
        matches!(
            notes.last(),
            Some(RegionNote::Killed { message }) if *message == terminated
        ),
        "the last note is not the pin's stop: {notes:?}"
    );
    assert!(
        worker.region_state(item).unwrap().is_none(),
        "the stopped script is still held"
    );
    worker.stop().unwrap();
}
