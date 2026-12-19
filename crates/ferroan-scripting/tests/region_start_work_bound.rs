// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT

//! The region-start drive's work bound, bracketed from both sides (Q630a):
//! one source shape at two fixed iteration counts, the first finishing
//! inside the drive's budget and the second outrunning it. The drive's bound
//! is interpreter work on the engine's work clock — `REGION_START_SLICES`
//! slices, each a window of `kRegionStartWorkQuanta` work-clock reads
//! (`crates/ferroan-scripting/src/executor.cpp`) — and a bound is only
//! pinned by a test that fails when it moves, in either direction.
//!
//! The suite had one side of that bracket before this file. Every replay
//! (`region_trace.rs`, `notecard_answer.rs`, the colour and animation
//! replays in `ferroan-scene`) finishes its start inside the budget, so the
//! budget's floor is held above the heaviest recorded start — 1,092 reads
//! per drive, measured with the engine instrumented to print its own clock
//! (`docs/found/Q630a.md`) — and `url_bounds.rs`
//! `a_url_handler_cut_by_the_slice_cap_resumes_on_a_later_drive` holds the
//! ceiling below its 2,000,000-iteration loop. Nothing between those two
//! ends, so a window shrunk several-fold, a slice count halved, or the
//! clock's step doubled or zeroed left every one of them green: the
//! measured figures leave the product `windows x reads-per-window` pinned
//! only to somewhere above 1,092 and below 2,000,003 reads. This file puts
//! the two ends of the bracket within 1.5x of each other on one source, so
//! the product cannot move much in either direction without a red.
//!
//! The pin's side of the bound, at Pin10 `7dbaf74dd6`
//! (`Source/Phlox.ScriptEngine/PhloxExecutionScheduler.cs`): `DoTimeslices`
//! gives each script `SCRIPT_TIMESLICE` 8 interpreter ticks a pass and takes
//! `INSTRUCTION_FREQUENCY` 48 ticks across the pass (66-69, 1406-1432), and
//! its region-start path never turns a slow slice into a punishment — it
//! adds the slice's elapsed milliseconds to the instance's execution time
//! and logs a warning past `SLOW_THRESH_MS` 250 (1470-1474). A tick is a
//! count of interpreter work, so the pin's bound does not move with the
//! host's speed either; the wall-clock figure it keeps is a log line, not a
//! budget. The pin's recorded `long-start` scenario
//! (`fixtures/region-trace/trace.txt` 38-42, written by
//! `tools/region-trace-oracle` from the pin's own scheduler harness) runs
//! this file's loop shape at 200,000 iterations and records `said 0:done`,
//! `said 1:1024` and `finished yes`: the pin finishes the same source across
//! passes, and so does Ferroan, with the work of the drives it did not
//! finish going back on the run queue rather than being lost. That end state
//! is the second half of what this test asserts.
//!
//! The iteration counts below are written absolutely, as `url_bounds.rs`
//! writes its depth and its body cap: a test that read the engine's own
//! constants would pass with a changed bound.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::sync::mpsc;
use std::time::{Duration, Instant};

use ferroan_scripting::{
    CHANGED_REGION_START, EngineLayout, HostSay, RegionNote, RegionSink, ScriptThread, StartRouting,
};
use uuid::Uuid;

const WAIT: Duration = Duration::from_secs(30);
const SETTLE: Duration = Duration::from_millis(200);

