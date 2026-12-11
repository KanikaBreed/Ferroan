// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT

//! The local-time row (Q567, P4.G27.11) against the Phlox recording.
//!
//! The recording is `fixtures/script-oracle/local-time.txt`, written by
//! `tools/script-oracle` on a real Phlox engine at the pin under
//! `TZ=Europe/Berlin`. One script reads the host clock in a live section,
//! then says seventy-eight deterministic lines — the default format at the
//! twelve instants (the int32 span's ends, the epoch and its neighbours, a
//! winter noon, and four pairs around both 2026 daylight changes) in both
//! branches, the zone offset at every instant (the two fall-back 02:30 hours
//! read back under different offsets), the named formats, the isUTC=2 case,
//! the standard single characters at the spring switch, and the review
//! round's seven (the percent specifier over two specifiers, the
//! double-quote literal, the empty `F` run in three spellings and the bare
//! single `y` at a 2005 instant) — and dies on an unterminated format
//! quote, whose FormatException shout the recording holds. Two more scripts
//! die on the review round's throw formats — a percent at the end of the
//! format and an unterminated double-quote literal — and the recording
//! holds their shouts under the `pct-` and `dq-` line prefixes.
//! `local-time.lsl`, `local-time-pct.lsl` and `local-time-dq.lsl` are the
//! scripts, `local-time-cases.txt` the case name, second, isUTC and format
//! of every line, and `local-time.sha256` the recording's digest (Q432).
//!
//! The live values are the clock's, so the recording holds the three
//! verdicts the pin's own test asserts (`AgentDataRowsTests.cs`
//! `TheLocalTimeFunctionsAgree`) instead: the offset is the zone's, the
//! local reading minus its offset is now, and the local rendering of an
//! instant agrees with the UTC rendering of the instant shifted by the
//! offset. This replay asserts the same three for Ferroan's clock under the
//! same zone — the offset is one of Berlin's two, the local reading minus
//! its offset is now within five seconds, and the two wall renderings
//! agree — and then compares the seventy-eight case lines byte for byte and
//! in order, with the three death shouts' wording carried by the runs'
//! faults exactly as the strings row's kill does.
//!
//! The zone is pinned by [`under_berlin`]: the engine reads `TZ` at process
//! start — chrono 0.4.45 parses `TZ` and the zoneinfo files itself on Unix
//! and rechecks at most once a second whether `TZ` or the zone file moved,
//! which a process that never changes its `TZ` does not feel — and edition
//! 2024 makes `set_var` unsafe in a crate that forbids unsafe outside the
//! executor boundary, so the test re-execs itself with `TZ` in the child's
//! environment, the clean-process reading a region process gets.
//!
//! The replay is Unix-only (the review's FIX 1), because the recording is a
//! Unix-zone recording: chrono's `Local` honours `TZ` on Unix alone, while
//! on Windows it reads the system zone through `GetTimeZoneInformationForYear`
//! and ignores `TZ` — the same way .NET on Windows does. A Windows CI leg
//! runs on a UTC host, where the Berlin assertions cannot hold, so the test
//! does not exist there rather than fail (docs/found/Q567.md carries the
//! reason). The whole file is the gate: every helper here serves this one
//! test, and no product code reads it.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
#![cfg(unix)]

use std::time::{SystemTime, UNIX_EPOCH};

use ferroan_scripting::{DEBUG_CHANNEL, ScriptThread};
use sha2::{Digest, Sha256};
use uuid::Uuid;

/// The pin the recording is of (REFERENCES.md, `OpenSim-Tranquillity`).
const PIN: &str = "7dbaf74dd6d4c520d31875b7e37a31fade29323a";

/// The deterministic case lines the recording says.
const CASE_COUNT: usize = 78;

