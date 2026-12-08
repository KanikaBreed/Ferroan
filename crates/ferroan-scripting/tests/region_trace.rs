// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! Compares the pinned scheduler's region-start trace with what the script
//! thread does at a fresh region start.
//!
//! `fixtures/region-trace/trace.txt` is captured by `tools/region-trace-oracle`
//! from the pin's own scheduler harness (a real PhloxEngine on a test scene,
//! DoWork pumped by hand), started with the region start's own call
//! (`SceneObjectPartInventory.CreateScriptInstance(item, 0, false, engine, 0)`).
//! Each scenario the thread implements is run here with the fixture's own
//! source, and the comparison is the actual event order, the item's lifetime
//! after the start and the parcel-paused outcome.
//!
//! The `stopped` scenario is pin-side evidence: the pin loads the item and
//! holds it fresh (the interpreter is registered, `GeneralEnable` off, no
//! `state_entry`). Ferroan's counterpart is the frame's `Stopped` outcome,
//! which fetches and starts nothing
//! (`crates/ferroan-scene/src/frame.rs`); the fetch deviation is recorded in
//! `docs/found/Q235.md`.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use ferroan_scripting::{CHANGED_REGION_START, HostSay, ScriptThread};
use uuid::Uuid;

const TRACE: &str = include_str!("../../../fixtures/region-trace/trace.txt");
const DIGEST: &str = include_str!("../../../fixtures/region-trace/trace.sha256");

/// One captured scenario: its name, the source the pin ran, the says in
/// order (`channel`, `message bytes`) and the fact lines beside them.
struct Scenario {
    name: String,
    source: Vec<u8>,
    said: Vec<(i32, Vec<u8>)>,
    facts: Vec<(String, String)>,
}

impl Scenario {
    fn fact(&self, key: &str) -> Option<&str> {
        self.facts
            .iter()
            .find(|(k, _)| k == key)
            .map(|(_, v)| v.as_str())
    }

    fn says(&self) -> Vec<HostSay> {
        self.said
            .iter()
            .map(|(channel, message)| HostSay {
                channel: *channel,
                message: message.clone(),
            })
            .collect()
    }
}

fn scenarios() -> Vec<Scenario> {
    let mut out = Vec::new();
    let mut current: Option<Scenario> = None;
    for line in TRACE.lines() {
        if line.starts_with('#') || line.starts_with("pin ") || line.is_empty() {
            continue;
        }
        if let Some(name) = line.strip_prefix("scenario ") {
            if let Some(done) = current.take() {
                out.push(done);
            }
            current = Some(Scenario {
                name: name.to_owned(),
                source: Vec::new(),
                said: Vec::new(),
                facts: Vec::new(),
            });
            continue;
        }
        let Some(scenario) = current.as_mut() else {
            continue;
        };
        if let Some(source) = line.strip_prefix("source ") {
            scenario.source = source.as_bytes().to_vec();
        } else if let Some(rest) = line.strip_prefix("said ") {
            let (channel, message) = rest
                .split_once(':')
                .expect("a said line is channel:message");
            scenario.said.push((
                channel.parse().expect("a said channel is a number"),
                message.as_bytes().to_vec(),
            ));
        } else if line != "said" {
            let (key, value) = line.split_once(' ').expect("a fact line is key value");
            scenario.facts.push((key.to_owned(), value.to_owned()));
        }
    }
    if let Some(done) = current {
        out.push(done);
    }
    out
}

fn scenario(name: &str) -> Scenario {
    scenarios()
        .into_iter()
        .find(|scenario| scenario.name == name)
        .unwrap_or_else(|| panic!("the fixture records no {name} scenario"))
}

/// The capture is the pin's: the digest covers the whole file.
#[test]
fn the_trace_digest_is_the_pin_capture() {
    use sha2::{Digest, Sha256};
    let mut hasher = Sha256::new();
    hasher.update(TRACE.as_bytes());
    let digest: String = hasher
        .finalize()
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect();
    assert_eq!(digest, DIGEST.trim());
}