/// The two iteration counts of the one source, and what was measured for
/// them at the tip this test was written on (18 Dec 2026, the same shape as
/// `UNDER_BUDGET`'s loop, the drive's first answer read once per count):
///
/// | iterations | first drive            | `script.region-start-slices` |
/// | ---------- | ---------------------- | ---------------------------- |
/// | 44,000     | finished, one say      | no hit                       |
/// | 48,000     | finished, one say      | no hit                       |
/// | **50,000** | **finished, one say**  | **no hit**                   |
/// | 57,000     | finished, one say      | no hit                       |
/// | 58,000     | cut, no say            | one hit                      |
/// | 72,000     | cut, no say            | one hit                      |
/// | **80,000** | **cut, no say**        | **one hit**                  |
///
/// The cut boundary of this loop shape is therefore between 57,000 and
/// 58,000 iterations. The drive allows 8 windows of 8,192 work-clock reads
/// (`docs/limits/script.region-start-slices.md`), so this loop spends a
/// little over one read an iteration and the boundary is not the budget
/// divided evenly; what the two counts below pin is that product.
/// `UNDER_BUDGET` sits 12 percent under the boundary and
/// `OVER_BUDGET` 25 percent over it, so the pair reddens on a window
/// shrunk by more than about 1.2x, a window grown by more than about 1.4x,
/// a slice count halved or doubled, and a clock step of 0.0 (the window
/// would never end, the over count would finish and its `!finished`
/// assertion would fail) or of 2.0 (the budget halves in iterations, the
/// under count is cut). The margins are the reason neither count sits on
/// the boundary itself: a figure that close would flip on any change to
/// the compiled loop's safepoint density rather than on the bound.
const UNDER_BUDGET: usize = 50_000;
const OVER_BUDGET: usize = 72_000;
/// The measured cut boundary of this loop shape, kept here so the two
/// constants above can be read against it. Not asserted: the boundary is a
/// property of the compiled loop and the engine's safepoint placement, and
/// the two counts are what the bound turns on.
const MEASURED_CUT_BOUNDARY: usize = 57_000;

/// The one source both counts run: the pin's `long-start` loop shape
/// (`fixtures/region-trace/trace.txt` 38-42) with the changed handler
/// dropped, so the drive's first answer carries this loop alone.
fn loop_source(iterations: usize) -> String {
    format!(
        "default\n{{\n    state_entry()\n    {{\n        integer i;\n        integer n;\n        \
         for (i = 0; i < {iterations}; i++)\n        {{\n            n += i;\n        }}\n        \
         llSay(0, \"done\");\n    }}\n}}\n"
    )
}

fn routing() -> StartRouting {
    StartRouting {
        object: Uuid::nil(),
        flags: 0,
        layout: EngineLayout::from_region("InWorldz.Phlox", true, true),
    }
}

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
            // The drive's event trace: this test reads the says.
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

/// The hits of one limit id under one action, counted from the diag metrics
/// as `url_bounds.rs` counts its refusals.
fn hit_count(id: &str, action: &str) -> u64 {
    let prefix = format!("ferroan_limit_hits_total{{limit=\"{id}\",action=\"{action}\"}} ");
    ferroan_diag::metrics()
        .lines()
        .find_map(|line| line.strip_prefix(&prefix))
        .and_then(|count| count.trim().parse().ok())
        .unwrap_or(0)
}

