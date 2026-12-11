// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT

//! Q347's four regex calls against the Phlox recording.
//!
//! The recording is `fixtures/script-oracle/regex-calls.txt`, written by
//! `tools/script-oracle` from a real Phlox engine on the pin under eight
//! configurations; `regex-calls.sha256` is that file's SHA-256, the per-set
//! digest the tool writes beside every recording (Q432). Every section's `script`
//! line is the SHA-256 of the LSL source it ran, and the sources are the
//! fixtures beside it, so a replay runs the pin's own text.
//!
//! Each test replays one section: the same source through `region_start` on the
//! patched engine under the same `[OSSL]` configuration, comparing every say's
//! bytes and channel in order, the stop's reason where the pin stopped the
//! script, and the run state where it did not. The four calls' own answers are
//! the unit tests in `src/functions/regex.rs`; this file holds the wiring —
//! the ABI's list, string and integer returns, the two shouts, the stops, and
//! the gate facts the region start carries.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::sync::Arc;
use std::sync::mpsc;
use std::time::{Duration, Instant};

use ferroan_config::Config;
use ferroan_scripting::{
    CHANGED_REGION_START, DEBUG_CHANNEL, EngineLayout, GateFacts, HostSay, ItemFacts, OsslGate,
    RegionNote, RegionSink, ScheduleError, ScriptThread, StartRouting,
};
use sha2::{Digest, Sha256};
use uuid::Uuid;

/// The pin the recording is of (REFERENCES.md, `OpenSim-Tranquillity`).
const PIN: &str = "7dbaf74dd6d4c520d31875b7e37a31fade29323a";

/// The longest a test waits for the script thread's scheduler loop.
const WAIT: Duration = Duration::from_secs(30);

/// The window that proves nothing more arrived.
const SETTLE: Duration = Duration::from_millis(500);

/// The longest a test waits for the scheduler loop to finish a start.
const FINISHED: Duration = Duration::from_secs(30);

/// The gate the shipped configuration leaves: the master switch on, the threat
/// ceiling at VeryLow, and no `Allow_` or `Creators_` line for any function.
const SHIPPED: &str = "[OSSL]\n";

/// One section of `regex-calls.txt`.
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

impl Section {
    /// The text of the say whose message starts with `label=`.
    fn answer(&self, label: &str) -> String {
        let prefix = format!("{label}=");
        let found = self
            .says
            .iter()
            .find(|say| {
                say.channel == 0 && String::from_utf8_lossy(&say.message).starts_with(&prefix)
            })
            .unwrap_or_else(|| panic!("the recording holds no {label} say"));
        String::from_utf8_lossy(&found.message[prefix.len()..]).into_owned()
    }

    /// The termination reason the pin's status line carries, for a section that
    /// stopped the script.
    fn terminated(&self) -> String {
        let status = self.status.as_deref().expect("a status line");
        assert!(
            status.contains("RunState=Killed") && status.contains("GeneralEnable=False"),
            "the stopped script's status is {status}"
        );
        status
            .split_once("terminated=")
            .map(|(_, message)| message.to_owned())
            .expect("the status records the termination reason")
    }
}

fn sha256_hex(bytes: &[u8]) -> String {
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

/// The LSL source each section ran, by section name.
fn script_of(name: &str) -> &'static str {
    match name {
        "answers" => include_str!("../../../fixtures/script-oracle/regex-answers.lsl"),
        "is-match" => include_str!("../../../fixtures/script-oracle/regex-is-match.lsl"),
        "is-match-denied" | "is-match-off" => {
            include_str!("../../../fixtures/script-oracle/regex-denied.lsl")
        }
        "match-kill" => include_str!("../../../fixtures/script-oracle/regex-match-kill.lsl"),
        "replace-kill" => include_str!("../../../fixtures/script-oracle/regex-replace-kill.lsl"),
        "iw-kill" => include_str!("../../../fixtures/script-oracle/regex-iw-kill.lsl"),
        "timeouts" => include_str!("../../../fixtures/script-oracle/regex-timeouts.lsl"),
        other => panic!("a section this file does not know: {other}"),
    }
}

