// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT

//! Saves and restores held scripts through the script thread, the region
//! stop's save half and the restart's restore half, end to end on the real
//! path (P4.27a).
//!
//! The script thread owns the engine: a save runs on its command loop, which
//! only runs between execute calls, so a script still inside an execute call
//! waits until that call returns and the payload is read from a resting
//! script. A script asleep inside a handler keeps the handler in flight and
//! the sleep in the payload; restoring it onto the item's own source resumes
//! it inside that handler, not at `state_entry` again. The payload is the
//! executor state only (sleep, memory limit, fault, the state registers and
//! the thread blob); host state is P4.27b and is not carried here.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::sync::mpsc::{self, Receiver};
use std::time::{Duration, Instant};

use ferroan_scripting::{
    CHANGED_REGION_START, DEFAULT_MEMORY_LIMIT, EngineLayout, HostSay, RegionNote, RegionSink,
    STATE_BYTES, ScheduleError, ScriptThread, StartRouting,
};
use uuid::Uuid;

/// The longest a test waits for the script thread's scheduler loop.
const WAIT: Duration = Duration::from_secs(30);

/// The window that proves nothing more arrived: a say is handed over once.
const SETTLE: Duration = Duration::from_millis(200);

/// The sleep long enough that the save lands while the script is still
/// asleep inside its handler, on a shared machine.
const SLEEP: &str = "0.3";

/// One test asset id, apart from every test item id. The engine does not
/// read it; the pin's kill shout names it, and a restored script killed
/// mid-handler shouts it the same way (Q336).
fn asset(id: u128) -> Uuid {
    Uuid::from_u128(0x9000_0000_0000_0000_0000_0000_0000_0000 + id)
}

fn source(body: &str) -> Vec<u8> {
    format!("default {{ state_entry() {body} }}").into_bytes()
}

/// A sink that hands every note to the test.
fn channel_sink() -> (RegionSink, Receiver<RegionNote>) {
    let (tx, rx) = mpsc::channel();
    let sink: RegionSink = Box::new(move |note| {
        let _ = tx.send(note);
    });
    (sink, rx)
}

/// The routing these starts carry, as the script thread's own tests do: no
/// stored choice, on a region with the shipped ini's layout (Phlox the
/// default, both engines loaded, no saved state). The saved sources carry
/// no `//YEngine:` header, so the routing selects nothing and every start
/// stays on Phlox, exactly as before the merge.
fn test_routing() -> StartRouting {
    StartRouting {
        object: Uuid::nil(),
        flags: 0,
        layout: EngineLayout::from_region("InWorldz.Phlox", true, true),
    }
}

/// Every say that reaches the sink until `count` have, then the settle
/// window, which must add no say and no fault: each say is handed over once.
/// A ran-event trace (P4.6) may ride in anywhere — this test carries the
/// says, and the trace is the timer run's and the region trace's comparison.
fn says_then_settle(notes: &Receiver<RegionNote>, count: usize) -> Vec<HostSay> {
    let mut says = Vec::new();
    while says.len() < count {
        match notes.recv_timeout(WAIT) {
            Ok(RegionNote::Says(more)) => says.extend(more),
            Ok(RegionNote::Ran(_)) => {}
            Ok(RegionNote::Fault(fault)) => panic!("the session faulted: {fault}"),
            Ok(RegionNote::Killed { message }) => {
                panic!("the session was killed: {message}")
            }
            Err(error) => panic!("only {} says arrived: {error}", says.len()),
        }
    }
    let until = Instant::now() + SETTLE;
    loop {
        let left = until.saturating_duration_since(Instant::now());
        match notes.recv_timeout(left) {
            Ok(RegionNote::Ran(_)) => {}
            Ok(note) => panic!("a note arrived inside the settle window: {note:?}"),
            Err(mpsc::RecvTimeoutError::Timeout) | Err(mpsc::RecvTimeoutError::Disconnected) => {
                break;
            }
        }
    }
    says
}