/// The event order and the lifetime: `state_entry` then `changed(0x400)`, the
/// says in that order, and the instance still held after the start — the
/// counterpart of the pin's registered interpreter.
#[test]
fn the_fresh_start_matches_the_trace_event_order_and_lifetime() {
    let trace = scenario("fresh-both");
    let lifetime = trace
        .fact("lifetime")
        .expect("the trace records the lifetime");
    assert!(
        lifetime.contains("interpreter=created") && lifetime.contains("all-scripts=1"),
        "the pin holds the interpreter after the start: {lifetime}"
    );
    // A later event reaches the held instance at the pin. Ferroan posts no
    // events to a held session yet; that delivery is a later row, and the
    // held readout below is this row's counterpart.
    assert_eq!(trace.fact("touch-reaches-instance"), Some("yes"));

    let mut thread = ScriptThread::start().unwrap();
    let item = Uuid::from_u128(0x23501);
    let start = thread
        .region_start(item, &trace.source, CHANGED_REGION_START, true, 0)
        .unwrap();
    assert_eq!(start.says, trace.says(), "the actual event order");
    assert!(start.ran_state_entry);
    assert!(start.ran_changed);
    assert!(start.finished);
    assert_eq!(start.sleep, 0.0);
    // The item's lifetime: the held session, as the pin's interpreter stays
    // registered by item id.
    let held = thread.region_state(item).unwrap();
    assert!(held.is_some(), "the started script stays held");
    thread.stop().unwrap();
}

/// The state change inside `state_entry`: the new state's entry runs and the
/// posted `changed` is dropped, exactly as the trace shows.
#[test]
fn a_state_change_matches_the_trace_and_drops_the_changed() {
    let trace = scenario("state-change");
    assert_eq!(trace.fact("changed-dropped"), Some("yes"));

    let mut thread = ScriptThread::start().unwrap();
    let item = Uuid::from_u128(0x23502);
    let start = thread
        .region_start(item, &trace.source, CHANGED_REGION_START, true, 0)
        .unwrap();
    assert_eq!(start.says, trace.says(), "the actual event order");
    assert!(start.ran_state_entry);
    assert!(!start.ran_changed, "the state change dropped the changed");
    assert!(start.finished);
    thread.stop().unwrap();
}

/// The parcel-paused outcome: nothing runs, the events stay queued, and the
/// instance stays held — the pin's paused interpreter. The pin queues
/// `state_entry` and drops `changed` for a paused script at delivery
/// (`queued-events 1`); Ferroan's record keeps both posted events and the
/// delivery is a later row (`docs/found/Q235.md`).
#[test]
fn a_paused_start_matches_the_trace_outcome() {
    let trace = scenario("parcel-paused");
    assert_eq!(trace.fact("paused"), Some("yes"));
    assert_eq!(trace.fact("local-disable"), Some("Parcel"));
    assert!(trace.said.is_empty(), "the paused script says nothing");
    let lifetime = trace
        .fact("lifetime")
        .expect("the trace records the lifetime");
    assert!(
        lifetime.contains("interpreter=created"),
        "the pin holds the paused interpreter: {lifetime}"
    );

    let mut thread = ScriptThread::start().unwrap();
    let item = Uuid::from_u128(0x23503);
    let start = thread
        .region_start(item, &trace.source, CHANGED_REGION_START, false, 0)
        .unwrap();
    assert!(start.queued_state_entry);
    assert!(start.queued_changed);
    assert!(!start.ran_state_entry);
    assert!(!start.ran_changed);
    assert!(start.says.is_empty());
    // The held session, as the pin holds the paused interpreter.
    assert!(thread.region_state(item).unwrap().is_some());
    thread.stop().unwrap();
}

/// The sleep: the start parks with the sleep left, and the scheduler drives
/// the parked session to `b` — the trace's resumed order.
#[test]
fn a_sleep_parks_and_resumes_like_the_trace() {
    let trace = scenario("sleep-park");
    assert_eq!(trace.fact("resumed"), Some("yes"));

    let mut thread = ScriptThread::start().unwrap();
    let item = Uuid::from_u128(0x23504);
    let start = thread
        .region_start(item, &trace.source, CHANGED_REGION_START, true, 0)
        .unwrap();
    assert_eq!(
        start.says,
        vec![HostSay {
            channel: 0,
            message: b"a".to_vec(),
        }],
        "the start stops at the sleep"
    );
    assert!(!start.finished, "the sleep parks the start");
    assert!(
        start.sleep > 0.0,
        "the engine holds the script: {}",
        start.sleep
    );
    // The scheduler serves the wake (0.05 s, so 50 ms) and drives the session.
    thread.tick(100).unwrap();
    let driven = thread.region_state(item).unwrap().unwrap();
    assert_eq!(driven.says, trace.says(), "the resumed order");
    assert!(driven.finished);
    thread.stop().unwrap();
}