/// Every section of `regex-calls.txt`, in the file's order, after checking its
/// digest, the pin, the engine, each script hash and each empty queue.
fn recording() -> Vec<(String, Section)> {
    let text = include_str!("../../../fixtures/script-oracle/regex-calls.txt");
    let digest = include_str!("../../../fixtures/script-oracle/regex-calls.sha256");
    assert_eq!(
        digest.trim(),
        sha256_hex(text.as_bytes()),
        "regex-calls.sha256 is not the digest of regex-calls.txt"
    );
    let mut sections: Vec<(String, Section)> = Vec::new();
    let mut current: Option<String> = None;
    let mut pin_seen = false;
    let mut engine_seen = false;
    for line in text.lines() {
        let (key, rest) = line
            .split_once(' ')
            .unwrap_or_else(|| panic!("a regex-calls.txt line has no value: {line}"));
        match key {
            "pin" => {
                assert!(!pin_seen, "two pin lines");
                assert_eq!(rest, PIN, "regex-calls.txt is not the recording at the pin");
                pin_seen = true;
            }
            "engine" => {
                assert_eq!(
                    rest, "InWorldz.Phlox",
                    "regex-calls.txt is not Phlox's recording"
                );
                engine_seen = true;
            }
            "section" => {
                current = Some(rest.to_owned());
                sections.push((rest.to_owned(), Section::default()));
            }
            _ => {
                let name = current.clone().expect("a line before the first section");
                let section = &mut sections.last_mut().unwrap().1;
                match key {
                    "script" => {
                        section.script = Some(rest.to_owned());
                        let source = script_of(&name);
                        assert_eq!(
                            section.script.as_deref(),
                            Some(sha256_hex(source.as_bytes()).as_str()),
                            "the {name} section is not a recording of its script"
                        );
                    }
                    "asset" => section.asset = Some(rest.to_owned()),
                    "said" => {
                        let (channel, bytes) =
                            rest.split_once(' ').expect("a said line has two words");
                        section.says.push(HostSay {
                            channel: channel.parse().unwrap(),
                            message: hex_decode(bytes),
                        });
                    }
                    "status" => section.status = Some(rest.to_owned()),
                    "on-run-queue" => {
                        // The pin's readout of whether the script was on the run
                        // queue when the stop landed. All five stopped sections
                        // recorded false; asserting it here, beside the `queue`
                        // line below, is what makes the recording's queue
                        // readouts counted rather than stored and dropped by the
                        // three tests that never read the field.
                        assert_eq!(rest, "false", "the {name} section's queue readout moved");
                        section.on_run_queue = Some(rest.to_owned());
                    }
                    "run-state" => section.run_state = Some(rest.to_owned()),
                    "queue" => {
                        // Ferroan's region path keeps no per-script event queue,
                        // so the only value it can leave is the empty one.
                        assert_eq!(rest, "0", "the {name} section left a queue");
                        section.queue = Some(rest.to_owned());
                    }
                    _ => panic!("unknown line in regex-calls.txt: {line}"),
                }
            }
        }
    }
    assert!(
        pin_seen && engine_seen,
        "the recording names no pin or engine"
    );
    assert_eq!(sections.len(), 8, "the recording holds eight sections");
    sections
}

fn section(name: &str) -> Section {
    recording()
        .into_iter()
        .find(|(held, _)| held == name)
        .unwrap_or_else(|| panic!("the recording holds no {name} section"))
        .1
}

fn gate(ini: &str) -> Arc<OsslGate> {
    Arc::new(
        OsslGate::new(&Config::parse(ini).expect("the [OSSL] text parses"))
            .expect("the gate reads"),
    )
}

