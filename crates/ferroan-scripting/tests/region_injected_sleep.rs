// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT

//! The region drive's discrimination between the script's own park and a
//! sleep the host glue did not write (Q630a): an unmarked sleep standing
//! between drives is dropped at the top of the next drive's first slice,
//! never reported or served as the script's park.
//!
//! Under the drive's work clock nothing natural produces an unmarked
//! sleep — every host-written sleep carries the mark, a restored payload's
//! sleep is marked by `region_restore`, and the engine's slowness
//! punishment cannot fire (the arithmetic is in `docs/found/Q630a.md`) —
//! so no committed test could feed the drop path until the test-only
//! injection seam landed. These tests feed it: the seam sets a sleep the
//! host did not write between drives, and the posted-event entry — the one
//! drive that does not clear a sleep before its window — meets it at the
//! top of its first slice.
//!
//! The drop test is the mutation-kill for the gate: a drive that served
//! any sleep, the gate deleted, parks the session on the injected hour and
//! the handler's say never arrives, while the drive's own sleep report
//! reddens the assertion at once. The pin's side of the discrimination is
//! the scheduler's sleep heap, which only a sleep the script itself asked
//! for parks on (`PhloxExecutionScheduler.cs` CheckSleepingScripts, 1564
//! at Pin10 `7dbaf74dd6`), and whose region-start path never punishes a
//! slow timeslice (`PhloxExecutionScheduler.cs` 1470-1474): the engine's
//! `getSleep()` carries the punishment beside the script's own sleep, and
//! the drive serves it only under the host-glue mark.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::sync::mpsc;
use std::time::Duration;

use ferroan_scripting::{
    CHANGED_REGION_START, EngineLayout, HostSay, RegionEvent, RegionNote, RegionSink,
    ScheduleError, ScriptThread, StartRouting,
};
use uuid::Uuid;

const WAIT: Duration = Duration::from_secs(30);
const SETTLE: Duration = Duration::from_millis(200);

/// The injected park: an hour, past every wait in this file. A drive that
/// served the injection would park the session an hour and the handler's
/// say could never arrive inside the window — the red would be the
/// timeout's, with a close race behind it. Under the fix the injection is
/// dropped and its duration never matters; the sleep report assertion is
/// the immediate one.
const INJECTED_PARK_SECONDS: f32 = 3600.0;

