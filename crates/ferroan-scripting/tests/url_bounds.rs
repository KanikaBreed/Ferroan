// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT

//! The engine's URL queue paths under pressure (P4.F3.9, Q373): the
//! queue's depth, the answer buffers' refusal, the state change's clear,
//! the release argument the pin's lookup miss no-ops, the key type the
//! three calls hand the script, and the two suspensions a posted event's
//! handler can suffer - a sleep and the drive's slice cap - each resumed
//! after its queue entry was already popped.
//!
//! The recording replay (`crates/ferroan-region/tests/url_calls.rs`)
//! proves the bridge against the pin's six module states, and no recorded
//! section reaches any of these paths: the sections post at most two
//! events apiece, every recorded answer fits its buffer, and no recorded
//! script changes state. These tests press the engine's own paths with a
//! bridge of the test's choosing — the real host over the real module
//! cannot post more than the queue's depth in one handler on any recorded
//! shape, and the only answer the ported module gives over the body cap is
//! an over-long configured error string, which is the region's config
//! surface rather than the engine's.
//!
//! The bounds and their readouts are the LIMITS rows `script.url-events`
//! (64 posts, the pin's per-script event depth) and `script.url-answer`
//! (the key 48, the status word 32, the body 1,024): the drop reports once
//! per drive that dropped a post with the pair the depth and the depth one
//! past, and an answer that does not fit is refused, never cut — the
//! refusal faults the script and reports the length that did not fit. The
//! clear mirrors the pin's `StateChangePrep`, which clears the pending
//! queue the start's events were posted to: a post waiting when a handler
//! changes state goes with it, and the new state never receives it.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::sync::Arc;
use std::sync::Mutex;
use std::sync::mpsc;
use std::time::{Duration, Instant};

use ferroan_scripting::{
    CHANGED_REGION_START, EngineLayout, HostSay, RanEvent, RegionNote, RegionSink, ScheduleError,
    ScriptThread, StartRouting, UrlHost, UrlRequestAnswer,
};
use uuid::Uuid;

const WAIT: Duration = Duration::from_secs(30);
const SETTLE: Duration = Duration::from_millis(200);

/// The queue's depth and the body cap, as the LIMITS rows state them. The
/// assertions carry the numbers absolutely: a test that read the engine's
/// constants would pass with a changed bound.
const URL_EVENT_DEPTH: u64 = 64;
const URL_BODY_CAP: u64 = 1024;
/// The over-long body: one byte past the cap's slack, so the refusal's
/// observed value (the length plus the terminator) is unmistakable.
const OVER_LONG_BODY_BYTES: usize = 2000;
const OVER_LONG_OBSERVED: u64 = (OVER_LONG_BODY_BYTES as u64) + 1;

/// A bridge host with one fixed answer: the key and the status word the
/// pin's module grants, and the body this file's bound presses on.
struct FixedHost {
    body: String,
}

impl UrlHost for FixedHost {
    fn request(&self, _secure: bool) -> Result<UrlRequestAnswer, String> {
        Ok(UrlRequestAnswer {
            code: "37333733-0000-4000-8000-000000000001".to_owned(),
            status: "URL_REQUEST_GRANTED".to_owned(),
            body: self.body.clone(),
        })
    }

    fn free_urls(&self) -> i32 {
        7
    }

    fn release(&self, _url: &str) {}
}

/// A bridge host that records every release argument as it arrives. The
/// pin's module returns on a lookup miss (`UrlModule.cs` 354-377), so a
/// release it cannot resolve changes nothing observable; the recording is
/// what proves the argument crossed the bridge boundary at all instead of
/// being refused before the module.
struct RecordingHost {
    releases: Mutex<Vec<String>>,
}

impl UrlHost for RecordingHost {
    fn request(&self, _secure: bool) -> Result<UrlRequestAnswer, String> {
        Ok(UrlRequestAnswer {
            code: "37333733-0000-4000-8000-000000000002".to_owned(),
            status: "URL_REQUEST_GRANTED".to_owned(),
            body: "http://localhost:8080/lslhttp/37333733-0000-4000-8000-000000000002/".to_owned(),
        })
    }

