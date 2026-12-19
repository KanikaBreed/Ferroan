// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT

//! Q375 (P4.F3.11) the notecard answer's pause — a value answer that
//! carries the pin's `ShoutError` and `ScriptSleep` with it
//! (`SceneAnswer::ValueDelayed`), the shape the notecard readers' frame
//! handler answers with. What this pins is the transport: the shout is
//! spoken on DEBUG_CHANNEL inside the call, before the answer's value
//! reaches the script, and the sleep is left on the session with the pin's
//! `ScriptSleep` replacement semantics (`LSLSystemAPI.cs` 241-252 at
//! Pin10 — it replaces `NextWakeup`, so the sleep is written, not added).
//! The control answers the same call with a plain `Value`: no shout, no
//! sleep — the pause fields are the answer's, not the call's.
//!
//! The answer's key rides the KEY answer's own representation: the frame
//! answers the reader's key as its canonical text — the shape Q443's send
//! answer carries — the push interns it as the engine's compact key, and
//! the script's `(string)` renders it back to the same text, which the
//! script says and this test compares byte for byte. The sleep suspends the
//! handler where the pin's does — `Sleeps.cs`'s notecard section ends each
//! handler in the pause and reads the script suspended — and the handler's
//! rest runs when the sleep is served: what this test reads is that the
//! call returned the key to the resumed handler, and that a plain answer
//! suspends nothing.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::sync::Arc;
use std::sync::mpsc::{self, Receiver};
use std::time::{Duration, Instant};

use ferroan_scripting::scene_ids::SCENE_GET_NOTECARD_LINE;
use ferroan_scripting::{
    CHANGED_REGION_START, DEBUG_CHANNEL, EngineLayout, RegionNote, RegionSink, RunState,
    SceneAnswer, SceneBridge, SceneCall, SceneValue, ScriptThread, SessionState, StartRouting,
};
use uuid::Uuid;

/// The frozen clock's starting reading, nonzero as the timer recording
/// run's is, so every absolute reading proves itself against the offset.
const T0: u64 = 5_000;

/// The key the bridge answers with: its canonical text, the representation
/// the scene's KEY answers carry (Q443's send answer), non-nil.
const QUERY_KEY: &str = "00000000-0000-0000-0000-000000000375";

/// The shout text the frame handler answers for the pin's failed fetch —
/// already cut and prefixed as the pin's `ShoutError` cuts and prefixes
/// it (`script_error_shout`), the transport carrying the text as-is.
const SHOUT: &str = "Script error: Notecard 'card' could not be found.";

/// The sleep the answer carries: the SL default's count miss the pin's
/// `NotecardCountSleep` leaves (`LSLSystemAPI.cs` 337-352 at Pin10).
const SLEEP_MS: u32 = 100;

/// How long [`Run::settle`] waits for the script thread's scheduler loop to
/// record the start's first-drive outcome, the bound `url_bounds.rs` and
/// `region_trace.rs` give their own waits for that same loop. The wait is a
/// bound on a failure, not a cost: a host that runs faster than the first
/// drive's windows settles on the first poll.
const SETTLE_WAIT: Duration = Duration::from_secs(20);

/// The script: asks for one line and reports the key the answer carried,
/// rendered back to its canonical text. The call ends the handler's work
/// for the pause's length: the pin's harness ends each of its notecard
/// handlers in the pause and reads the script "suspended" (`Sleeps.cs`
/// RunNotecardSection), the statements after the call running when the
/// sleep is served — the say below arrives at the wake, not at the call.
const SCRIPT: &str = r#"default
{
    state_entry()
    {
        key q = llGetNotecardLine("card", 0);
        if (q != NULL_KEY) {
            llSay(0, "asked " + (string)q);
        } else {
            llSay(0, "asked false");
        }
    }
}
"#;

/// The routing these starts carry: no stored choice, on a region with the
/// shipped ini's layout, as the timer recording run's start carries.
fn routing() -> StartRouting {
    StartRouting {
        object: Uuid::nil(),
        flags: 0,
        layout: EngineLayout::from_region("InWorldz.Phlox", true, true),
    }
}

/// The bridge answers the one call the script makes with the delayed
/// answer: the key, the sleep's milliseconds and the shout's text. Any
/// other call answers 0, which the script never sees.
struct NotecardBridge;

impl SceneBridge for NotecardBridge {
    fn call(&self, call: SceneCall) -> SceneAnswer {
        if call.func == SCENE_GET_NOTECARD_LINE {
            SceneAnswer::ValueDelayed {
                value: SceneValue::Key(QUERY_KEY.as_bytes().to_vec()),
                sleep_ms: SLEEP_MS,
                shout: Some(SHOUT.to_string()),
            }
        } else {
            SceneAnswer::Value(SceneValue::Int(0))
        }
    }
}