/// The held session's finished flag, waited out: the queue drains across
/// drives, and a cut start's remainder is driven by the thread's own loop.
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
        assert!(
            Instant::now() < until,
            "the session never finished, so the cut start's work was lost"
        );
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// One source, two iteration counts, one drive each: the count under the
/// drive's budget finishes inside it and reports no delay, and the count
/// over it is cut with the handler still in flight, reports the bound's own
/// readout, and reaches the pin's recorded end state on a later drive.
///
/// Both halves are needed. The under half is what a window shrunk below the
/// heaviest recorded start would fail — a drive cut at 50,000 iterations
/// answers `finished` false where the pin's own light start answers true —
/// and it is the half that says the bound is not so tight it cuts ordinary
/// work. The over half is what a window grown past the loop, a slice count
/// raised, or a clock step of 0.0 would fail: with no bound firing, the
/// handler runs to its end inside the first drive and `!start.finished`
/// reddens. Neither half can pass by the drive doing nothing: the under
/// half needs the say to arrive, and the over half needs the delay readout
/// to appear, and the two together need the budget to sit between them.
#[test]
fn the_drive_budget_brackets_the_work_window() {
    let id = ferroan_diag::SCRIPT_REGION_START_SLICES;
    let before = hit_count(id, "delay");

    // The count under the budget: one drive, the loop whole, the say from
    // the handler, and no report of the bound.
    let mut thread = ScriptThread::start().expect("the script thread starts");
    let (sink, notes) = channel_sink();
    let item = Uuid::from_u128(0x630_BBBB_0000_0000_0000_0000_00B1);
    let under = thread
        .region_start(
            item,
            Uuid::from_u128(0x630_BBBB_0000_0000_0000_0000_00A1),
            loop_source(UNDER_BUDGET).as_bytes(),
            CHANGED_REGION_START,
            true,
            sink,
            routing(),
            None,
        )
        .expect("the start is admitted");
    assert!(
        under.ran_state_entry,
        "the {UNDER_BUDGET}-iteration start did not run its state_entry to its end"
    );
    assert!(
        under.finished,
        "the {UNDER_BUDGET}-iteration start was cut, so the drive's budget is below \
         {MEASURED_CUT_BOUNDARY} iterations of this loop"
    );
    assert_eq!(under.sleep, 0.0, "nothing parked the light start");
    assert!(
        !under.says_truncated,
        "the light start's outbox stopped at a cap"
    );
    assert_eq!(
        hit_count(id, "delay"),
        before,
        "a start that finished inside the budget reported the bound's delay"
    );
    let says = says_then_settle(&notes, 1);
    assert_eq!(says.len(), 1, "the light start said one line");
    assert_eq!(
        &says[0].message, b"done",
        "the light start's say is the handler's, after the loop"
    );
    thread.stop().expect("the thread stops");

    // The count over the budget: the drive's windows end with the handler
    // still in flight, so the first answer carries no say and no park, and
    // the bound reports its own id once for the drive.
    let mut thread = ScriptThread::start().expect("the script thread starts");
    let (sink, notes) = channel_sink();
    let item = Uuid::from_u128(0x630_BBBB_0000_0000_0000_0000_00B2);
    let over = thread
        .region_start(
            item,
            Uuid::from_u128(0x630_BBBB_0000_0000_0000_0000_00A2),
            loop_source(OVER_BUDGET).as_bytes(),
            CHANGED_REGION_START,
            true,
            sink,
            routing(),
            None,
        )
        .expect("the start is admitted");
    assert!(
        !over.finished,
        "the {OVER_BUDGET}-iteration start finished inside the drive, so the bound no \
         longer cuts the work it exists for"
    );
    assert!(
        !over.ran_state_entry,
        "the over-budget start's state_entry ran to its end, which the cut contradicts"
    );
    assert_eq!(
        over.sleep, 0.0,
        "the drive parked on a sleep: the bound ended it, so nothing wrote a sleep"
    );
    assert!(
        over.says.is_empty(),
        "the cut drive reported the handler's say, which only a finished loop makes"
    );
    // At least one, not an exact count: the count is the number of drives
    // the bound cut, which follows from the budget and not from the bound's
    // existence. What the assertion proves is that the bound reports through
    // its own id rather than ending a drive silently (AGENTS.md section 6).
    assert!(
        hit_count(id, "delay") > before,
        "the cut drive reported no {} delay",
        id
    );

    // The pin's end state for the same source (`fixtures/region-trace/trace.txt`
    // 38-42, `said 0:done` and `finished yes`): the work the drive did not
    // finish goes back on the run queue, and a later drive completes the
    // loop and says. Nothing is lost by the bound.
    let says = says_then_settle(&notes, 1);
    assert_eq!(
        &says[0].message, b"done",
        "the handler's say arrived on a later drive, after the bound cut the first"
    );
    wait_finished(&mut thread, item);
    thread.stop().expect("the thread stops");
}