    fn free_urls(&self) -> i32 {
        7
    }

    fn release(&self, url: &str) {
        self.releases.lock().unwrap().push(url.to_owned());
    }
}

/// A sink that hands every note to the test.
fn channel_sink() -> (RegionSink, mpsc::Receiver<RegionNote>) {
    let (tx, rx) = mpsc::channel();
    let sink: RegionSink = Box::new(move |note| {
        let _ = tx.send(note);
    });
    (sink, rx)
}

/// The routing a region-start test hands the script thread, the shape
/// `thread.rs`'s `test_routing` gives: no stored choice, on a region with
/// the shipped ini's layout (Phlox the default, both engines loaded, no
/// saved state). These sources compile on Phlox, so the routing only names
/// the object if a compile refuses, and that stays an ordinary error.
fn test_routing() -> StartRouting {
    StartRouting {
        object: Uuid::nil(),
        flags: 0,
        layout: EngineLayout::from_region("InWorldz.Phlox", true, true),
    }
}

/// The session's says: every note's messages in order, waiting for the
/// count, then the pin's settle window, which must add nothing.
fn says_then_settle(notes: &mpsc::Receiver<RegionNote>, count: usize) -> Vec<HostSay> {
    let mut says = Vec::new();
    while says.len() < count {
        match notes.recv_timeout(WAIT) {
            Ok(RegionNote::Says(more)) => says.extend(more),
            // The drive's event trace: this test reads the says, and the
            // region's delivery ignores these too (P4.6).
            Ok(RegionNote::Ran(_)) => {}
            Ok(RegionNote::Fault(message)) => panic!("the session faulted: {message}"),
            Ok(RegionNote::Killed { message }) => panic!("the script was killed: {message}"),
            Err(error) => panic!("only {} says arrived: {error}", says.len()),
        }
    }
    // The settle window: the session must add nothing - no further says,
    // no fault, no kill. The drive's Ran trace is expected output of every
    // start (P4.6): the region's delivery ignores these too, so a Ran note
    // inside the window is not something arriving.
    loop {
        match notes.recv_timeout(SETTLE) {
            Ok(RegionNote::Ran(_)) => continue,
            Ok(note) => panic!("a note arrived inside the settle window: {note:?}"),
            Err(_) => break,
        }
    }
    says
}

/// The session's says and its `state_entry` completion, converged across
/// every drive, then the pin's settle window.
///
/// One region-start drive is a budget of eight 2.5 ms wall-clock windows
/// (`kRegionStartSlices` × `kRegionStartQuanta`, `executor.cpp` 11144 and
/// 11154, the count from `ferroan_executor.h` 38), and a loaded host can
/// end it before `state_entry` finishes at either park path: the slice
/// cap, or the engine's punishment sleep on a window that overruns three
/// times its quanta (`Script.cpp` `tryYield`, `executor.cpp` 11151-11152).
/// The script thread's scheduler then drives the rest without a further
/// call (`schedule_held`, `thread.rs` 2410), and the sink carries every
/// drive's says and ran trace, each say once. The pin never stalls a start
/// on a wall clock: its slice is a count of interpreter ticks per pass
/// (`PhloxExecutionScheduler.cs` 66-69, `DoTimeslices` at 1406), so a slow
/// machine spans more passes and the script's observable output is the
/// same. A first drive's `ran_state_entry`/`finished` readout is therefore
/// a host-speed contract neither the pin nor production guarantees, and
/// the verdict is collected from the sink instead: the says to their
/// count, then the ran trace's completed `RanEvent::StateEntry` — its
/// note trails the completing drive's Says note, so the wait takes it —
/// then the settle window below, which must add nothing but Ran notes.
/// A wait that never converges fails at the per-note bound.
fn says_then_settle_completed(notes: &mpsc::Receiver<RegionNote>, count: usize) -> Vec<HostSay> {
    let mut says = Vec::new();
    let mut state_entry_completed = false;
    while says.len() < count || !state_entry_completed {
        match notes.recv_timeout(WAIT) {
            Ok(RegionNote::Says(more)) => says.extend(more),
            Ok(RegionNote::Ran(entries)) => {
                if entries
                    .iter()
                    .any(|(event, ran)| *event == RanEvent::StateEntry && *ran)
                {
                    state_entry_completed = true;
                }
            }
            Ok(RegionNote::Fault(message)) => panic!("the session faulted: {message}"),
            Ok(RegionNote::Killed { message }) => panic!("the script was killed: {message}"),
            Err(error) => panic!(
                "the start never converged: {} says arrived, state_entry completion {state_entry_completed}: {error}",
                says.len()
            ),
        }
    }
    // The settle window: the session must add nothing - no further says,
    // no fault, no kill. The drive's Ran trace is expected output of every
    // start (P4.6), as the wait above reads it, so a Ran note inside the
    // window is not something arriving.
    loop {
        match notes.recv_timeout(SETTLE) {
            Ok(RegionNote::Ran(_)) => continue,
            Ok(note) => panic!("a note arrived inside the settle window: {note:?}"),
            Err(_) => break,
        }
    }
    says
}