/// The routing a region-start test hands the script thread, as the other
/// replay tests do: no stored choice, on a region with the shipped ini's
/// layout. None of these sources carries a `//YEngine:` header, so the start
/// stays on Phlox.
fn test_routing() -> StartRouting {
    StartRouting {
        object: Uuid::nil(),
        flags: 0,
        layout: EngineLayout::from_region("InWorldz.Phlox", true, true),
    }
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

/// The notes the sink was handed, until it is quiet.
fn drain(rx: &mpsc::Receiver<RegionNote>) -> Vec<RegionNote> {
    let mut out = Vec::new();
    let mut wait = WAIT;
    while let Ok(note) = rx.recv_timeout(wait) {
        out.push(note);
        wait = SETTLE;
    }
    out
}

/// One replayed section: the source, the gate the recording ran under, and the
/// notes the start left.
fn replay(
    worker: &ScriptThread,
    item: u128,
    asset: Uuid,
    source: &str,
    facts: Option<GateFacts>,
) -> (Result<(), ScheduleError>, Vec<RegionNote>) {
    let (tx, rx) = mpsc::channel::<RegionNote>();
    let sink: RegionSink = Box::new(move |note| {
        let _ = tx.send(note);
    });
    let id = Uuid::from_u128(item);
    let result = worker.region_start_with(
        id,
        asset,
        source.as_bytes(),
        CHANGED_REGION_START,
        true,
        sink,
        test_routing(),
        facts,
    );
    // The drives run on the thread's scheduler loop, and one pass can outlast
    // the quiet window that ends the stream: the timeouts section's five
    // engine deadlines are driven a pass each, seconds apart on a loaded
    // host. Wait for the start to finish — a stopped session is no longer
    // held, which ends the wait the same way — before draining, so the window
    // measures quiet and not work.
    let until = Instant::now() + FINISHED;
    loop {
        match worker.region_state(id).expect("the thread is open") {
            Some(start) if start.finished => break,
            None => break,
            Some(_) => {}
        }
        assert!(Instant::now() < until, "the start never finished");
        std::thread::sleep(Duration::from_millis(5));
    }
    (result.map(|_| ()), drain(&rx))
}

/// A section whose script survived: every say in the pin's order, the run state,
/// and no stop.
fn assert_survived(name: &str, held: &Section, worker: &ScriptThread, item: u128) {
    let source = script_of(name);
    let (result, notes) = replay(worker, item, Uuid::nil(), source, None);
    result.unwrap_or_else(|error| panic!("the {name} section stopped: {error}"));
    assert_eq!(says(&notes), held.says, "the {name} says are not the pin's");
    // A ran-event trace (P4.6) rides after the says on a drive that completed,
    // so it is not a stop; what this rules out is a fault or a kill.
    assert!(
        notes
            .iter()
            .all(|note| matches!(note, RegionNote::Says(_) | RegionNote::Ran(_))),
        "the {name} start left a stop, or a note that is neither a say nor the ran trace: {notes:?}"
    );
    assert_eq!(held.run_state.as_deref(), Some("Waiting"));
}

/// The four calls' ordinary answers, under the configuration the shipped ini
/// leaves: the two VeryLow calls through, the group walk, the start's clamp and
/// its outside branch, the replace's count and start, and every `iwMatchString`
/// type including the culture shapes and the five top-level alternations the
/// ungrouped wrap lets start past unit 0.
#[test]
fn the_answers_match_the_phlox_recording() {
    let held = section("answers");
    let mut worker = ScriptThread::start().unwrap();
    worker.set_ossl_gate(&gate(SHIPPED)).unwrap();
    assert_survived("answers", &held, &worker, 0x4347_0001);
    // The recording is not a wall of one answer: the two ignorable positions
    // and the two culture comparisons each answer differently, so a walk that
    // skipped ignorables on one side only, or one that answered 1 for every
    // shape, cannot match it.
    assert_eq!(held.answer("iw-tail-zw"), "0");
    assert_eq!(held.answer("iw-tail-lead-zw"), "1");
    assert_eq!(held.answer("iw-head-e9"), "0");
    assert_eq!(held.answer("iw-head-ed-whole"), "0");
    assert_eq!(held.answer("iw-tail-e9-mark"), "1");
    assert_eq!(held.answer("iw-include-vacuous"), "1");
    assert_eq!(held.answer("iw-regex-newline"), "0");
    // The five top-level alternations. The first is the shape the ungrouped
    // "^" + pattern + "$" wrap lets start past unit 0: the pin reads the first
    // match's length alone and answers 1, where a test on the match's index
    // answers 0. The other four are the shapes an index test agrees with, so
    // the family is pinned as a whole and not by the one case alone.
    assert_eq!(held.answer("iw-regex-alt"), "1");
    assert_eq!(held.answer("iw-regex-alt-miss"), "0");
    assert_eq!(held.answer("iw-regex-alt-last"), "1");
    assert_eq!(held.answer("iw-regex-alt-first"), "1");
    assert_eq!(held.answer("iw-regex-alt-both"), "1");
    assert_eq!(held.answer("match"), "o, 4, o, 7");
    assert_eq!(held.answer("groups"), "bc, 1, b, 1, c, 2");
    assert_eq!(held.answer("group-skip"), "b, 1, b, 1");
    assert_eq!(held.answer("outside"), "");
    assert_eq!(held.answer("replace"), "aXcaXc");
    assert_eq!(held.answer("replace-outside"), "abcabc");
    assert!(
        held.says.len() >= 30,
        "the recording holds {} says",
        held.says.len()
    );
    worker.stop().unwrap();
}

/// The Low-gated call with `Allow_osRegexIsMatch = true`: the answers, and the
/// bare catch's shout for a pattern that does not parse, with the script going
/// on.
#[test]
fn the_allowed_low_call_matches_the_phlox_recording() {
    let held = section("is-match");
    let mut worker = ScriptThread::start().unwrap();
    worker
        .set_ossl_gate(&gate("[OSSL]\nAllow_osRegexIsMatch = true\n"))
        .unwrap();
    let source = script_of("is-match");
    let (result, notes) = replay(&worker, 0x4347_0002, Uuid::nil(), source, None);
    result.unwrap_or_else(|error| panic!("the is-match section stopped: {error}"));
    assert_eq!(
        says(&notes),
        held.says,
        "the is-match says are not the pin's"
    );
    assert_eq!(held.answer("is-match"), "1");
    assert_eq!(held.answer("is-match-miss"), "0");
    assert_eq!(held.answer("is-match-bad"), "0");
    assert_eq!(held.answer("is-match-quantifier"), "0");
    let shouts: Vec<&HostSay> = held
        .says
        .iter()
        .filter(|say| say.channel == DEBUG_CHANNEL)
        .collect();
    assert_eq!(
        shouts.len(),
        2,
        "the two unparseable patterns shout once each: {:?}",
        shouts
            .iter()
            .map(|say| String::from_utf8_lossy(&say.message))
            .collect::<Vec<_>>()
    );
    for shout in shouts {
        assert_eq!(
            String::from_utf8_lossy(&shout.message),
            "Script error: Possible invalid regular expression detected."
        );
    }
    assert_eq!(held.run_state.as_deref(), Some("Waiting"));
    worker.stop().unwrap();
}

/// The same call under the configuration the shipped ini leaves: the gate
/// refuses it before its body runs, the script stops with the threat-level
/// text, and "after" is never said.
#[test]
fn the_denied_low_call_stops_the_script() {
    let held = section("is-match-denied");
    let mut worker = ScriptThread::start().unwrap();
    worker.set_ossl_gate(&gate(SHIPPED)).unwrap();
    let source = script_of("is-match-denied");
    let asset = Uuid::parse_str(held.asset.as_deref().expect("an asset line")).unwrap();
    let terminated = held.terminated();
    let (result, notes) = replay(&worker, 0x4347_0003, asset, source, None);
    assert_eq!(result, Err(ScheduleError::Engine(terminated.clone())));
    assert_eq!(says(&notes), held.says, "the denial says are not the pin's");
    assert!(
        matches!(notes.last(), Some(RegionNote::Killed { message }) if *message == terminated),
        "the last note is not the pin's stop: {notes:?}"
    );
    assert!(
        worker
            .region_state(Uuid::from_u128(0x4347_0003))
            .unwrap()
            .is_none(),
        "the stopped script is still held"
    );
    assert_eq!(held.says.len(), 2, "the script said the two recorded lines");
    assert_eq!(
        String::from_utf8_lossy(&held.says[0].message),
        "before",
        "the say before the call is the pin's"
    );
    worker.stop().unwrap();
}

/// `Allow_osRegexIsMatch = false`: the same script stops with the
/// region-configuration text instead of the threat-level one.
#[test]
fn the_disabled_call_stops_with_the_configuration_text() {
    let held = section("is-match-off");
    let mut worker = ScriptThread::start().unwrap();
    worker
        .set_ossl_gate(&gate("[OSSL]\nAllow_osRegexIsMatch = false\n"))
        .unwrap();
    let source = script_of("is-match-denied");
    let asset = Uuid::parse_str(held.asset.as_deref().expect("an asset line")).unwrap();
    let terminated = held.terminated();
    let (result, notes) = replay(&worker, 0x4347_0004, asset, source, None);
    assert_eq!(result, Err(ScheduleError::Engine(terminated.clone())));
    assert_eq!(
        says(&notes),
        held.says,
        "the disabled says are not the pin's"
    );
    assert!(
        terminated.contains("disabled in region configuration"),
        "the stop is {terminated}"
    );
    let denied = section("is-match-denied");
    assert_ne!(
        terminated,
        denied.terminated(),
        "the two configurations must stop with different texts"
    );
    worker.stop().unwrap();
}

/// A pattern that does not parse in `osMatchString`: nothing between the try
/// and its one catch takes it, so the script stops with the engine's own
/// wording and the shout carries the asset.
#[test]
fn the_uncaught_pattern_stops_the_script() {
    let held = section("match-kill");
    let mut worker = ScriptThread::start().unwrap();
    worker.set_ossl_gate(&gate(SHIPPED)).unwrap();
    let source = script_of("match-kill");
    let asset = Uuid::parse_str(held.asset.as_deref().expect("an asset line")).unwrap();
    let terminated = held.terminated();
    let (result, notes) = replay(&worker, 0x4347_0005, asset, source, None);
    assert_eq!(result, Err(ScheduleError::Engine(terminated.clone())));
    assert_eq!(
        says(&notes),
        held.says,
        "the match-kill says are not the pin's"
    );
    assert!(
        terminated.contains("Invalid pattern '(a' at offset 2."),
        "the stop carries the engine's wording: {terminated}"
    );
    assert!(
        matches!(notes.last(), Some(RegionNote::Killed { message }) if *message == terminated),
        "the last note is not the pin's stop: {notes:?}"
    );
    worker.stop().unwrap();
}

/// A count under -1 in `osReplaceString`: the engine's argument refusal, with
/// the start inside the source so the pin's own start check does not answer
/// first.
#[test]
fn the_count_refusal_stops_the_script() {
    let held = section("replace-kill");
    let mut worker = ScriptThread::start().unwrap();
    worker.set_ossl_gate(&gate(SHIPPED)).unwrap();
    let source = script_of("replace-kill");
    let asset = Uuid::parse_str(held.asset.as_deref().expect("an asset line")).unwrap();
    let terminated = held.terminated();
    let (result, notes) = replay(&worker, 0x4347_0006, asset, source, None);
    assert_eq!(result, Err(ScheduleError::Engine(terminated.clone())));
    assert_eq!(
        says(&notes),
        held.says,
        "the replace-kill says are not the pin's"
    );
    assert!(
        terminated.contains("Count cannot be less than -1."),
        "the stop carries the engine's wording: {terminated}"
    );
    assert!(
        matches!(notes.last(), Some(RegionNote::Killed { message }) if *message == terminated),
        "the last note is not the pin's stop: {notes:?}"
    );
    worker.stop().unwrap();
}

/// A pattern that does not parse in `iwMatchString`: the function has no gate
/// and its one catch takes only the timeout, so the script stops.
#[test]
fn the_iw_pattern_stops_the_script() {
    let held = section("iw-kill");
    let mut worker = ScriptThread::start().unwrap();
    worker.set_ossl_gate(&gate(SHIPPED)).unwrap();
    let source = script_of("iw-kill");
    let asset = Uuid::parse_str(held.asset.as_deref().expect("an asset line")).unwrap();
    let terminated = held.terminated();
    let (result, notes) = replay(&worker, 0x4347_0007, asset, source, None);
    assert_eq!(result, Err(ScheduleError::Engine(terminated.clone())));
    assert_eq!(
        says(&notes),
        held.says,
        "the iw-kill says are not the pin's"
    );
    assert!(
        terminated.contains("Invalid pattern '(a' at offset 2."),
        "the stop carries the engine's wording: {terminated}"
    );
    // The shout names the asset the section rez'd with, and the gate never
    // spoke: an `iw*` call is not OSSL.
    let shout = String::from_utf8_lossy(&held.says.get(1).expect("a shout").message);
    assert!(shout.contains(&asset.to_string()), "the shout is {shout}");
    assert!(
        !shout.contains("OSSL Permission Error"),
        "the shout is {shout}"
    );
    worker.stop().unwrap();
}

/// Every call against the pattern that backtracks past the match timeout: each
/// shouts "regex timed out" and answers what its catch answers, and the script
/// goes on. The escaped pattern at type 3 cannot backtrack and answers 0 with
/// no shout. Then the shape whose first match is quick and whose next search
/// is not: type 2 reads one `Match` and answers 1 with no shout, type 4 counts
/// the walk and shouts, and the two answers beside each other are the
/// recording telling the one search from the walk.
#[test]
fn the_timeouts_match_the_phlox_recording() {
    let held = section("timeouts");
    let mut worker = ScriptThread::start().unwrap();
    worker
        .set_ossl_gate(&gate("[OSSL]\nAllow_osRegexIsMatch = true\n"))
        .unwrap();
    let source = script_of("timeouts");
    let (result, notes) = replay(&worker, 0x4347_0008, Uuid::nil(), source, None);
    result.unwrap_or_else(|error| panic!("the timeouts section stopped: {error}"));
    assert_eq!(
        says(&notes),
        held.says,
        "the timeout says are not the pin's"
    );
    assert_eq!(held.run_state.as_deref(), Some("Waiting"));
    let shouts: Vec<String> = held
        .says
        .iter()
        .filter(|say| say.channel == DEBUG_CHANNEL)
        .map(|say| String::from_utf8_lossy(&say.message).into_owned())
        .collect();
    assert_eq!(
        shouts,
        vec!["Script error: regex timed out"; 5],
        "five calls time out and shout once each"
    );
    assert_eq!(held.answer("match"), "", "a timeout empties the list");
    assert_eq!(held.answer("is-match"), "0");
    assert_eq!(held.answer("replace"), "a".repeat(40));
    assert_eq!(held.answer("iw"), "0");
    assert_eq!(
        held.answer("iw-escaped"),
        "0",
        "the escaped pattern cannot backtrack"
    );
    // The same subject and pattern at the two types that read it differently.
    // `a` followed by forty `b` characters under `a|(b+)+c`: the ungrouped wrap
    // `^a|(b+)+c$` takes the `a` at unit 0 through the first branch, so type 2's
    // one `Match` answers 1 in no time and never reaches the nested quantifier,
    // and type 4's `Matches(str).Count` walks into it and spends the 250 ms. The
    // pin recorded both on this one subject, and the shout between them is the
    // walk's alone.
    assert_eq!(
        held.answer("iw-one-match"),
        "1",
        "the pin's one Match answered the first branch, with no shout"
    );
    assert_eq!(
        held.answer("iw-walk-count"),
        "0",
        "the pin's walk to the end timed out"
    );
    worker.stop().unwrap();
}

/// The gate facts the region start carries reach the gated call: an owner grant
/// answers with the facts the pin would read and is refused without them, so
/// the wiring — not just the gate — is what this section holds.
#[test]
fn the_owner_grant_reads_the_facts() {
    let owner = Uuid::from_u128(0x4347_00aa);
    let ini = format!("[OSSL]\nAllow_osRegexIsMatch = {owner}\n");
    let source = script_of("is-match");
    let facts = GateFacts {
        host_owner: owner,
        host_position: [1.0, 2.0, 3.0],
        item: Some(ItemFacts {
            owner_id: owner,
            creator_id: owner,
            group_id: Uuid::nil(),
            current_permissions: 0,
        }),
    };

    let mut worker = ScriptThread::start().unwrap();
    worker.set_ossl_gate(&gate(&ini)).unwrap();
    let (result, notes) = replay(&worker, 0x4347_0011, Uuid::nil(), source, Some(facts));
    result.unwrap_or_else(|error| panic!("the granted start stopped: {error}"));
    // A ran-event trace (P4.6) rides after the says on a drive that completed,
    // so it is not a stop; what this rules out is a fault or a kill.
    assert!(
        notes
            .iter()
            .all(|note| matches!(note, RegionNote::Says(_) | RegionNote::Ran(_))),
        "the granted start left a stop, or a note that is neither a say nor the ran trace: {notes:?}"
    );
    assert!(
        says(&notes).iter().any(|say| say.channel != DEBUG_CHANNEL),
        "the granted start said nothing on its own channel"
    );

    // The same thread, the same gate and the same source, without the facts:
    // the nil host holds no grant, so the call is refused and the script stops.
    let (result, notes) = replay(&worker, 0x4347_0012, Uuid::nil(), source, None);
    let error = result.expect_err("the refused start stopped");
    let ScheduleError::Engine(message) = &error else {
        panic!("the refusal is not the gate's: {error}");
    };
    assert!(
        message.contains("osRegexIsMatch permission denied"),
        "the refusal is {message}"
    );
    assert!(
        matches!(notes.last(), Some(RegionNote::Killed { .. })),
        "the refused start left no stop: {notes:?}"
    );
    worker.stop().unwrap();
}
