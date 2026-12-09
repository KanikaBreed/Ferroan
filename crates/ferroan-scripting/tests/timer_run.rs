// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT

//! Q240 (P4.6) Timers: the recording's run on Ferroan, the row's pass rule.
//!
//! `fixtures/script-oracle/timers.txt` is the SchedulerHarness recording
//! (P4.19b): a real Phlox engine at the pin ran
//! `fixtures/script-oracle/timers.lsl` on a frozen clock moved by hand. Its
//! four sections — floor, stop, queued, replace — record the timer facts
//! from the engine's own state: the applied interval, the timer handle
//! count, the armed-at reading, the scheduler's earliest sleep-heap wake,
//! the posted queue as a phrase, the clock steps the frozen clock made, the
//! event trace, the said lines, and the section's closing queue and run
//! state.
//!
//! This test runs the same script on the script thread's bound engine under
//! the same stimuli and clock steps, and compares every recorded line with
//! the live state. The harness's chat drives (channel 7) post through
//! [`ScriptThread::post_listen`], the seam the region's chat delivery will
//! use once the wiring rows land; the harness's frozen clock and pump are
//! [`ScriptThread::set_region_clock`]'s freeze and drain; the harness's
//! engine read-backs are [`ScriptThread::session_state`]. The recording's
//! numbers are offsets from its section's frozen reading (t0); this run
//! freezes at [`T0`], a nonzero reading, so every offset compares against
//! `T0 + offset` and an implementation that confused the reading with an
//! offset fails.
//!
//! The expected values are the recording, not the C# lines the plan cites.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::sync::mpsc::{self, Receiver};

use ferroan_scripting::{
    CHANGED_REGION_START, EngineLayout, MIN_TIMER_INTERVAL_SECONDS, RegionNote, RegionSink,
    RunState, ScriptThread, SessionState, StartRouting,
};
use sha2::{Digest, Sha256};
use uuid::Uuid;

// The engine's timer floor the recording reads (`floor 0.1`), compiled in
// as a constant assertion: the run clamps at this constant, and the
// recording's floor is its reading.
const _: () = assert!(
    MIN_TIMER_INTERVAL_SECONDS == 0.1f32,
    "the engine's timer floor moved off the recording's"
);

const RECORDING: &str = include_str!("../../../fixtures/script-oracle/timers.txt");
const SCRIPT: &str = include_str!("../../../fixtures/script-oracle/timers.lsl");

/// The frozen clock's reading a section starts at. The recording's sections
/// start at their own harness reading (t0) and record offsets from it; the
/// run freezes here instead, nonzero, so the offsets prove themselves.
const T0: u64 = 5_000;

/// The driving channel the recording's chat lines ride (timers.lsl listens
/// on 7) and the sender name the harness's `Drive` uses.
const CHANNEL: i32 = 7;
const DRIVER: &[u8] = b"tester";
const DRIVER_KEY: [u8; 16] = [0x74; 16];

/// The routing these starts carry: no stored choice, on a region with the
/// shipped ini's layout (Phlox the default, both engines loaded). The
/// recording's script carries no `//YEngine:` header, so the routing never
/// decides anything here — it is the region's engine layout the pin's
/// `SceneObjectPartInventory.CreateScriptInstance` start resolves against.
fn routing() -> StartRouting {
    StartRouting {
        object: Uuid::nil(),
        flags: 0,
        layout: EngineLayout::from_region("InWorldz.Phlox", true, true),
    }
}