/// The hits of one limit id under one action, counted from the diag
/// metrics as the snapshot tests count their refusals.
fn hit_count(id: &str, action: &str) -> u64 {
    let prefix = format!("ferroan_limit_hits_total{{limit=\"{id}\",action=\"{action}\"}} ");
    ferroan_diag::metrics()
        .lines()
        .find_map(|line| line.strip_prefix(&prefix))
        .and_then(|count| count.trim().parse().ok())
        .unwrap_or(0)
}

/// The held session's finished flag, waited out: the queue drains across
/// drives, and every drive after the drop reports nothing.
fn wait_finished(thread: &mut ScriptThread, item: Uuid) {
    let until = Instant::now() + WAIT;
    loop {
        let state = thread
            .region_state(item)
            .expect("the held state reads")
            .expect("the session is held");
        if state.finished {
            return;
        }
        assert!(Instant::now() < until, "the session never finished");
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// The queue takes its depth and the next post is dropped and counted: the
/// session still finishes, the says are the script's own and nothing else,
/// and the bound reports once with the depth and the depth one past.
#[test]
fn the_url_queue_drops_past_its_depth_and_reports_once() {
    // One handler, one past the depth: the first 64 pushes fill the queue
    // and the 65th meets the depth and is dropped. The dispatch that
    // follows finds no handler and the pin's delivery drops each post
    // without counting it, so the only counted drop is the queue's.
    let mut source = String::from("default\n{\n    state_entry()\n    {\n");
    for _ in 0..=(URL_EVENT_DEPTH as i32) {
        source.push_str("        llRequestURL();\n");
    }
    source.push_str("        llSay(0, \"done\");\n    }\n}\n");

    let mut thread = ScriptThread::start().expect("the script thread starts");
    let item = Uuid::from_u128(0x373_0000_0000_0000_0000_0000_0000_00B1);
    let (sink, notes) = channel_sink();
    let host: Arc<dyn UrlHost> = Arc::new(FixedHost {
        body: "http://localhost:8080/lslhttp/37333733-0000-4000-8000-000000000001/".to_owned(),
    });
    let start = thread
        .region_start(
            item,
            Uuid::from_u128(0x373_0000_0000_0000_0000_0000_0000_00A1),
            source.as_bytes(),
            CHANGED_REGION_START,
            true,
            sink,
            test_routing(),
            Some(host),
        )
        .expect("the start is admitted");
    assert!(
        start.ran_state_entry,
        "the script ran its state_entry, where the pushes are"
    );

    let says = says_then_settle(&notes, 1);
    wait_finished(&mut thread, item);
    thread.stop().expect("the thread stops");

    assert_eq!(says.len(), 1, "the queue's depth changes no say");
    assert_eq!(says[0].channel, 0);
    assert_eq!(&says[0].message, b"done", "the script's own say, unchanged");

    let drops = hit_count(ferroan_diag::SCRIPT_URL_EVENTS, "drop");
    assert_eq!(
        drops, 1,
        "the drop reports once per drive that dropped a post"
    );
    let rendered = ferroan_diag::render();
    assert!(
        rendered.contains(&format!(
            "limit {} hard drop configured={URL_EVENT_DEPTH} observed={}",
            ferroan_diag::SCRIPT_URL_EVENTS,
            URL_EVENT_DEPTH + 1
        )),
        "the readout carries the depth pair, not a cut count: {rendered}"
    );
}

/// An answer past the body cap is refused, never cut: the call faults the
/// script, the fault is the start's answer (a cut answer would have run the
/// script to its say), and the readout carries the length that did not fit
/// rather than a truncated string.
///
/// The fault text is the engine's short string, "runtime error", as every
/// Lua-level fault in a region start answers (the drive keeps the short
/// string; the extended one is the kill shout's, Q336). The refusal's own
/// surface is the readout: the cap, and the length plus the terminator
/// that did not fit it.
#[test]
fn an_answer_past_its_cap_is_refused_not_cut() {
    let source = b"default\n{\n    state_entry()\n    {\n        llRequestURL();\n        llSay(0, \"unreachable\");\n    }\n}\n";

    let mut thread = ScriptThread::start().expect("the script thread starts");
    let item = Uuid::from_u128(0x373_0000_0000_0000_0000_0000_0000_00B2);
    let (sink, notes) = channel_sink();
    let host: Arc<dyn UrlHost> = Arc::new(FixedHost {
        body: "x".repeat(OVER_LONG_BODY_BYTES),
    });
    let start = thread.region_start(
        item,
        Uuid::from_u128(0x373_0000_0000_0000_0000_0000_0000_00A2),
        source,
        CHANGED_REGION_START,
        true,
        sink,
        test_routing(),
        Some(host),
    );

    let text = match start {
        Ok(_) => panic!(
            "the over-long answer should have refused the call; a cut one would have run the script"
        ),
        Err(ScheduleError::Engine(text)) => text,
        Err(other) => panic!("the refusal should answer as the engine's fault, got {other:?}"),
    };
    assert!(
        !text.contains('x'),
        "the refused body is not carried in the answer: {text}"
    );
    // The fault closed the session at its open drive: the script's say
    // after the refused call is unreachable, and nothing else arrives.
    if let Ok(note) = notes.recv_timeout(SETTLE) {
        panic!("a note arrived for the refused session: {note:?}");
    }
    thread.stop().expect("the thread stops");

    let refusals = hit_count(ferroan_diag::SCRIPT_URL_ANSWER, "refuse");
    assert_eq!(
        refusals, 1,
        "the refusal reports once, at the call that met the cap"
    );
    let rendered = ferroan_diag::render();
    assert!(
        rendered.contains(&format!(
            "limit {} hard refuse configured={URL_BODY_CAP} observed={OVER_LONG_OBSERVED}",
            ferroan_diag::SCRIPT_URL_ANSWER
        )),
        "the readout carries the length that did not fit, not a cut count: {rendered}"
    );
}

/// A state change clears the waiting posts, as the pin's `StateChangePrep`
/// clears the queue: the new state's handler never receives the post the
/// departing state queued, the changed the start posted is dropped with it,
/// and the session still finishes.
#[test]
fn a_state_change_clears_the_queued_posts() {
    // The default state queues one post, says, and changes; the second
    // state carries the handler that would say the post arrived. With the
    // clear the two says are the script's own; without it a third say,
    // "delivered URL_REQUEST_GRANTED", arrives for the cleared post.
    let source: &[u8] = br#"default
{
    state_entry()
    {
        llRequestURL();
        llSay(0, "first");
        state second;
    }
}
state second
{
    state_entry()
    {
        llSay(0, "second-entry");
    }
    http_request(key id, string status, string body)
    {
        llSay(0, "delivered " + status);
    }
}
"#;

    let mut thread = ScriptThread::start().expect("the script thread starts");
    let item = Uuid::from_u128(0x373_0000_0000_0000_0000_0000_0000_00B3);
    let (sink, notes) = channel_sink();
    let host: Arc<dyn UrlHost> = Arc::new(FixedHost {
        body: "http://localhost:8080/lslhttp/37333733-0000-4000-8000-000000000001/".to_owned(),
    });
    let start = thread
        .region_start(
            item,
            Uuid::from_u128(0x373_0000_0000_0000_0000_0000_0000_00A3),
            source,
            CHANGED_REGION_START,
            true,
            sink,
            test_routing(),
            Some(host),
        )
        .expect("the start is admitted");
    assert!(start.ran_state_entry, "the default state's handler ran");
    assert!(start.finished, "the session finished within its drive");
    assert!(
        !start.ran_changed,
        "the state change dropped the changed, as the trace records"
    );

    let says = says_then_settle(&notes, 2);
    thread.stop().expect("the thread stops");

    assert_eq!(says.len(), 2, "the cleared post says nothing");
    assert_eq!(says[0].channel, 0);
    assert_eq!(&says[0].message, b"first");
    assert_eq!(says[1].channel, 0);
    assert_eq!(&says[1].message, b"second-entry");
    assert!(
        !says.iter().any(|say| say.message.starts_with(b"delivered")),
        "the new state never received the cleared post"
    );
}

/// The release argument the pin ignores. The engine hands a lone unpaired
/// UTF-16 unit on as its three-byte encoding (ED A0 80 for 55296), which
/// is not strict UTF-8 — the engine's own say and print records treat each
/// such encoding as U+FFFD rather than a fault (`executor.cpp`'s
/// `strict_utf8_text`). The pin's `ReleaseURL` holds the argument as an
/// ordinary .NET string and returns on a lookup miss (`UrlModule.cs`
/// 354-377): the script lives and nothing is released. The bridge must
/// carry the argument to the module — lossily converted, one replacement
/// character per byte that fails the strict validation — and must never
/// fault the script for it; a release argument is not a bound this row may
/// turn into a kill. The verdict is collected from the sink across every
/// drive: a first drive's ran and finished readouts are a host-speed
/// contract on a loaded host, and the collection helper's own doc carries
/// the citations.
#[test]
fn a_release_argument_that_is_not_text_reaches_the_module_and_no_ops() {
    let mut thread = ScriptThread::start().expect("the script thread starts");
    let item = Uuid::from_u128(0x373_0000_0000_0000_0000_0000_0000_00B4);
    let (sink, notes) = channel_sink();
    let host = Arc::new(RecordingHost {
        releases: Mutex::new(Vec::new()),
    });
    let source = r#"default {
        state_entry() {
            llReleaseURL(iwInt2Char(55296));
            llSay(0, "alive");
        }
    }"#;
    let start = thread
        .region_start(
            item,
            Uuid::from_u128(0x373_0000_0000_0000_0000_0000_0000_00A4),
            source.as_bytes(),
            CHANGED_REGION_START,
            true,
            sink,
            test_routing(),
            Some(host.clone()),
        )
        .expect("the start is admitted");
    // The first drive's ran and finished readouts are not this test's
    // verdict: the drive is a budget of eight 2.5 ms wall-clock windows,
    // and a loaded host can park it before `state_entry` finishes — at
    // the slice cap or on the engine's punishment sleep — with the script
    // thread's scheduler driving the rest (`says_then_settle_completed`
    // carries the citations). What the first drive answers and no later
    // drive moves is the say outbox's cap readout, and that stays.
    assert!(
        !start.says_truncated,
        "the say outbox stopped at a cap: {:?}",
        start.says
    );

    let says = says_then_settle_completed(&notes, 1);
    thread.stop().expect("the thread stops");

    assert_eq!(
        says.len(),
        1,
        "the script said its one alive line across every drive, and once"
    );
    assert_eq!(says[0].channel, 0);
    assert_eq!(
        &says[0].message, b"alive",
        "the script survived the release"
    );
    // The module saw the argument — the lone unit's three-byte encoding
    // crossed the bridge as three replacement characters, one per byte
    // that fails the strict validation — and its lookup missed, so nothing
    // was released: the pin's observable no-op. An argument over the
    // executor's chunk bound never reaches this bridge at all — no running
    // script can build one, the VM's own memory stop faulting the growth
    // first — and the C side answers that case the pin answers every
    // length: the miss no-op, the script surviving.
    assert_eq!(
        *host.releases.lock().unwrap(),
        vec!["\u{FFFD}\u{FFFD}\u{FFFD}".to_owned()]
    );
}

/// The three keys the URL calls hand the script are LSL keys, not strings:
/// the pin's compiler reads a key in a condition through `lsl.is_key_truthy`
/// (`Compiler/src/LSLCompiler.cpp` 228-231, 924-929), which typeerrors for
/// anything that is not uuid userdata (`VM/src/llsl.cpp` 909-913), and the
/// pin's own calls answer a key — `UUID.Zero.ToString()` without the module
/// and the drawn code with it (`LSLSystemAPI.cs` 15393-15413). A plain
/// string would fault `if (k)`, and a key global would carry a string into
/// the state snapshot. The granted code is truthy, the `http_request` id
/// argument is truthy, and the key in a list reports `TYPE_KEY` — 4, the
/// engine's `builtins.txt` 1535 and `LST_KEY` (`VM/include/llsl.h` 11) —
/// through the pin's `llGetListEntryType` (`LSLSystemAPI.cs` 16119-16134:
/// a UUID element is TYPE_KEY).
#[test]
fn the_url_keys_are_keys_not_strings() {
    let mut thread = ScriptThread::start().expect("the script thread starts");
    let item = Uuid::from_u128(0x373_0000_0000_0000_0000_0000_0000_00C1);
    let (sink, notes) = channel_sink();
    let host = Arc::new(FixedHost {
        body: "http://localhost:8080/lslhttp/37333733-0000-4000-8000-000000000001/".to_owned(),
    });
    let source = r#"default {
        state_entry() {
            key k = llRequestURL();
            if (k) {
                llSay(0, "granted");
            } else {
                llSay(0, "falsy");
            }
            llSay(0, (string)(llGetListEntryType([k], 0) == TYPE_KEY));
        }
        http_request(key id, string status, string body) {
            if (id) {
                llSay(0, "id-truthy");
            } else {
                llSay(0, "id-falsy");
            }
        }
    }"#;
    let start = thread
        .region_start(
            item,
            Uuid::from_u128(0x373_0000_0000_0000_0000_0000_0000_00A4),
            source.as_bytes(),
            CHANGED_REGION_START,
            true,
            sink,
            test_routing(),
            Some(host),
        )
        .expect("the start is admitted");
    assert!(start.ran_state_entry, "the handler ran");
    assert!(start.finished, "the session finished within its drive");

    let says = says_then_settle(&notes, 3);
    thread.stop().expect("the thread stops");

    assert_eq!(
        &says[0].message, b"granted",
        "the granted code was not truthy"
    );
    assert_eq!(&says[1].message, b"1", "the key in a list was not TYPE_KEY");
    assert_eq!(
        &says[2].message, b"id-truthy",
        "the post's id argument was not truthy"
    );
}