fn sha256_hex(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

fn unhex(text: &str) -> Vec<u8> {
    assert!(text.len().is_multiple_of(2), "odd-length hex: {text}");
    text.as_bytes()
        .chunks(2)
        .map(|pair| {
            let pair =
                std::str::from_utf8(pair).unwrap_or_else(|error| panic!("the hex {text}: {error}"));
            u8::from_str_radix(pair, 16).unwrap_or_else(|error| panic!("bad hex {text}: {error}"))
        })
        .collect()
}

/// What the recording holds, parsed. The `queue` line is the pin's run-queue
/// depth at capture; Ferroan has no queue to compare, and the line stays for
/// the reader.
struct Recording {
    script: String,
    asset: String,
    item: String,
    says: Vec<(i32, Vec<u8>)>,
    state: String,
    status: String,
    on_run_queue: String,
    /// The percent-at-end death run's lines, under the `pct-` prefix.
    pct: DeathRun,
    /// The unterminated-double-quote death run's lines, under the `dq-` prefix.
    dq: DeathRun,
}

/// One of the review round's two death runs, decoded. Like the main run's
/// lines, its `queue` line stays for the reader and is not compared.
struct DeathRun {
    script: String,
    asset: String,
    item: String,
    shout: Vec<u8>,
    state: String,
    status: String,
    on_run_queue: String,
}

/// One death run's lines while parsing; [`DeathParts::finish`] names any the
/// recording lacks.
struct DeathParts {
    script: Option<String>,
    asset: Option<String>,
    item: Option<String>,
    shout: Option<String>,
    state: Option<String>,
    status: Option<String>,
    on_run_queue: Option<String>,
}

impl DeathParts {
    fn new() -> Self {
        DeathParts {
            script: None,
            asset: None,
            item: None,
            shout: None,
            state: None,
            status: None,
            on_run_queue: None,
        }
    }

    /// Feed one suffixed line (`pct-script`, `dq-shout`, …); a `queue` line
    /// is accepted and kept for the reader, and an unrecognised suffix is
    /// the caller's to reject.
    fn feed(&mut self, key: &str, rest: &str) {
        match key {
            "script" => self.script = Some(rest.to_owned()),
            "asset" => self.asset = Some(rest.to_owned()),
            "item" => self.item = Some(rest.to_owned()),
            "shout" => self.shout = Some(rest.to_owned()),
            "state" => self.state = Some(rest.to_owned()),
            "status" => self.status = Some(rest.to_owned()),
            "on-run-queue" => self.on_run_queue = Some(rest.to_owned()),
            _ => {}
        }
    }

    fn finish(self, what: &str) -> DeathRun {
        DeathRun {
            script: self
                .script
                .unwrap_or_else(|| panic!("the recording holds no {what} script hash")),
            asset: self
                .asset
                .unwrap_or_else(|| panic!("the recording holds no {what} asset")),
            item: self
                .item
                .unwrap_or_else(|| panic!("the recording holds no {what} item")),
            shout: unhex(
                &self
                    .shout
                    .unwrap_or_else(|| panic!("the recording holds no {what} shout")),
            ),
            state: self
                .state
                .unwrap_or_else(|| panic!("the recording holds no {what} state")),
            status: self
                .status
                .unwrap_or_else(|| panic!("the recording holds no {what} status")),
            on_run_queue: self
                .on_run_queue
                .unwrap_or_else(|| panic!("the recording holds no {what} on-run-queue")),
        }
    }
}

fn recording() -> Recording {
    let text = include_str!("../../../fixtures/script-oracle/local-time.txt");
    let digest = include_str!("../../../fixtures/script-oracle/local-time.sha256");
    assert_eq!(
        sha256_hex(text.as_bytes()),
        digest.trim(),
        "local-time.sha256 is not the digest of local-time.txt"
    );
    let mut script = None;
    let mut asset = None;
    let mut item = None;
    let mut says = Vec::new();
    let mut state = None;
    let mut status = None;
    let mut on_run_queue = None;
    let mut pct = DeathParts::new();
    let mut dq = DeathParts::new();
    for line in text.lines() {
        let (key, rest) = line
            .split_once(' ')
            .unwrap_or_else(|| panic!("a recording line without a value: {line}"));
        match key {
            "pin" => assert_eq!(rest, PIN, "local-time.txt is not the recording at the pin"),
            "engine" => assert_eq!(
                rest, "InWorldz.Phlox",
                "local-time.txt was not recorded on the pinned Phlox engine"
            ),
            "tz" => assert_eq!(
                rest, "Europe/Berlin",
                "local-time.txt was not recorded under Europe/Berlin"
            ),
            "script" => script = Some(rest.to_owned()),
            "asset" => asset = Some(rest.to_owned()),
            "item" => item = Some(rest.to_owned()),
            "said" => {
                let (channel, hex) = rest
                    .split_once(' ')
                    .unwrap_or_else(|| panic!("a said line without bytes: {line}"));
                says.push((
                    channel
                        .parse()
                        .unwrap_or_else(|error| panic!("bad channel in {line}: {error}")),
                    unhex(hex),
                ));
            }
            "live-offset-agrees" | "live-local-agrees" | "live-wall-agrees" => {
                assert_eq!(rest, "true", "the pin's {key} verdict is not true");
            }
            "state" => state = Some(rest.to_owned()),
            "status" => status = Some(rest.to_owned()),
            "on-run-queue" => on_run_queue = Some(rest.to_owned()),
            "queue" => {}
            other => {
                if let Some(suffix) = other.strip_prefix("pct-") {
                    pct.feed(suffix, rest);
                } else if let Some(suffix) = other.strip_prefix("dq-") {
                    dq.feed(suffix, rest);
                } else {
                    panic!("unknown line in local-time.txt: {other}");
                }
            }
        }
    }
    Recording {
        script: script.expect("a script line"),
        asset: asset.expect("an asset line"),
        item: item.expect("an item line"),
        says,
        state: state.expect("a state line"),
        status: status.expect("a status line"),
        on_run_queue: on_run_queue.expect("an on-run-queue line"),
        pct: pct.finish("pct"),
        dq: dq.finish("dq"),
    }
}

/// The zone pin. The engine reads `TZ` once per process, so this run must
/// have the zone in its environment from the start; the crate forbids
/// unsafe, so the test re-execs the binary with `TZ` set for the child and
/// adopts the child's verdict.
fn under_berlin() {
    if std::env::var_os("TZ").is_some_and(|zone| zone == "Europe/Berlin") {
        return;
    }
    let exe = std::env::current_exe().expect("the test executable");
    let status = std::process::Command::new(exe)
        .env("TZ", "Europe/Berlin")
        .args(std::env::args().skip(1))
        .status()
        .expect("the child test run starts");
    assert!(
        status.success(),
        "the child run under TZ=Europe/Berlin failed"
    );
    std::process::exit(0);
}

/// The whole row against the pin: the digest, the pin, the engine, the
/// zone, the script hash, the three live verdicts on Ferroan's own clock,
/// the seventy-eight case lines byte for byte and in order, and the three
/// death shouts' wording in the runs' faults.
#[test]
fn the_local_time_row_matches_the_phlox_recording() {
    under_berlin();
    let rec = recording();
    assert!(
        Uuid::parse_str(&rec.item).is_ok(),
        "the recording's item is not a UUID"
    );
    assert_eq!(rec.state, "Killed");
    assert!(
        rec.status.contains("RunState=Killed") && rec.status.contains("GeneralEnable=False"),
        "the recording's status is not a stop: {}",
        rec.status
    );
    assert_eq!(rec.on_run_queue, "false");

    // The recorded says: the seventy-eight cases, then Phlox's kill shout.
    assert_eq!(rec.says.len(), CASE_COUNT + 1);
    let (shout_channel, shout) = rec.says.last().cloned().unwrap();
    assert_eq!(
        shout_channel, DEBUG_CHANNEL,
        "the kill shout is not on DEBUG_CHANNEL"
    );
    let shout_text = String::from_utf8(shout).expect("the shout is UTF-8");
    assert!(
        shout_text.contains(&rec.asset),
        "the shout does not carry the asset: {shout_text}"
    );
    let (_, wording) = shout_text
        .split_once("encountered a problem and was stopped: ")
        .unwrap_or_else(|| panic!("the kill shout carries no wording: {shout_text}"));

    let source = include_str!("../../../fixtures/script-oracle/local-time.lsl");
    assert_eq!(
        sha256_hex(source.as_bytes()),
        rec.script,
        "the recording is not of local-time.lsl"
    );

    let mut worker = ScriptThread::start().unwrap();
    let run = worker.run_script_says(source.as_bytes(), true).unwrap();
    // The engine says the four live lines and the seventy-eight cases, in
    // order, and none of Phlox's kill shout.
    assert_eq!(
        run.says.len(),
        4 + CASE_COUNT,
        "the run said {} lines, not {}",
        run.says.len(),
        4 + CASE_COUNT
    );
    for say in &run.says[..4] {
        assert_eq!(say.channel, 0, "a live line is not on channel 0");
    }

    // The pin's three verdicts, on Ferroan's own clock under the pinned
    // zone. The five seconds are the pin's own test slack, widened for the
    // gap between the script's reads and this one.
    let live: Vec<String> = run.says[..4]
        .iter()
        .map(|say| String::from_utf8_lossy(&say.message).into_owned())
        .collect();
    let offset: i64 = live[0]
        .strip_prefix("live-offset ")
        .expect("the first live line")
        .parse()
        .expect("the offset is a number");
    assert!(
        offset == 3600 || offset == 7200,
        "the live offset {offset} is not one of Berlin's two"
    );
    let local: i64 = live[1]
        .strip_prefix("live-local ")
        .expect("the second live line")
        .parse()
        .expect("the local reading is a number");
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .expect("the clock is before 1970")
        .as_secs() as i64;
    assert!(
        (local - offset - now).abs() <= 5,
        "the live local reading {local} minus its offset {offset} is not now ({now})"
    );
    let wall_a = live[2]
        .strip_prefix("live-wallA ")
        .expect("the third live line");
    let wall_b = live[3]
        .strip_prefix("live-wallB ")
        .expect("the fourth live line");
    assert_eq!(wall_a, wall_b, "the live wall readings disagree");

    // The seventy-eight case lines, byte for byte and in order.
    for (want, got) in rec.says[..CASE_COUNT].iter().zip(run.says[4..].iter()) {
        assert_eq!(want.0, got.channel, "a case line is on the wrong channel");
        assert_eq!(want.1, got.message, "a case line is not the pin's bytes");
    }
    let fault = run
        .fault
        .as_deref()
        .unwrap_or_else(|| panic!("the death statement produced no fault"));
    assert!(
        fault.contains(wording),
        "the fault does not carry the pin's wording: {fault}"
    );
    worker.stop().unwrap();

    // The review round's two death runs, on their own engines: each script
    // dies with the pin's wording carried by the run's fault, says nothing,
    // and the recording's shout names its fixed asset.
    replay_death(
        "pct",
        &rec.pct,
        include_str!("../../../fixtures/script-oracle/local-time-pct.lsl"),
    );
    replay_death(
        "dq",
        &rec.dq,
        include_str!("../../../fixtures/script-oracle/local-time-dq.lsl"),
    );
}

/// One death run replayed: the recording's script hash, shout and stopped
/// state asserted against the fixture, then the same source run on Ferroan's
/// engine with its wording checked in the run's fault.
fn replay_death(what: &str, rec: &DeathRun, source: &str) {
    assert!(
        Uuid::parse_str(&rec.item).is_ok(),
        "the {what} recording's item is not a UUID"
    );
    assert_eq!(
        rec.state, "Killed",
        "the {what} recording's state is not Killed"
    );
    assert!(
        rec.status.contains("RunState=Killed") && rec.status.contains("GeneralEnable=False"),
        "the {what} recording's status is not a stop: {}",
        rec.status
    );
    assert_eq!(rec.on_run_queue, "false");
    assert_eq!(
        sha256_hex(source.as_bytes()),
        rec.script,
        "the recording is not of the {what} death script"
    );
    let shout_text = String::from_utf8(rec.shout.clone()).expect("the shout is UTF-8");
    assert!(
        shout_text.contains(&rec.asset),
        "the {what} shout does not carry the asset: {shout_text}"
    );
    let (_, death_wording) = shout_text
        .split_once("encountered a problem and was stopped: ")
        .unwrap_or_else(|| panic!("the {what} kill shout carries no wording: {shout_text}"));

    let mut worker = ScriptThread::start().unwrap();
    let run = worker
        .run_script_says(source.as_bytes(), true)
        .unwrap_or_else(|error| panic!("the {what} death run did not start: {error}"));
    assert!(
        run.says.is_empty(),
        "the {what} death script said {} lines",
        run.says.len()
    );
    let fault = run
        .fault
        .as_deref()
        .unwrap_or_else(|| panic!("the {what} death statement produced no fault"));
    assert!(
        fault.contains(death_wording),
        "the {what} fault does not carry the pin's wording: {fault}"
    );
    worker.stop().unwrap();
}