/// The control's bridge: the same key as a plain `Value` answer, which
/// carries no pause fields at all.
struct PlainBridge;

impl SceneBridge for PlainBridge {
    fn call(&self, call: SceneCall) -> SceneAnswer {
        if call.func == SCENE_GET_NOTECARD_LINE {
            SceneAnswer::Value(SceneValue::Key(QUERY_KEY.as_bytes().to_vec()))
        } else {
            SceneAnswer::Value(SceneValue::Int(0))
        }
    }
}

/// One run: the thread, its sink, the frozen clock's reading the run
/// stands at, and the notes collected so far. Every command that can
/// drive a session is synchronous, and the drive hands its notes over
/// before its reply, so the notes of a drain are all in the channel when
/// the drain returns — as in the timer recording run's harness. The
/// exception is the start's own first drive, which [`Run::settle`] waits
/// out: a drive is bounded by interpreter work (`script.region-start-slices`,
/// work-bounded since Q630a), and a start whose work outruns the drive's
/// budget leaves the handler mid-flight and the script thread's scheduler
/// loop drives the rest on its own.
struct Run {
    thread: ScriptThread,
    notes: Receiver<RegionNote>,
    item: Uuid,
    now: u64,
    says: Vec<(i32, String)>,
    ran: Vec<String>,
}

impl Run {
    /// The start: the frozen clock at `T0` and the script started, its
    /// state_entry running inside the call.
    fn start(tag: u128, bridge: Arc<dyn SceneBridge>) -> Run {
        let thread = ScriptThread::start().expect("the script thread starts");
        thread
            .set_scene_bridge(bridge)
            .expect("the bridge installs");
        thread
            .set_region_clock(Some(T0))
            .expect("the clock freezes");
        let (tx, rx) = mpsc::channel::<RegionNote>();
        let sink: RegionSink = Box::new(move |note| {
            let _ = tx.send(note);
        });
        let item = Uuid::from_u128(tag);
        let asset = Uuid::from_u128(tag.wrapping_add(0x0090_0000));
        thread
            .region_start(
                item,
                asset,
                SCRIPT.as_bytes(),
                CHANGED_REGION_START,
                true,
                sink,
                routing(),
                None,
            )
            .expect("the start is accepted");
        Run {
            thread,
            notes: rx,
            item,
            now: T0,
            says: Vec::new(),
            ran: Vec::new(),
        }
    }

    /// The pump: drain the scheduler at the current reading and read the
    /// state back. The drain must converge.
    fn pump(&mut self) -> SessionState {
        let report = self
            .thread
            .set_region_clock(Some(self.now))
            .expect("the pump runs");
        assert!(!report.capped, "the drain hit a cap");
        self.thread
            .session_state(self.item)
            .expect("the state reads")
            .expect("the session is held")
    }

    /// The frozen clock to `now`, and the pump at it.
    fn step_to(&mut self, now: u64) -> SessionState {
        self.now = now;
        self.pump()
    }

    /// The notes the sink was handed so far, collected in arrival order.
    fn drain(&mut self) {
        while let Ok(note) = self.notes.try_recv() {
            match note {
                RegionNote::Says(s) => {
                    for say in s {
                        self.says.push((
                            say.channel,
                            String::from_utf8(say.message).expect("the says are text"),
                        ));
                    }
                }
                RegionNote::Ran(ran) => {
                    // Q245 gave the trace its second field, whether the event
                    // ran or the pin dropped it. This run asserts the names the
                    // pin's own trace spells and nothing else, so it reads the
                    // first field and leaves the second to the rows that do
                    // assert it (`reset_run.rs`, `timer_run.rs`).
                    for (event, _ran_or_dropped) in ran {
                        self.ran.push(format!("{event}"));
                    }
                }
                other => panic!("the session handed {other:?}"),
            }
        }
    }

    /// The bounded wait for the start's first-drive outcome, the shape
    /// `url_bounds.rs` and `region_trace.rs` give their own starts. The
    /// first drive runs at most `REGION_START_SLICES` windows of interpreter
    /// work (`executor.rs`, work-bounded since Q630a), and a start whose work
    /// outruns that budget can leave the handler mid-flight; the rest then
    /// goes back on the run queue for the script thread's own scheduler loop
    /// to drive (`thread.rs`'s module doc), and that loop hands the later
    /// drives' notes over on its own thread. A single `try_recv` pass reads
    /// the channel before they land, which is the loaded-host red this wait
    /// removes. Settled reads the held record the way those waits read it:
    /// the start finished, or a sleep or a park holds it — what the first
    /// drive's answer leaves either way. The completing drive hands its
    /// notes over before the held record takes that state, so the drain
    /// beside each poll collects them.
    fn settle(&mut self) {
        let until = Instant::now() + SETTLE_WAIT;
        loop {
            let state = self
                .thread
                .region_state(self.item)
                .expect("the state reads")
                .expect("the session is held");
            self.drain();
            if state.finished || state.sleep > 0.0 || state.paused {
                return;
            }
            assert!(
                Instant::now() < until,
                "the start never settled after its first drive: {state:?}"
            );
            std::thread::sleep(Duration::from_millis(5));
        }
    }
}