/// The held record once the scheduler loop has finished the session.
fn wait_finished(thread: &ScriptThread, item: Uuid) -> ferroan_scripting::RegionStart {
    let until = Instant::now() + WAIT;
    loop {
        let state = thread
            .region_state(item)
            .unwrap()
            .expect("the session is held");
        if state.finished {
            return state;
        }
        assert!(Instant::now() < until, "the session never finished");
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// A script asleep inside a handler resumes inside that handler.
///
/// `state_entry` says `a`, sleeps, and would say `b`. The save captures the
/// handler in flight and the sleep; the restore parks the new session on the
/// sleep heap, and when the wake passes the scheduler resumes it inside
/// `state_entry`, after the sleep — so the restored session says `b` and
/// never says `a` again. The original session says `a` then `b`.
#[test]
fn a_script_asleep_inside_a_handler_resumes_inside_that_handler() {
    let src = source(&format!(
        "{{ llSay(0, \"a\"); llSleep({SLEEP}); llSay(0, \"b\"); }}"
    ));
    let mut thread = ScriptThread::start().unwrap();
    let item = Uuid::from_u128(0x28601);
    let (sink, notes) = channel_sink();

    let start = thread
        .region_start(
            item,
            asset(9),
            &src,
            CHANGED_REGION_START,
            true,
            sink,
            test_routing(),
        )
        .unwrap();
    assert_eq!(
        start.says,
        vec![HostSay {
            channel: 0,
            message: b"a".to_vec(),
        }],
        "the start stops at the sleep"
    );
    assert!(start.sleep > 0.0, "the engine holds the script");
    assert!(!start.finished, "the sleep parks the start");

    // The save runs on the command loop, between execute calls: the script
    // is resting, asleep inside its handler.
    let saved = thread.save_scripts().unwrap();
    assert_eq!(saved.len(), 1, "the one held script is saved");
    assert_eq!(saved[0].item, item, "the saved script is the held item");
    assert!(!saved[0].state.is_empty(), "the payload is not empty");

    // The restore rebuilds the instance from the payload onto the item's own
    // source, and the scheduler drives it from where the payload left it.
    let item2 = Uuid::from_u128(0x28602);
    let (sink2, notes2) = channel_sink();
    let restored = thread
        .restore_script(item2, asset(1), &src, &saved[0].state, sink2)
        .unwrap();
    assert!(
        restored.sleep > 0.0,
        "the restored script keeps the sleep: {}",
        restored.sleep
    );
    assert!(
        !restored.finished,
        "the restored script keeps the handler in flight"
    );

    // The original finishes: `a` (before the sleep) then `b` (after it).
    let held = wait_finished(&thread, item);
    assert!(held.finished);
    let says = says_then_settle(&notes, 2);
    assert_eq!(
        says.iter().map(|s| s.message.clone()).collect::<Vec<_>>(),
        vec![b"a".to_vec(), b"b".to_vec()],
        "the original says a then b"
    );

    // The restored session resumes inside the handler: it says `b`, and it
    // never restarts at `state_entry` (which would say `a` again).
    let held2 = wait_finished(&thread, item2);
    assert!(held2.finished, "the restored session finishes");
    let says2 = says_then_settle(&notes2, 1);
    assert_eq!(
        says2.iter().map(|s| s.message.clone()).collect::<Vec<_>>(),
        vec![b"b".to_vec()],
        "the restored session resumes inside the handler, after the sleep"
    );

    thread.stop().unwrap();
}

/// Region stop saves every script's thread, and each restores on its own.
///
/// Both scripts sleep inside `state_entry`, so both are held mid-handler when
/// the save runs, and each carries a local the engine keeps on the thread's
/// stack. The payloads are the scripts' own: each restores onto its own
/// source, resumes inside the handler after the sleep, and says the local its
/// own thread held — a payload with the other script's stack would say the
/// other script's number.
#[test]
fn save_scripts_saves_every_held_scripts_thread() {
    let src_a = source(&format!(
        "{{ integer tag = 101; llSleep({SLEEP}); llSay(0, (string)tag); }}"
    ));
    let src_b = source(&format!(
        "{{ integer tag = 202; llSleep({SLEEP}); llSay(0, (string)tag); }}"
    ));
    let mut thread = ScriptThread::start().unwrap();
    let item_a = Uuid::from_u128(0x28603);
    let item_b = Uuid::from_u128(0x28601);

    let (sink_a, _notes_a) = channel_sink();
    let (sink_b, _notes_b) = channel_sink();
    thread
        .region_start(
            item_a,
            asset(10),
            &src_a,
            CHANGED_REGION_START,
            true,
            sink_a,
            test_routing(),
        )
        .unwrap();
    thread
        .region_start(
            item_b,
            asset(11),
            &src_b,
            CHANGED_REGION_START,
            true,
            sink_b,
            test_routing(),
        )
        .unwrap();

    let saved = thread.save_scripts().unwrap();
    assert_eq!(saved.len(), 2, "both held scripts are saved");
    let items: Vec<Uuid> = saved.iter().map(|s| s.item).collect();
    let mut sorted = items.clone();
    sorted.sort();
    assert_eq!(items, sorted, "the saved scripts come back sorted by item");
    assert!(
        saved.iter().all(|s| !s.state.is_empty()),
        "each payload is not empty"
    );
    assert_ne!(
        saved[0].state, saved[1].state,
        "the two payloads carry the scripts' own stacks"
    );

    // Each restores onto its own source and keeps its own handler and local.
    let item_a2 = Uuid::from_u128(0x28604);
    let item_b2 = Uuid::from_u128(0x28605);
    let payload_a = saved.iter().find(|s| s.item == item_a).unwrap();
    let payload_b = saved.iter().find(|s| s.item == item_b).unwrap();

    let (sink_a2, notes_a2) = channel_sink();
    let (sink_b2, notes_b2) = channel_sink();
    thread
        .restore_script(item_a2, asset(2), &src_a, &payload_a.state, sink_a2)
        .unwrap();
    thread
        .restore_script(item_b2, asset(3), &src_b, &payload_b.state, sink_b2)
        .unwrap();

    wait_finished(&thread, item_a2);
    wait_finished(&thread, item_b2);
    let says_a = says_then_settle(&notes_a2, 1);
    let says_b = says_then_settle(&notes_b2, 1);
    assert_eq!(
        says_a[0].message,
        b"101".to_vec(),
        "the first payload resumes with its own local"
    );
    assert_eq!(
        says_b[0].message,
        b"202".to_vec(),
        "the second payload resumes with its own local"
    );

    thread.stop().unwrap();
}

/// A save submitted while the thread is actively driving a long script is
/// taken at a drive boundary and restores cleanly.
///
/// The script thread takes commands between passes of its scheduler loop, so
/// this save — submitted at once, racing the loop's drives — is read from a
/// resting script. The ordering is the loop's own and is not what this test
/// forces: the shim's in-execution guard is a backstop for a mid-call save
/// that the loop already rules out, and no test here can drive it. What this
/// test proves is the consistency the real path produces — the payload
/// restores, the restored session is held, and both the original and the
/// restored script reach rest without a fault.
#[test]
fn a_save_while_the_thread_is_busy_restores_cleanly() {
    let src = source(
        "{ integer i; integer n; for (i = 0; i < 20000000; i++) { n += i; } llSay(0, \"done\"); }",
    );
    let mut thread = ScriptThread::start().unwrap();
    let item = Uuid::from_u128(0x28606);
    let (sink, notes) = channel_sink();
    thread
        .region_start(
            item,
            asset(12),
            &src,
            CHANGED_REGION_START,
            true,
            sink,
            test_routing(),
        )
        .unwrap();

    // Submitted at once, so it races the scheduler's drives.
    let saved = thread.save_scripts().unwrap();
    assert_eq!(saved.len(), 1, "the held script is saved");
    assert!(!saved[0].state.is_empty(), "the payload is not empty");

    let item2 = Uuid::from_u128(0x28607);
    let (sink2, notes2) = channel_sink();
    thread
        .restore_script(item2, asset(4), &src, &saved[0].state, sink2)
        .unwrap();
    assert!(
        thread.region_state(item2).unwrap().is_some(),
        "the restored session is held"
    );

    // Both the original and the restored session reach rest without a fault.
    let held = wait_finished(&thread, item);
    assert!(held.finished, "the original finishes");
    let held2 = wait_finished(&thread, item2);
    assert!(held2.finished, "the restored session finishes");

    // Drain both sinks; a fault would panic here, which is the point.
    let _ = says_then_settle(&notes, 1);
    let _ = says_then_settle(&notes2, 1);

    thread.stop().unwrap();
}

/// A restored item takes the item's place in the held set: a second restore
/// of a held item is refused as the held item, and the same payload restores
/// onto an item the thread does not hold.
#[test]
fn restore_refuses_an_item_already_held() {
    let src = source("{ llSay(0, \"once\"); }");
    let mut thread = ScriptThread::start().unwrap();
    let item = Uuid::from_u128(0x28608);
    let (sink, _notes) = channel_sink();
    thread
        .region_start(
            item,
            asset(13),
            &src,
            CHANGED_REGION_START,
            true,
            sink,
            test_routing(),
        )
        .unwrap();
    let saved = thread.save_scripts().unwrap();

    let (sink2, _notes2) = channel_sink();
    let error = thread
        .restore_script(item, asset(5), &src, &saved[0].state, sink2)
        .expect_err("the held item's restore is refused");
    assert_eq!(
        error,
        ScheduleError::Engine("the item is already held on the script thread".to_owned()),
        "the refusal is the held-item one, not an unrelated failure"
    );

    // The positive control: the same payload onto an item the thread does not
    // hold restores, so the refusal above is about the held item and not the
    // payload.
    let other = Uuid::from_u128(0x2860a);
    let (sink3, _notes3) = channel_sink();
    thread
        .restore_script(other, asset(6), &src, &saved[0].state, sink3)
        .expect("an item the thread does not hold restores");

    thread.stop().unwrap();
}

/// Both buffers are bounded before the bytes are copied, on their limit ids.
#[test]
fn restore_refuses_a_source_or_state_past_its_cap() {
    let mut thread = ScriptThread::start().unwrap();
    let item = Uuid::from_u128(0x28609);
    let state = vec![0u8; 16];

    let long_source = vec![b'x'; 1_048_577];
    let error = thread
        .restore_script(item, asset(7), &long_source, &state, channel_sink().0)
        .expect_err("the source is past the chunk cap");
    assert_eq!(
        error,
        ScheduleError::Chunk,
        "the source refusal is the chunk cap"
    );

    let long_state = vec![0u8; STATE_BYTES as usize + 1];
    let error = thread
        .restore_script(item, asset(8), b"default {}", &long_state, channel_sink().0)
        .expect_err("the state is past the cap");
    assert_eq!(
        error,
        ScheduleError::Saved,
        "the state refusal is the saved cap"
    );

    thread.stop().unwrap();
}

/// The payload's bytes with their u32 memory-limit field set to `limit`,
/// the layout walk validated: the two `EXEC` fingerprints and their zero
/// required-features words, then the core section's u32 length, the f32
/// sleep and the u32 limit — the order `Script::restoreState` reads
/// (`Executor/src/Script.cpp` 726 at the pin). A payload that is not this
/// layout fails here rather than patching the wrong bytes.
fn with_memory_limit(payload: &[u8], limit: u32) -> Vec<u8> {
    assert_eq!(&payload[0..4], b"EXEC", "the base fingerprint tag");
    assert_eq!(&payload[20..24], b"EXEC", "the concrete fingerprint tag");
    assert_eq!(payload[12..20], [0u8; 8], "the base required features");
    assert_eq!(payload[32..40], [0u8; 8], "the concrete required features");
    let core_len = usize::try_from(u32::from_le_bytes(payload[40..44].try_into().unwrap()))
        .expect("a length fits a usize");
    assert!(
        44 + core_len <= payload.len() && 52 <= 44 + core_len,
        "the memory-limit field is inside the core section"
    );
    let mut out = payload.to_vec();
    out[48..52].copy_from_slice(&limit.to_le_bytes());
    out
}

/// The `script.restored-memory` refusal count in this process's diag.
fn restored_memory_refusals() -> u64 {
    const PREFIX: &str =
        "ferroan_limit_hits_total{limit=\"script.restored-memory\",action=\"refuse\"}";
    ferroan_diag::metrics()
        .lines()
        .find_map(|line| line.strip_prefix(PREFIX))
        .and_then(|rest| rest.trim().parse().ok())
        .unwrap_or(0)
}

/// A restored payload whose memory limit is above the engine default is
/// refused on `script.restored-memory`, on the real path: the engine's
/// `restoreState` applies the payload's own limit, and the restore entry
/// refuses the session before it is held. The same payload with its own
/// limit restores, so the refusal is the limit and not the patch.
#[test]
fn restore_refuses_a_payload_above_the_default_memory_limit() {
    let src = source("{ llSay(0, \"once\"); }");
    let mut thread = ScriptThread::start().unwrap();
    let item = Uuid::from_u128(0x2860b);
    let (sink, _notes) = channel_sink();
    thread
        .region_start(
            item,
            asset(14),
            &src,
            CHANGED_REGION_START,
            true,
            sink,
            test_routing(),
        )
        .unwrap();
    let saved = thread.save_scripts().unwrap();
    assert_eq!(saved.len(), 1, "the held script is saved");

    let before = restored_memory_refusals();
    let raised_limit = DEFAULT_MEMORY_LIMIT as u32 * 2;
    let raised = with_memory_limit(&saved[0].state, raised_limit);
    let item2 = Uuid::from_u128(0x2860c);
    let (sink2, _notes2) = channel_sink();
    let error = thread
        .restore_script(item2, asset(15), &src, &raised, sink2)
        .expect_err("the payload's limit is above the default");
    assert_eq!(
        error,
        ScheduleError::MemoryLimit,
        "the refusal is the memory-limit one, not an unrelated failure"
    );
    assert_eq!(
        restored_memory_refusals(),
        before + 1,
        "the refusal reports on script.restored-memory"
    );
    assert!(
        ferroan_diag::render().contains(&format!(
            "limit script.restored-memory hard refuse configured={DEFAULT_MEMORY_LIMIT} observed={raised_limit}"
        )),
        "the readout reports the payload's own limit"
    );
    assert!(
        thread.region_state(item2).unwrap().is_none(),
        "the refused session is not held"
    );

    // The positive control: the same payload with its own limit restores.
    let item3 = Uuid::from_u128(0x2860d);
    let (sink3, _notes3) = channel_sink();
    thread
        .restore_script(item3, asset(16), &src, &saved[0].state, sink3)
        .expect("the payload with the default limit restores");
    assert!(
        thread.region_state(item3).unwrap().is_some(),
        "the restored session is held"
    );

    thread.stop().unwrap();
}