/// The routing a region-start test hands the script thread, the shape
/// `thread.rs`'s `test_routing` gives: no stored choice, on a region with
/// the shipped ini's layout (Phlox the default, both engines loaded).
fn test_routing() -> StartRouting {
    StartRouting {
        object: Uuid::nil(),
        flags: 0,
        layout: EngineLayout::from_region("InWorldz.Phlox", true, true),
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

/// The session's says: every note's messages in order, waiting for the
/// count, then the pin's settle window, which must add nothing.
fn says_then_settle(notes: &mpsc::Receiver<RegionNote>, count: usize) -> Vec<HostSay> {
    let mut says = Vec::new();
    while says.len() < count {
        match notes.recv_timeout(WAIT) {
            Ok(RegionNote::Says(more)) => says.extend(more),
            // The drive's event trace: the region's delivery ignores these.
            Ok(RegionNote::Ran(_)) => {}
            Ok(RegionNote::Fault(message)) => panic!("the session faulted: {message}"),
            Ok(RegionNote::Killed { message }) => panic!("the script was killed: {message}"),
            Err(error) => panic!("only {} says arrived: {error}", says.len()),
        }
    }
    loop {
        match notes.recv_timeout(SETTLE) {
            Ok(RegionNote::Ran(_)) => continue,
            Ok(note) => panic!("a note arrived inside the settle window: {note:?}"),
            Err(_) => break,
        }
    }
    says
}

/// A session whose start ran to its end and stands idle and held: the
/// shape the injection needs, because the drive that meets the injection
/// must be one that does not clear the sleep first — the posted-event
/// entry delivers to an idle session only.
fn idle_session(thread: &mut ScriptThread, item_id: u128, notes_sink: RegionSink) -> Uuid {
    let source = b"default\n{\n    state_entry()\n    {\n        llSay(0, \"entry\");\n    }\n    touch_start(integer count)\n    {\n        llSay(0, \"touched\");\n    }\n}\n";
    let item = Uuid::from_u128(item_id);
    let start = thread
        .region_start(
            item,
            Uuid::from_u128(item_id ^ 0x10),
            source,
            CHANGED_REGION_START,
            true,
            notes_sink,
            test_routing(),
            None,
        )
        .expect("the start is admitted");
    assert!(
        start.ran_state_entry,
        "the script ran its state_entry, where the say is"
    );
    assert!(
        start.finished,
        "the simple start ran to its end, so the session stands idle and held"
    );
    assert_eq!(start.sleep, 0.0, "nothing parked the start");
    item
}

/// An unmarked sleep standing between drives is the engine's, not the
/// script's: the posted-event drive drops it at the top of its first
/// slice, delivers the touch, and reports no sleep. With the gate deleted
/// — a drive that served any sleep — the injection parks the session for
/// the hour, the drive reports it, and this test reddens on the sleep
/// report at once and on the say at the latest.
#[test]
fn an_unmarked_sleep_between_drives_is_dropped_not_served() {
    let mut thread = ScriptThread::start().expect("the script thread starts");
    let (sink, notes) = channel_sink();
    let item = idle_session(&mut thread, 0x630_AAAA_0000_0000_0000_0000_0000_00B1, sink);

    // The first drive's say, through the real sink.
    let first = says_then_settle(&notes, 1);
    assert_eq!(first.len(), 1);
    assert_eq!(first[0].channel, 0, "the say is on the script's channel");
    assert_eq!(&first[0].message, b"entry", "the start's own say, first");

    // The injection: a sleep the host glue did not write, standing between
    // the drives. Nothing drives the idle session in between — it is off
    // the run queue and the sleep heap — so the sleep stands until the
    // post's drive reads it.
    thread
        .inject_unmarked_sleep(item, INJECTED_PARK_SECONDS)
        .expect("the injection is admitted");

    // The posted-event drive: the one entry that does not clear a sleep
    // before its window, so the slice top meets the injection and must
    // drop it as the engine's.
    thread
        .region_post(item, RegionEvent::TouchStart)
        .expect("the post is admitted");

    // The drive's own report, read at once: the sleep it found was not the
    // script's, so it reports none. A drive that served the injection
    // reports the hour here, and this assertion is the immediate red.
    let state = thread
        .region_state(item)
        .expect("the held state reads")
        .expect("the session is held");
    assert_eq!(
        state.sleep, 0.0,
        "the drive dropped the unmarked sleep instead of reporting it as the script's park"
    );
    assert!(
        state.finished,
        "the drive ran to its end after dropping the injection"
    );

    // The touch handler ran: the post was delivered, not parked behind the
    // injection. This is the wiring end to end — the say leaves the
    // session through the real sink, the path every region say takes.
    let second = says_then_settle(&notes, 1);
    assert_eq!(second.len(), 1);
    assert_eq!(
        &second[0].message, b"touched",
        "the touch handler ran in the drive that dropped the injection"
    );

    thread.stop().expect("the thread stops");
}

/// The seam's refusals, read off the command: a duration that is not
/// finite and positive changes nothing, and an item the thread does not
/// hold is an error. The refusals are the entry's contract — a seam that
/// wrote an unbounded or a negative sleep would hand the drive a value
/// its `getSleep() > 0.0` reads never mean.
#[test]
fn the_injection_refuses_what_it_cannot_write() {
    let mut thread = ScriptThread::start().expect("the script thread starts");
    let (sink, notes) = channel_sink();
    let item = idle_session(&mut thread, 0x630_AAAA_0000_0000_0000_0000_0000_00B2, sink);

    // An item the thread does not hold.
    let unheld = Uuid::from_u128(0x630_AAAA_0000_0000_0000_0000_0000_00C2);
    match thread.inject_unmarked_sleep(unheld, 1.0) {
        Err(ScheduleError::Engine(text)) => {
            assert!(!text.is_empty(), "the refusal carries the shim's text");
        }
        Ok(()) => panic!("an unheld item must not take an injection"),
        Err(other) => panic!("the unheld refusal should answer as the engine's, got {other:?}"),
    }

    // The held session: zero, negative and not-a-number durations are all
    // refused, and the session still reads clean afterwards — no refusal
    // wrote anything.
    for bad in [0.0f32, -1.0, f32::NAN] {
        match thread.inject_unmarked_sleep(item, bad) {
            Err(ScheduleError::Engine(text)) => {
                assert!(!text.is_empty(), "the refusal carries the shim's text");
            }
            Ok(()) => panic!("the duration {bad} must not stand as an engine sleep"),
            Err(other) => panic!("the refusal should answer as the engine's, got {other:?}"),
        }
    }

    let state = thread
        .region_state(item)
        .expect("the held state reads")
        .expect("the session is held");
    assert_eq!(state.sleep, 0.0, "the refusals changed no drive's report");
    assert!(
        state.finished,
        "the session still stands as its start left it"
    );

    // The start's own say arrived through the sink and nothing else did.
    let says = says_then_settle(&notes, 1);
    assert_eq!(
        &says[0].message, b"entry",
        "the start's own say, and nothing else"
    );

    thread.stop().expect("the thread stops");
}