/// The no-module answer is the pin's NULL_KEY as a key: falsy in a
/// condition — `lsl_is_key_truthy` validates the UUID and the zero UUID is
/// not valid (`VM/src/llsl.cpp` 909-925) — and still a key in a list. The
/// bridge is absent, the path the pin's `urlMod == null` branch takes
/// (`LSLSystemAPI.cs` 15397-15399).
#[test]
fn the_no_module_null_key_is_a_falsy_key() {
    let mut thread = ScriptThread::start().expect("the script thread starts");
    let item = Uuid::from_u128(0x373_0000_0000_0000_0000_0000_0000_00C2);
    let (sink, notes) = channel_sink();
    let source = r#"default {
        state_entry() {
            key k = llRequestURL();
            if (k) {
                llSay(0, "granted");
            } else {
                llSay(0, "falsy");
            }
            llSay(0, (string)(llGetListEntryType([k], 0) == TYPE_KEY));
        }
    }"#;
    let start = thread
        .region_start(
            item,
            Uuid::from_u128(0x373_0000_0000_0000_0000_0000_0000_00A4),
            source.as_bytes(),
            CHANGED_REGION_START,
            true,
            sink,
            test_routing(),
            None,
        )
        .expect("the start is admitted");
    assert!(start.ran_state_entry, "the handler ran");
    assert!(start.finished, "the session finished within its drive");

    let says = says_then_settle(&notes, 2);
    thread.stop().expect("the thread stops");

    assert_eq!(
        &says[0].message, b"falsy",
        "the no-module NULL_KEY was truthy"
    );
    assert_eq!(
        &says[1].message, b"1",
        "the NULL_KEY in a list was not TYPE_KEY"
    );
}