/// The delayed answer: the shout is spoken on DEBUG_CHANNEL inside the
/// call and the session sleeps exactly the milliseconds the answer names —
/// the handler suspended at the pause as the pin's is, the say and the
/// completion arriving when the sleep is served: asleep one millisecond
/// before that wake, waiting again at it with the handler's rest run and
/// nothing left on the heap.
#[test]
fn a_delayed_answer_speaks_its_shout_and_leaves_the_sleep_it_names() {
    let mut run = Run::start(0x0375_0001, Arc::new(NotecardBridge));
    run.settle();
    assert_eq!(
        run.says,
        vec![(DEBUG_CHANNEL, SHOUT.to_string())],
        "the shout the answer carries is not the one spoken at the call"
    );
    assert!(
        run.ran.is_empty(),
        "the suspended handler completed: {:?}",
        run.ran
    );
    let state = run
        .thread
        .session_state(run.item)
        .expect("the state reads")
        .expect("the session is held");
    assert_eq!(
        state.runstate,
        RunState::Sleeping,
        "the answer's sleep did not park the session"
    );
    assert_eq!(
        state.wake,
        Some(T0 + u64::from(SLEEP_MS)),
        "the wake is not the answer's sleep past the frozen reading"
    );

    let state = run.step_to(T0 + u64::from(SLEEP_MS) - 1);
    assert_eq!(
        state.runstate,
        RunState::Sleeping,
        "the session woke before its sleep's end"
    );
    run.drain();
    assert!(
        run.says.len() == 1 && run.ran.is_empty(),
        "the suspended handler ran before its wake: {:?} {:?}",
        run.says,
        run.ran
    );

    let state = run.step_to(T0 + u64::from(SLEEP_MS));
    assert_eq!(
        state.runstate,
        RunState::Waiting,
        "the session did not wake at its sleep's end"
    );
    assert_eq!(
        state.wake, None,
        "the woken session left a wake on the heap"
    );
    run.drain();
    assert_eq!(
        run.says,
        vec![
            (DEBUG_CHANNEL, SHOUT.to_string()),
            (0, format!("asked {QUERY_KEY}")),
        ],
        "the resumed handler did not report the key the answer carried"
    );
    assert_eq!(
        run.ran,
        vec!["STATE_ENTRY".to_string()],
        "the resumed handler did not complete"
    );
    run.thread.stop().expect("the thread stops");
}

/// The control: a plain `Value` answer carries no pause — no shout is
/// spoken, the handler runs to completion (inside the start's own call on a
/// host that runs faster than its first drive's windows; [`Run::settle`]
/// waits the scheduler loop's rest out when one does not), and the session
/// never sleeps: waiting before and after the reading where a misapplied
/// sleep would have parked it.
#[test]
fn a_plain_value_answer_carries_no_pause() {
    let mut run = Run::start(0x0375_0002, Arc::new(PlainBridge));
    run.settle();
    assert_eq!(
        run.says,
        vec![(0, format!("asked {QUERY_KEY}"))],
        "the plain answer spoke a shout only the delayed answer's field carries"
    );
    assert_eq!(
        run.ran,
        vec!["STATE_ENTRY".to_string()],
        "the plain answer's handler did not complete"
    );
    let state = run
        .thread
        .session_state(run.item)
        .expect("the state reads")
        .expect("the session is held");
    assert_eq!(
        state.runstate,
        RunState::Waiting,
        "the plain answer left the session asleep"
    );
    assert_eq!(state.wake, None, "the plain answer left a wake on the heap");
    let state = run.step_to(T0 + u64::from(SLEEP_MS));
    assert_eq!(
        state.runstate,
        RunState::Waiting,
        "the session slept past where a misapplied sleep would have woken it"
    );
    assert_eq!(state.wake, None, "the session left a wake on the heap");
    run.drain();
    assert_eq!(
        run.says.len(),
        1,
        "the plain answer's session said more after its wake: {:?}",
        run.says
    );
    run.thread.stop().expect("the thread stops");
}