fn sha256_hex(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

/// One recorded arm or stop observation: the interval read-back, the handle
/// count and the wake offset (`None` for `none`).
#[derive(Debug)]
struct Arm {
    interval: i64,
    handles: i64,
    wake: Option<u64>,
}

/// One recorded clock-step observation: its name (`step`, `deliver` or
/// `rearm`), the elapsed offset, the tick count, the handle count, the queue
/// phrase, the wake offset, the armed-at offset and the interval read-back
/// (the rearm line only).
#[derive(Debug)]
struct Step {
    name: String,
    elapsed: u64,
    ticks: i64,
    handles: i64,
    queue: String,
    wake: Option<u64>,
    armed_at: Option<u64>,
    interval: Option<i64>,
}

/// One recorded section: its name, the engine floor it read, and every
/// observation, trace and closing line it holds, in the recorded order.
#[derive(Debug)]
struct Part {
    name: String,
    floor: Option<String>,
    armed: Vec<Arm>,
    stopped: Vec<Arm>,
    steps: Vec<Step>,
    events: Vec<String>,
    said: Vec<String>,
    queue: String,
    runstate: String,
}

/// The recorded run: its header and its four sections.
#[derive(Debug)]
struct Recording {
    pin: String,
    engine: String,
    script: String,
    parts: Vec<Part>,
}

impl Recording {
    fn parse() -> Recording {
        let mut pin = None;
        let mut engine = None;
        let mut script = None;
        let mut parts: Vec<Part> = Vec::new();
        for line in RECORDING.lines() {
            let words: Vec<&str> = line.split(' ').collect();
            match words.as_slice() {
                ["pin", revision] => pin = Some(*revision),
                ["engine", name] => engine = Some(*name),
                ["script", hash] => script = Some(*hash),
                ["section", name] => parts.push(Part {
                    name: (*name).to_owned(),
                    floor: None,
                    armed: Vec::new(),
                    stopped: Vec::new(),
                    steps: Vec::new(),
                    events: Vec::new(),
                    said: Vec::new(),
                    queue: String::new(),
                    runstate: String::new(),
                }),
                [] => {}
                _ => {
                    let part = parts
                        .last_mut()
                        .unwrap_or_else(|| panic!("a line before the first section: {line}"));
                    match words.as_slice() {
                        ["floor", value] => part.floor = Some((*value).to_owned()),
                        ["armed", "interval", _, "handles", _, "wake", rest @ ..] => {
                            part.armed.push(arm(&words, rest));
                        }
                        ["stopped", "interval", _, "handles", _, "wake", rest @ ..] => {
                            part.stopped.push(arm(&words, rest));
                        }
                        ["step" | "deliver" | "rearm", elapsed, rest @ ..] => {
                            part.steps.push(step(line, words[0], elapsed, rest));
                        }
                        ["event", name, outcome] => {
                            part.events.push(format!("{name} {outcome}"));
                        }
                        ["said", rest @ ..] => part.said.push(rest.join(" ")),
                        ["queue", count] => part.queue = (*count).to_owned(),
                        ["runstate", state] => part.runstate = (*state).to_owned(),
                        _ => panic!("unknown line in timers.txt: {line}"),
                    }
                }
            }
        }
        Recording {
            pin: pin.expect("the recording names no pin").to_owned(),
            engine: engine.expect("the recording names no engine").to_owned(),
            script: script
                .expect("the recording names no script hash")
                .to_owned(),
            parts,
        }
    }

    fn part(&self, name: &str) -> &Part {
        self.parts
            .iter()
            .find(|part| part.name == name)
            .unwrap_or_else(|| panic!("the recording holds no {name} section"))
    }
}

fn arm(words: &[&str], rest: &[&str]) -> Arm {
    let (interval, _) = number(words, 2, "interval");
    let (handles, _) = number(words, 4, "handle count");
    let (wake, _) = wake(rest, 0);
    Arm {
        interval,
        handles,
        wake,
    }
}

fn step(line: &str, name: &str, elapsed: &str, rest: &[&str]) -> Step {
    let elapsed: u64 = elapsed
        .parse()
        .unwrap_or_else(|_| panic!("an elapsed that is not a number: {line}"));
    let at = rest
        .iter()
        .position(|word| *word == "ticks")
        .unwrap_or_else(|| panic!("a step with no ticks: {line}"));
    let (ticks, at) = number(rest, at + 1, "tick count");
    let at = rest
        .get(at)
        .and_then(|word| (*word == "handles").then_some(at))
        .unwrap_or_else(|| panic!("a step with no handle count: {line}"));
    let (handles, at) = number(rest, at + 1, "handle count");
    let at = rest
        .get(at)
        .and_then(|word| (*word == "queue").then_some(at))
        .unwrap_or_else(|| panic!("a step with no queue: {line}"));
    let queue_end = rest[at + 1..]
        .iter()
        .position(|word| *word == "wake")
        .map(|found| at + 1 + found)
        .unwrap_or_else(|| panic!("a step with no wake: {line}"));
    let queue = rest[at + 1..queue_end].join(" ");
    let (wake_at, mut at) = wake(rest, queue_end + 1);
    let mut armed_at = None;
    if rest.get(at).copied() == Some("armed-at") {
        let (value, next) = number(rest, at + 1, "armed-at");
        armed_at = Some(value as u64);
        at = next;
    }
    let mut interval = None;
    if rest.get(at).copied() == Some("interval") {
        let (value, next) = number(rest, at + 1, "interval");
        interval = Some(value);
        at = next;
    }
    assert_eq!(
        at,
        rest.len(),
        "a step line holds words after its fields: {line}"
    );
    Step {
        name: name.to_owned(),
        elapsed,
        ticks,
        handles,
        queue,
        wake: wake_at,
        armed_at,
        interval,
    }
}

/// The recorded wake phrase: `none` when the engine arms nothing, else the
/// offset in ms from the section's frozen-clock reading.
fn wake(words: &[&str], at: usize) -> (Option<u64>, usize) {
    match words.get(at) {
        Some(&"none") => (None, at + 1),
        _ => {
            let value = words
                .get(at)
                .and_then(|word| word.parse::<u64>().ok())
                .unwrap_or_else(|| panic!("a wake offset that is not none or a number"));
            (Some(value), at + 1)
        }
    }
}

fn number(words: &[&str], at: usize, what: &str) -> (i64, usize) {
    let value = words
        .get(at)
        .and_then(|word| word.parse::<i64>().ok())
        .unwrap_or_else(|| panic!("a {what} that is not a number"));
    (value, at + 1)
}

/// The queue as the harness's `QueueText` spells it: a count, and the event
/// types when any wait.
fn queue_phrase(queue: &[&'static str]) -> String {
    if queue.is_empty() {
        "0".to_owned()
    } else {
        format!("{} {}", queue.len(), queue.join(" "))
    }
}

/// One section's run: the thread, its sink, and the collected says and
/// events. Every command that can drive a session is synchronous, and the
/// drive hands its notes over before its reply, so the notes of a drain are
/// all in the channel when the drain returns.
struct Run {
    thread: ScriptThread,
    notes: Receiver<RegionNote>,
    item: Uuid,
    now: u64,
    said: Vec<String>,
    events: Vec<String>,
}

impl Run {
    /// The section's start: the frozen clock at [`T0`] and the recording's
    /// script started, as the harness rezzes the script and pumps until the
    /// entry says and the script waits.
    fn start(tag: u128) -> Run {
        let thread = ScriptThread::start().unwrap();
        let (tx, rx) = mpsc::channel::<RegionNote>();
        let sink: RegionSink = Box::new(move |note| {
            let _ = tx.send(note);
        });
        let item = Uuid::from_u128(tag);
        let asset = Uuid::from_u128(tag.wrapping_add(0x0090_0000));
        thread.set_region_clock(Some(T0)).unwrap();
        thread
            .region_start(
                item,
                asset,
                SCRIPT.as_bytes(),
                CHANGED_REGION_START,
                true,
                sink,
                routing(),
            )
            .unwrap();
        let mut run = Run {
            thread,
            notes: rx,
            item,
            now: T0,
            said: Vec::new(),
            events: Vec::new(),
        };
        run.drain_notes();
        assert!(
            run.said.iter().any(|line| line == "entry"),
            "the timer script never started: {:?}",
            run.said
        );
        let state = run
            .thread
            .session_state(item)
            .unwrap()
            .expect("the started session is held");
        assert_eq!(
            state.runstate,
            RunState::Waiting,
            "the started script does not wait"
        );
        run
    }

    /// One chat line on the driving channel, as the harness's `Drive` says
    /// it.
    fn drive(&self, message: &str) {
        self.thread
            .post_listen(self.item, CHANNEL, DRIVER, DRIVER_KEY, message.as_bytes())
            .unwrap();
    }

    /// The pump: drain the scheduler at the current reading and read the
    /// state back. The drain must converge — a capped drain would leave the
    /// comparison resting on a half-run session.
    fn pump(&mut self) -> SessionState {
        let report = self.thread.set_region_clock(Some(self.now)).unwrap();
        assert!(
            !report.capped,
            "the drain hit a cap after {} passes and {} drives",
            report.passes, report.drives
        );
        let state = self
            .thread
            .session_state(self.item)
            .unwrap()
            .expect("the session is held");
        self.drain_notes();
        state
    }

    /// The frozen clock to the recorded elapsed offset, and the pump at it.
    fn step_to(&mut self, elapsed: u64) -> SessionState {
        self.now = T0 + elapsed;
        self.pump()
    }

    fn drain_notes(&mut self) {
        while let Ok(note) = self.notes.try_recv() {
            match note {
                RegionNote::Says(says) => {
                    for say in says {
                        assert_eq!(
                            say.channel,
                            0,
                            "the script said off channel 0: {:?}",
                            String::from_utf8_lossy(&say.message)
                        );
                        self.said
                            .push(String::from_utf8(say.message).expect("the says are text"));
                    }
                }
                RegionNote::Ran(ran) => {
                    for event in ran {
                        self.events.push(format!("{event} ran"));
                    }
                }
                other => panic!("the session handed {other:?}"),
            }
        }
    }

    fn ticks(&self) -> i64 {
        self.said.iter().filter(|line| *line == "tick").count() as i64
    }

    /// One recorded arm observation: the request the drive made armed the
    /// timer at the applied interval, with one handle and the recorded wake.
    fn check_arm(&self, recorded: &Arm, state: &SessionState) {
        assert_eq!(
            state.interval_ms, recorded.interval,
            "the interval read-back is not the recorded one"
        );
        assert_eq!(
            state.handles,
            recorded.handles.max(0) as u64,
            "the handle count is not the recorded one"
        );
        assert_eq!(
            state.wake,
            recorded.wake.map(|wake| T0 + wake),
            "the sleep heap's earliest wake is not the recorded one"
        );
    }

    /// One recorded stop observation: the stop held its raw interval, took
    /// the handle and left no wake.
    fn check_stop(&self, recorded: &Arm, state: &SessionState) {
        self.check_arm(recorded, state);
    }

    /// One recorded clock-step observation: every field it holds, against
    /// the live state at the reading.
    fn check_step(&self, recorded: &Step, state: &SessionState) {
        assert_eq!(
            state.now,
            T0 + recorded.elapsed,
            "the {} line's reading is not the recorded elapsed",
            recorded.name
        );
        assert_eq!(
            self.ticks(),
            recorded.ticks,
            "the tick count at {} is not the recorded one",
            recorded.name
        );
        assert_eq!(
            state.handles,
            recorded.handles.max(0) as u64,
            "the handle count at {} is not the recorded one",
            recorded.name
        );
        assert_eq!(
            queue_phrase(&state.queue),
            recorded.queue,
            "the queue phrase at {} is not the recorded one",
            recorded.name
        );
        assert_eq!(
            state.wake,
            recorded.wake.map(|wake| T0 + wake),
            "the wake at {} is not the recorded one",
            recorded.name
        );
        // The recording carries the armed-at reading on the lines that
        // hold it; the other lines do not read it back, so they compare
        // nothing here.
        if let Some(armed_at) = recorded.armed_at {
            assert_eq!(
                state.armed_at,
                Some(T0 + armed_at),
                "the armed-at reading at {} is not the recorded one",
                recorded.name
            );
        }
        if let Some(interval) = recorded.interval {
            assert_eq!(
                state.interval_ms, interval,
                "the interval read-back at {} is not the recorded one",
                recorded.name
            );
        }
    }

    /// The section's closing lines: the event trace, the said lines, the
    /// queue and the run state, each compared once the section's last step
    /// ran.
    fn check_tail(&self, part: &Part, state: &SessionState) {
        assert_eq!(
            self.events, part.events,
            "section {}'s event trace is not the recorded one",
            part.name
        );
        assert_eq!(
            self.said, part.said,
            "section {}'s said lines are not the recorded ones",
            part.name
        );
        assert_eq!(
            queue_phrase(&state.queue),
            part.queue,
            "section {} ends with a queue that is not the recorded one",
            part.name
        );
        assert_eq!(
            state.runstate.name(),
            part.runstate,
            "section {} does not end in the recorded run state",
            part.name
        );
    }
}

/// The recording is the pin's Phlox run of the recording's script: the
/// header ties the run to the reference record, and the script this test
/// runs hashes to the header's script line.
#[test]
fn the_recording_is_the_pins_run_of_this_script() {
    let rec = Recording::parse();
    assert_eq!(
        rec.pin, "7dbaf74dd6d4c520d31875b7e37a31fade29323a",
        "the recording is not of the project's Pin10"
    );
    assert_eq!(rec.engine, "InWorldz.Phlox");
    assert_eq!(rec.script, sha256_hex(SCRIPT.as_bytes()));
    let names: Vec<&str> = rec.parts.iter().map(|part| part.name.as_str()).collect();
    assert_eq!(names, ["floor", "stop", "queued", "replace"]);
}

/// The floor section: the below-floor 0.01 request becomes the 0.1 floor
/// (the interval reads back 100 and the wake is 100 out); the step at 90 —
/// where a raw 0.01 would have ticked at 10 — ticks nothing; the step at
/// the floor ticks, and the tick's delivery re-arms at the floor's interval
/// (armed at 100, next wake 200).
#[test]
fn the_floor_section_matches_the_recording() {
    let rec = Recording::parse();
    let floor = rec.part("floor");
    assert_eq!(floor.floor.as_deref(), Some("0.1"));
    assert_eq!(floor.armed.len(), 1, "the recording arms once");
    assert_eq!(floor.steps.len(), 2, "the recording steps twice");

    let mut run = Run::start(0x0240_f101);
    run.drive("t:floor");
    let state = run.pump();
    run.check_arm(&floor.armed[0], &state);
    for recorded in &floor.steps {
        let state = run.step_to(recorded.elapsed);
        run.check_step(recorded, &state);
    }
    let state = run.pump();
    run.check_tail(floor, &state);
}

/// The stop section: zero and negative stop the timer and are not raised —
/// the read-back interval is the evidence (0 holds 0, the negative holds
/// its raw -1000), no handle and no wake remain, nothing ticks over twice
/// the stopped interval, and the second stop stops a live timer: the timer
/// is armed again between the two stops.
#[test]
fn the_stop_section_matches_the_recording() {
    let rec = Recording::parse();
    let stop = rec.part("stop");
    assert_eq!(stop.armed.len(), 2, "the recording arms twice");
    assert_eq!(stop.stopped.len(), 2, "the recording stops twice");
    assert_eq!(stop.steps.len(), 2, "the recording steps twice");

    let mut run = Run::start(0x0240_5002);
    run.drive("t:half");
    let state = run.pump();
    run.check_arm(&stop.armed[0], &state);

    run.drive("t:zero");
    let state = run.pump();
    run.check_stop(&stop.stopped[0], &state);

    let state = run.step_to(stop.steps[0].elapsed);
    run.check_step(&stop.steps[0], &state);

    run.drive("t:half");
    let state = run.pump();
    run.check_arm(&stop.armed[1], &state);

    run.drive("t:neg");
    let state = run.pump();
    run.check_stop(&stop.stopped[1], &state);

    let state = run.step_to(stop.steps[1].elapsed);
    run.check_step(&stop.steps[1], &state);
    let state = run.pump();
    run.check_tail(stop, &state);
}

/// The queued section: a timer whose wake passes while the script sleeps
/// loses its handle and its event waits on the script's queue as the one
/// queued timer — no second one fires while it waits, because the handle is
/// gone. The sleep's end delivers it, and the delivery re-arms at the
/// delivery's clock reading: the next wake is the delivery plus the
/// interval, proven by a step one millisecond before it that ticks nothing
/// and a step at it that ticks again.
#[test]
fn the_queued_section_matches_the_recording() {
    let rec = Recording::parse();
    let queued = rec.part("queued");
    assert_eq!(queued.armed.len(), 1, "the recording arms once");
    assert_eq!(queued.steps.len(), 5, "the recording steps five times");

    let mut run = Run::start(0x0240_0003);
    run.drive("t:ten");
    let state = run.pump();
    run.check_arm(&queued.armed[0], &state);

    // The busy handler sleeps; the harness pumps until the script sleeps.
    run.drive("t:busy");
    let state = run.pump();
    assert_eq!(
        state.runstate,
        RunState::Sleeping,
        "the busy handler never slept"
    );

    for recorded in &queued.steps {
        let state = run.step_to(recorded.elapsed);
        run.check_step(recorded, &state);
    }
    let state = run.pump();
    run.check_tail(queued, &state);
}

/// The replace section: the re-arm replaces the queued timer — SetTimer
/// removes the handle and any timer event already queued before it arms
/// again, so the fired timer that waits in the queue is dropped when the
/// busy handler's own llSetTimerEvent replaces it: it never runs, and the
/// new interval arms from the call's clock reading. The tick that follows
/// is the new timer's, one full interval after the call.
#[test]
fn the_replace_section_matches_the_recording() {
    let rec = Recording::parse();
    let replace = rec.part("replace");
    assert_eq!(replace.armed.len(), 1, "the recording arms once");
    assert_eq!(replace.steps.len(), 4, "the recording steps four times");

    let mut run = Run::start(0x0240_0004);
    run.drive("t:ten");
    let state = run.pump();
    run.check_arm(&replace.armed[0], &state);

    // The busy-rearm handler sleeps; the harness pumps until it sleeps.
    run.drive("t:busy-rearm");
    let state = run.pump();
    assert_eq!(
        state.runstate,
        RunState::Sleeping,
        "the busy-rearm handler never slept"
    );

    for recorded in &replace.steps {
        let state = run.step_to(recorded.elapsed);
        run.check_step(recorded, &state);
    }
    let state = run.pump();
    run.check_tail(replace, &state);
}