/// A posted URL event whose handler sleeps: the drive pops the post when the
/// handler start returns, the sleep parks the drive with the handler still in
/// flight, and the resume is the engine's active-handler resume - not a second
/// selection from a queue that no longer holds the post. The pin records the
/// same continuation for `changed` at `fixtures/region-trace/trace.txt` 32-37:
/// a handler that says `a`, sleeps 0.05 and says `b`, traced as `entry`, `a`,
/// `b` with `changed-runs 1`. The order asserted here is therefore the pin's
/// and not this port's.
///
/// The third say is what makes the test load-bearing rather than a replay of
/// the recording: it can only leave the handler after the resume, and by then
/// `url_events` is empty, so an implementation that needed a queue entry to
/// continue the handler would park here with two says and time out.
#[test]
fn a_sleeping_url_handler_finishes_after_its_post_was_popped() {
    let source = b"default\n{\n    state_entry()\n    {\n        llSay(0, \"entry\");\n        llRequestURL();\n    }\n    http_request(key id, string method, string body)\n    {\n        llSay(0, \"a\");\n        llSleep(0.05);\n        llSay(0, \"b\");\n    }\n}\n";

    let mut thread = ScriptThread::start().expect("the script thread starts");
    let item = Uuid::from_u128(0x373_0000_0000_0000_0000_0000_0000_00B5);
    let (sink, notes) = channel_sink();
    let host: Arc<dyn UrlHost> = Arc::new(FixedHost {
        body: "http://localhost:8080/lslhttp/37333733-0000-4000-8000-000000000005/".to_owned(),
    });
    let start = thread
        .region_start(
            item,
            Uuid::from_u128(0x373_0000_0000_0000_0000_0000_0000_00A5),
            source,
            CHANGED_REGION_START,
            true,
            sink,
            test_routing(),
            Some(host),
        )
        .expect("the start is admitted");
    assert!(
        start.ran_state_entry,
        "the script ran its state_entry, where the post is"
    );

    let says = says_then_settle(&notes, 3);
    wait_finished(&mut thread, item);
    thread.stop().expect("the thread stops");

    assert_eq!(
        says.len(),
        3,
        "the handler's three says arrive, the last of them across the resume"
    );
    assert_eq!(
        says[0].channel, 0,
        "the first say is on the script's channel"
    );
    assert_eq!(&says[0].message, b"entry", "the start's own say, first");
    assert_eq!(
        says[1].channel, 0,
        "the second say is on the script's channel"
    );
    assert_eq!(
        &says[1].message, b"a",
        "the handler's first say, before its sleep"
    );
    assert_eq!(
        says[2].channel, 0,
        "the third say is on the script's channel"
    );
    assert_eq!(
        &says[2].message, b"b",
        "the handler's second say arrived after the resume, with the post already popped"
    );
}

/// A posted URL event whose handler exhausts the drive's slice cap: eight
/// slices of interpreter work — the engine's work clock, not charged wall
/// time since Q630a — end the drive with the handler still in flight and the
/// post already popped, and a later drive resumes it. The pin records the same
/// cap continuation for `state_entry` at `fixtures/region-trace/trace.txt`
/// 38-42: a 200,000-iteration loop traced as `done` with `finished yes`.
///
/// This test holds the cap's ceiling, that a loop this heavy is cut, and
/// `tests/region_start_work_bound.rs` brackets the budget around it from
/// both sides, so neither the windows nor the slice count can move far in
/// either direction without a red.
///
/// The first drive's own answer is what makes this non-vacuous. `finished`
/// false together with `sleep` 0.0 is a handler in flight that nothing parked,
/// which is the cap's signature and not a completed start; were the handler to
/// finish inside the first drive the assertion below fails, so the test cannot
/// pass by never reaching the cap. The second say can then only arrive through
/// a resume of a handler whose queue entry is already gone.
///
/// Nor can this loop draw the engine's slowness punishment, which bounds
/// what the test proves: `tryYield` (slua `Script.cpp`) punishes only above
/// three times `punish_quanta`, and a window cuts this handler at the first
/// safepoint past its 8,192 work units, so the charged time at any yield is
/// the window's own and never three windows'. The drive's slice-top drop of
/// an unmarked sleep therefore has its committed test elsewhere: the
/// test-only injection seam (`ScriptThread::inject_unmarked_sleep`,
/// `tests/region_injected_sleep.rs`) sets a sleep the host did not write
/// between drives, and the mutation that deletes the discrimination
/// reddens it at once. The drive-end backstop is the residual the seam
/// cannot reach — an unmarked sleep at the end of the loop was written
/// inside a slice, where no between-drives surface writes — and deleting
/// only that site leaves the seam's test green, measured; both are
/// recorded in `docs/found/Q630a.md`. It is the inverse error the suite
/// catches: the build that marked only three of the ten sleep writers
/// reddened 7 of 7 `remote_data_replay` tests and 26 of 894 frame tests on
/// exactly their park assertions.
#[test]
fn a_url_handler_cut_by_the_slice_cap_resumes_on_a_later_drive() {
    let source = b"default\n{\n    state_entry()\n    {\n        llSay(0, \"entry\");\n        llRequestURL();\n    }\n    http_request(key id, string method, string body)\n    {\n        integer i;\n        integer n;\n        for (i = 0; i < 2000000; i++)\n        {\n            n += i;\n        }\n        llSay(0, \"after-cap\");\n    }\n}\n";

    let mut thread = ScriptThread::start().expect("the script thread starts");
    let item = Uuid::from_u128(0x373_0000_0000_0000_0000_0000_0000_00B6);
    let (sink, notes) = channel_sink();
    let host: Arc<dyn UrlHost> = Arc::new(FixedHost {
        body: "http://localhost:8080/lslhttp/37333733-0000-4000-8000-000000000006/".to_owned(),
    });
    let start = thread
        .region_start(
            item,
            Uuid::from_u128(0x373_0000_0000_0000_0000_0000_0000_00A6),
            source,
            CHANGED_REGION_START,
            true,
            sink,
            test_routing(),
            Some(host),
        )
        .expect("the start is admitted");
    assert!(
        start.ran_state_entry,
        "the script ran its state_entry, where the post is"
    );
    assert!(
        !start.finished,
        "the slice cap ended the drive with the URL handler still in flight"
    );
    assert_eq!(
        start.sleep, 0.0,
        "nothing parked the drive on a sleep: the cap ended it, so the resume \
         below is the cap's and not the sleep's"
    );

    let says = says_then_settle(&notes, 2);
    wait_finished(&mut thread, item);
    thread.stop().expect("the thread stops");

    assert_eq!(
        says.len(),
        2,
        "the start's say and the handler's, and nothing else"
    );
    assert_eq!(&says[0].message, b"entry", "the start's own say, first");
    assert_eq!(
        &says[1].message, b"after-cap",
        "the handler's say arrived on a later drive, after the cap cut it and \
         with the post already popped"
    );
}
