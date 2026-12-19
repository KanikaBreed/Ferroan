// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT

//! The P4.F1.2 integer conversion and modular power cases (Q336) against
//! the Phlox recordings. The recordings are `fixtures/script-oracle/int.txt`
//! and `fixtures/script-oracle/int-kill.txt`, written by `tools/script-oracle`
//! from a real Phlox engine on the pin: every case said with `llSay` on
//! channel 0 as the case name and the `(string)(expr)` text, and the kill
//! case run to the script's death. `int.lsl` and `int-kill.lsl` are the
//! scripts the recordings are of, and `int-cases.txt` the name and
//! expression of every said line, both from the tool's one case list.
//!
//! The value cases are replayed here on the Ferroan engine with the same
//! name and expression, and the said text must match the recording byte
//! for byte. Three later tests cover the entries the production path uses:
//! the scheduled quanta entry and the region start see the same four
//! through both builtin tables, and the kill case run through
//! `region_start` dies the way the pin's recording shows it — the say
//! before it, the shout on DEBUG_CHANNEL with the recorded bytes, and the
//! `RegionNote::Killed` carrying the pin's termination reason. The worker
//! entries carry the same engine message as their error.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::sync::Arc;
use std::sync::mpsc;
use std::time::Duration;

use ferroan_scripting::scene_ids::SCENE_GET_TIME;
use ferroan_scripting::{
    CHANGED_REGION_START, DEBUG_CHANNEL, EngineLayout, ExecError, HostSay, RegionNote, RegionSink,
    SceneAnswer, SceneBridge, SceneCall, SceneValue, ScheduleError, ScriptThread, StartRouting,
};
use uuid::Uuid;

fn routing() -> StartRouting {
    StartRouting {
        object: Uuid::nil(),
        flags: 0,
        layout: EngineLayout::from_region("InWorldz.Phlox", true, true),
    }
}

/// The scene-call bridge the region path installs (Q432c), standing in for
/// the frame in the two kill tests that run the recorded script: the kill
/// script's one scene call is `llGetTime`, and Q510's binding answers it
/// from the region frame — the engine's own `GetTime` native (`lll.cpp`
/// 833-844, registered on the `lllib` table at 865) is overridden by the
/// binding on every environment now. The answer is the pin's fresh-script
/// reading, `0.0`;
/// any number would do, as the script multiplies it by `0.0`. Any other
/// call is a shape these tests do not run, and answers the refusal.
struct KillTimeBridge;

impl SceneBridge for KillTimeBridge {
    fn call(&self, call: SceneCall) -> SceneAnswer {
        if call.func == SCENE_GET_TIME {
            SceneAnswer::Value(SceneValue::Float(0.0))
        } else {
            SceneAnswer::Failed(format!("the kill bridge has no {}", call.func).into())
        }
    }
}

/// The pin the recordings are of (REFERENCES.md, `OpenSim-Tranquillity`).
const PIN: &str = "7dbaf74dd6d4c520d31875b7e37a31fade29323a";

/// Q432c's refusal of a scene call the script's environment has no host for
/// (`executor.rs` 4062-4069, the `None` arm of the installed bridge's
/// context). Q510's eight bindings are scene calls, so this is the text one
/// of them meets at an entry with no region host — and the text the recorded
/// kill script meets there, which is what the worker-entry test below pins.
const NO_HOST: &str = "scene call without a host: the script is not a region script";

/// The longest a test waits for the script thread's scheduler loop.
const WAIT: Duration = Duration::from_secs(30);

/// The pin's fixed window that proves something did not happen
/// (`tools/region-trace-oracle` `Settle`: 200 ms).
const SETTLE: Duration = Duration::from_millis(200);

fn sha256_hex(bytes: &[u8]) -> String {
    use sha2::{Digest, Sha256};
    Sha256::digest(bytes)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

fn hex_decode(text: &str) -> Vec<u8> {
    assert!(
        text.len().is_multiple_of(2),
        "the hex in the recording has a half byte"
    );
    (0..text.len() / 2)
        .map(|i| u8::from_str_radix(&text[2 * i..2 * i + 2], 16).unwrap())
        .collect()
}

/// The pin's recording of the value run: one case per said line, the case
/// name and expression from `int-cases.txt` beside the recorded bytes.
struct IntRecording {
    cases: Vec<(&'static str, &'static str, Vec<u8>)>,
}

fn int_recording() -> IntRecording {
    let text = include_str!("../../../fixtures/script-oracle/int.txt");
    let cases = include_str!("../../../fixtures/script-oracle/int-cases.txt");
    let script = include_str!("../../../fixtures/script-oracle/int.lsl");
    let mut script_hash: Option<String> = None;
    let mut queue: Option<usize> = None;
    let mut said: Vec<(i32, Vec<u8>)> = Vec::new();
    for line in text.lines() {
        let mut words = line.split(' ');
        match words.next() {
            Some("pin") => assert_eq!(
                words.next(),
                Some(PIN),
                "int.txt is not the recording at the pin"
            ),
            Some("engine") => assert_eq!(
                words.next(),
                Some("InWorldz.Phlox"),
                "int.txt was not recorded on the pinned Phlox engine"
            ),
            Some("script") => script_hash = words.next().map(str::to_owned),
            Some("said") => {
                let channel: i32 = words.next().unwrap().parse().unwrap();
                let bytes = hex_decode(words.next().unwrap());
                assert!(words.next().is_none(), "a said line has extra words");
                said.push((channel, bytes));
            }
            Some("queue") => queue = words.next().and_then(|n| n.parse::<usize>().ok()),
            _ => panic!("unknown line in int.txt: {line}"),
        }
    }
    assert_eq!(
        script_hash.as_deref(),
        Some(sha256_hex(script.as_bytes()).as_str()),
        "int.txt is not the recording of int.lsl"
    );
    assert_eq!(queue, Some(0), "the recording left events in the queue");

    let names: Vec<(&str, &str)> = cases
        .lines()
        .map(|line| {
            line.split_once('\t')
                .unwrap_or_else(|| panic!("a case line has no tab: {line}"))
        })
        .collect();
    assert_eq!(names.len(), said.len(), "one recording line per case");
    assert!(!names.is_empty());
    let out = names
        .iter()
        .zip(said.iter())
        .map(|((name, expr), (channel, bytes))| {
            assert_eq!(*channel, 0, "the case {name} was not said on channel 0");
            (*name, *expr, bytes.clone())
        })
        .collect();
    IntRecording { cases: out }
}

/// The pin's recording of the kill run: the asset key the shout carries,
/// the two said lines in order, and the termination reason the pin recorded
/// for the stopped script — the status line's last field, the engine's
/// message the pin carries in the shout (`TerminateWithError`,
/// `PhloxExecutionScheduler.cs` 3452-3476).
struct KillRecording {
    asset: String,
    says: Vec<(i32, Vec<u8>)>,
    terminated: String,
}

fn kill_recording() -> KillRecording {
    let text = include_str!("../../../fixtures/script-oracle/int-kill.txt");
    let script = include_str!("../../../fixtures/script-oracle/int-kill.lsl");
    let mut script_hash: Option<String> = None;
    let mut asset: Option<String> = None;
    let mut says: Vec<(i32, Vec<u8>)> = Vec::new();
    let mut status: Option<String> = None;
    let mut on_run_queue: Option<String> = None;
    let mut queue: Option<usize> = None;
    for line in text.lines() {
        let (key, rest) = line
            .split_once(' ')
            .unwrap_or_else(|| panic!("a kill line has no value: {line}"));
        match key {
            "pin" => assert_eq!(rest, PIN, "int-kill.txt is not the recording at the pin"),
            "engine" => assert_eq!(
                rest, "InWorldz.Phlox",
                "int-kill.txt was not recorded on the pinned Phlox engine"
            ),
            "script" => script_hash = Some(rest.to_owned()),
            "asset" => asset = Some(rest.to_owned()),
            "said" => {
                let mut words = rest.split(' ');
                let channel: i32 = words.next().unwrap().parse().unwrap();
                let bytes = hex_decode(words.next().unwrap());
                assert!(words.next().is_none(), "a said line has extra words");
                says.push((channel, bytes));
            }
            "status" => status = Some(rest.to_owned()),
            "on-run-queue" => on_run_queue = Some(rest.to_owned()),
            // The pin's per-script event queue after the kill. Ferroan's
            // region path keeps no event queue yet; the closed session is
            // that none survives the kill (docs/found/Q336.md).
            "queue" => queue = rest.parse::<usize>().ok(),
            _ => panic!("unknown line in int-kill.txt: {line}"),
        }
    }
    assert_eq!(
        script_hash.as_deref(),
        Some(sha256_hex(script.as_bytes()).as_str()),
        "int-kill.txt is not the recording of int-kill.lsl"
    );
    let status = status.expect("the kill recording has a status line");
    assert!(
        status.contains("RunState=Killed"),
        "the pin did not kill the script: {status}"
    );
    assert!(
        status.contains("GeneralEnable=False"),
        "the killed script kept GeneralEnable: {status}"
    );
    assert_eq!(
        on_run_queue.as_deref(),
        Some("false"),
        "the pin kept the killed script on the run queue"
    );
    let terminated = status
        .split_once("terminated=")
        .map(|(_, message)| message.to_owned())
        .expect("the status records the termination reason");
    assert_ne!(terminated, "-", "the pin recorded no termination reason");
    assert!(
        queue.is_some(),
        "the kill recording does not carry the queue readout"
    );
    assert_eq!(
        says.len(),
        2,
        "the kill run said {} lines, not two",
        says.len()
    );
    KillRecording {
        asset: asset.expect("the kill recording names the asset"),
        says,
        terminated,
    }
}

/// Every case, replayed on the Ferroan engine: the default-script run says
/// the recorded text byte for byte. The recording is the pin's, and its own
/// digest (`int.sha256`, written by the oracle beside it) covers it, so the
/// comparison is against Phlox's own answers, not a Ferroan round trip.
#[test]
fn the_int_cases_match_the_phlox_recording() {
    let text = include_str!("../../../fixtures/script-oracle/int.txt");
    let digest = include_str!("../../../fixtures/script-oracle/int.sha256");
    assert_eq!(
        sha256_hex(text.as_bytes()),
        digest.trim(),
        "the digest does not cover the recording"
    );

    let recording = int_recording();
    let mut worker = ScriptThread::start().unwrap();
    for (name, expr, said) in &recording.cases {
        let source =
            format!("default{{state_entry(){{llSay(0, \"{name} \" + (string)({expr}));}}}}");
        let (run, _) = worker.run_script(source.as_bytes(), true).unwrap();
        assert_eq!(run.channel, 0, "case {name} did not say on channel 0");
        assert_eq!(
            run.message,
            *said,
            "case {name}: Ferroan says {:?}, the Phlox recording says {:?}",
            String::from_utf8_lossy(&run.message),
            String::from_utf8_lossy(said)
        );
    }
    worker.stop().unwrap();
}

/// The scheduled entry sees the four through both builtin tables (the rule
/// Q335's F1.1 fix recorded, and `populate_print` installs the family where
/// `begin_script` and `run_quanta` build their environment): the engine has
/// no `Round` or `ModPow` builtin at all, so a script that resolves them
/// here resolves the replacements. The values are the recording's cases:
/// `round_two_half`, `round_neg_two_half`, `round_half`,
/// `floor_neg_two_half`, `ceil_two_half`, `round_pos_inf` (`math.huge` is
/// the Luau world's +infinity and the conversion's guard answers it the
/// same way the `llPow` form does), `round_nan`, `modpow_neg_base`,
/// `modpow_wide_mod`, and the same rule through `llcompat`.
#[test]
fn a_scheduled_script_sees_the_phlox_int_values() {
    let source = b"print(tostring(ll.Round(2.5)))\n\
                   print(tostring(ll.Round(-2.5)))\n\
                   print(tostring(ll.Round(0.5)))\n\
                   print(tostring(ll.Floor(-2.5)))\n\
                   print(tostring(ll.Ceil(2.5)))\n\
                   print(tostring(ll.Round(math.huge)))\n\
                   print(tostring(ll.Round(ll.Sqrt(-1))))\n\
                   print(tostring(ll.ModPow(-3, 1, 5)))\n\
                   print(tostring(ll.ModPow(2147483646, 2, 2147483647)))\n\
                   print(tostring(llcompat.Round(0.5)))\n\
                   print(tostring(llcompat.ModPow(2, 10, 1000)))\n";
    let mut worker = ScriptThread::start().unwrap();
    let mut slice = worker.begin_script(1, source, 0.001, 1.0).unwrap();
    let mut steps = 0;
    while slice.status == 1 && steps < 64 {
        slice = worker.resume_script(1).unwrap();
        steps += 1;
    }
    assert_eq!(
        slice.status, 0,
        "the script did not finish: {}",
        slice.printed
    );
    let lines: Vec<&str> = slice.printed.lines().collect();
    assert_eq!(lines.len(), 11, "printed: {:?}", slice.printed);
    // Banker's rounding would say 2, -2 and 0; a missing guard would not
    // saturate; an int32 ModPow would overflow wide_mod; the stock builtins
    // would refuse Round and ModPow outright.
    assert_eq!(
        lines[0], "3",
        "ll.Round(2.5) is not the recorded round_two_half"
    );
    assert_eq!(
        lines[1], "-3",
        "ll.Round(-2.5) is not the recorded round_neg_two_half"
    );
    assert_eq!(
        lines[2], "1",
        "ll.Round(0.5) is not the recorded round_half"
    );
    assert_eq!(
        lines[3], "-3",
        "ll.Floor(-2.5) is not the recorded floor_neg_two_half"
    );
    assert_eq!(
        lines[4], "3",
        "ll.Ceil(2.5) is not the recorded ceil_two_half"
    );
    assert_eq!(
        lines[5], "-2147483648",
        "ll.Round(+inf) is not the recorded round_pos_inf"
    );
    assert_eq!(
        lines[6], "-2147483648",
        "ll.Round(NaN) is not the recorded round_nan"
    );
    assert_eq!(
        lines[7], "-3",
        "ll.ModPow(-3, 1, 5) is not the recorded modpow_neg_base"
    );
    assert_eq!(
        lines[8], "1",
        "ll.ModPow(2147483646, 2, 2147483647) is not the recorded modpow_wide_mod"
    );
    assert_eq!(
        lines[9], "1",
        "llcompat.Round(0.5) is not the recorded round_half"
    );
    assert_eq!(
        lines[10], "24",
        "llcompat.ModPow(2, 10, 1000) is not the recorded modpow_normal"
    );
    worker.stop().unwrap();
}

/// The region-start entry sees the four too: `populate_start` installs the
/// family where the production region start runs user LSL. Five recorded
/// cases through `llSay`, the said bytes the pin recorded, and the session
/// held after the start as any finished start is.
#[test]
fn a_region_start_sees_the_phlox_int_values() {
    let recording = int_recording();
    let wanted = [
        "floor_neg_two_half",
        "ceil_two_half",
        "round_two_half",
        "modpow_neg_base",
        "modpow_wide_mod",
    ];
    let selected: Vec<&(&'static str, &'static str, Vec<u8>)> = wanted
        .iter()
        .map(|name| {
            recording
                .cases
                .iter()
                .find(|case| case.0 == *name)
                .unwrap_or_else(|| panic!("the fixture records no {name} case"))
        })
        .collect();
    let mut source = String::from("default\n{\n    state_entry()\n    {\n");
    for (name, expr, _) in &selected {
        source.push_str(&format!(
            "        llSay(0, \"{name} \" + (string)({expr}));\n"
        ));
    }
    source.push_str("    }\n}\n");
    let expected: Vec<HostSay> = selected
        .iter()
        .map(|(_, _, bytes)| HostSay {
            channel: 0,
            message: bytes.clone(),
        })
        .collect();

    let mut worker = ScriptThread::start().unwrap();
    let item = Uuid::from_u128(0x33603);
    let asset = Uuid::from_u128(0x933603);
    let (tx, rx) = mpsc::channel::<RegionNote>();
    let sink: RegionSink = Box::new(move |note| {
        let _ = tx.send(note);
    });
    let start = worker
        .region_start(
            item,
            asset,
            source.as_bytes(),
            CHANGED_REGION_START,
            true,
            sink,
            routing(),
            None,
        )
        .unwrap();
    assert!(start.finished, "the region start did not finish");
    assert!(start.ran_state_entry, "state_entry did not run");
    assert_eq!(start.says, expected, "the says the start recorded");
    match rx.recv_timeout(WAIT) {
        Ok(RegionNote::Says(says)) => {
            assert_eq!(says, expected, "the says the sink was handed")
        }
        Ok(other) => panic!("the sink got {other:?}"),
        Err(error) => panic!("no say note arrived: {error}"),
    }
    // The ran-event trace (P4.6) rides the sink beside the says: this test
    // carries the says, and the start's completed events are the trace.
    // Only the trace is tolerated — a stray note in the window is a failure,
    // as thread.rs's assert_quiet and region_trace.rs's says_then_settle
    // make it; the old `if let` swallowed a note that was not the trace.
    loop {
        match rx.recv_timeout(SETTLE) {
            Ok(RegionNote::Ran(_)) => {}
            Ok(note) => panic!("a note arrived inside the settle window: {note:?}"),
            Err(_) => break,
        }
    }
    assert!(
        worker.region_state(item).unwrap().is_some(),
        "the finished start stays held"
    );
    worker.stop().unwrap();
}

/// The kill, end to end through the production path: the recorded kill
/// script run through `region_start` dies the way the pin's recording shows
/// it. The notes come in the pin's order — the say the script made before
/// the call that killed it, the shout on DEBUG_CHANNEL with the recorded
/// bytes (`Script error: Script <asset> encountered a problem and was
/// stopped: <message>`, `PhloxExecutionScheduler.cs` 3475,
/// `LSLSystemAPI.cs` 658-662), and `RegionNote::Killed` carrying the pin's
/// termination reason. The start's answer is the engine's message, the
/// pin's `e.Message`, and the session is closed: the pin stops the script
/// (RunState Killed, GeneralEnable off, off the run queue — the recording
/// asserts all three at the pin) and Ferroan's counterpart is the item no
/// longer held.
///
/// The kill is met inside the first drive on any host since Q630a: the
/// drive's slices run under the engine's work clock (`kRegionStartWorkQuanta`
/// in executor.cpp), a bound of interpreter work the host's wall time no
/// longer stretches, and the engine's slowness punishment (`Script.cpp`
/// `tryYield`, `calculate_slowness_punishment`) is dropped where the drive
/// reads the sleep instead of being served as the script's park. The `Ok`
/// arm below stands as the shape a drive's answer takes when a start's work
/// outruns its budget or a sleep parks it — the shape the sibling test
/// drives deliberately with a sleep in the script — and the resume drive
/// then meets the kill with the notes below. Both answers carry the
/// recording's facts, and the notes arrive in the pin's order either way.
#[test]
fn the_modulus_zero_kill_matches_the_phlox_recording() {
    let recording = kill_recording();
    let asset = Uuid::parse_str(&recording.asset).expect("the recording's asset is a UUID");
    assert_eq!(
        recording.says[1].0, DEBUG_CHANNEL,
        "the pin's shout is not on DEBUG_CHANNEL"
    );

    let source = include_bytes!("../../../fixtures/script-oracle/int-kill.lsl");
    let mut worker = ScriptThread::start().unwrap();
    // The region path's bridge (Q432c, Q510): the recorded script's
    // `llGetTime` is a scene call now, answered here as the pin's
    // fresh-script reading stands in for the frame's.
    worker.set_scene_bridge(Arc::new(KillTimeBridge)).unwrap();
    let item = Uuid::from_u128(0x33604);
    let (tx, rx) = mpsc::channel::<RegionNote>();
    let sink: RegionSink = Box::new(move |note| {
        let _ = tx.send(note);
    });
    let result = worker.region_start(
        item,
        asset,
        source,
        CHANGED_REGION_START,
        true,
        sink,
        routing(),
        None,
    );
    match result {
        Err(ScheduleError::Engine(message)) => assert_eq!(
            message, recording.terminated,
            "the start's answer is not the pin's termination reason"
        ),
        Ok(start) => {
            // The start was parked before it finished — its work outran
            // the drive's budget, or a sleep holds it: the handler ran as
            // far as it got, the kill waits for the resume drive, and the
            // notes below arrive from it. The record is the parked shape —
            // the say before the park, the handler not run to completion,
            // the start not finished; a start that finished here would be
            // a kill the recording does not have.
            assert!(
                !start.finished,
                "the start finished; the recorded kill did not stop it"
            );
            assert!(
                !start.ran_state_entry,
                "the preempted handler did not run to completion"
            );
            assert_eq!(
                start.says,
                vec![HostSay {
                    channel: recording.says[0].0,
                    message: recording.says[0].1.clone(),
                }],
                "the parked drive's say"
            );
        }
        Err(other) => panic!("the killed start refused: {other}"),
    }
    match rx.recv_timeout(WAIT) {
        Ok(RegionNote::Says(says)) => assert_eq!(
            says,
            vec![HostSay {
                channel: recording.says[0].0,
                message: recording.says[0].1.clone(),
            }],
            "the say before the kill"
        ),
        Ok(other) => panic!("the first note is not the say before the kill: {other:?}"),
        Err(error) => panic!("no say note arrived: {error}"),
    }
    match rx.recv_timeout(WAIT) {
        Ok(RegionNote::Says(says)) => {
            assert_eq!(says.len(), 1, "the shout is one message");
            assert_eq!(
                says[0].channel, recording.says[1].0,
                "the shout is not on the pin's channel"
            );
            assert_eq!(
                says[0].message, recording.says[1].1,
                "the shout is not the pin's recorded shout bytes"
            );
        }
        Ok(other) => panic!("the shout note is not a say: {other:?}"),
        Err(error) => panic!("no shout note arrived: {error}"),
    }
    match rx.recv_timeout(WAIT) {
        Ok(RegionNote::Killed { message }) => assert_eq!(
            message, recording.terminated,
            "the kill note is not the pin's termination reason"
        ),
        Ok(other) => panic!("the third note is not the kill: {other:?}"),
        Err(error) => panic!("no kill note arrived: {error}"),
    }
    if let Ok(note) = rx.recv_timeout(SETTLE) {
        panic!("a note arrived after the kill: {note:?}");
    }
    assert!(
        worker.region_state(item).unwrap().is_none(),
        "the killed script is still held"
    );
    worker.stop().unwrap();
}

/// The kill on a later drive: the same recorded mechanism, but the script
/// survives the first one. The recorded kill script with a sleep before the
/// fatal call parks the start — the say leaves, the start answers ok with
/// the sleep recorded — and the drive the scheduler resumes it with meets
/// the kill. That path is `region_continue`'s code and `drive_held`'s
/// resume branch, not the first drive inside `region_open`, and the pin's
/// tick catch does not care which drive met the error: the notes come in
/// the same pin order — the parked drive's say, the shout on the pin's
/// channel with the recorded bytes, and `RegionNote::Killed` with the pin's
/// termination reason — and the item is no longer held.
#[test]
fn a_kill_on_a_later_drive_matches_the_phlox_recording() {
    let recording = kill_recording();
    let asset = Uuid::parse_str(&recording.asset).expect("the recording's asset is a UUID");
    // The recorded kill script with the sleep before the fatal call, so the
    // kill lands on the resume drive. The run-time modulus stays: no
    // compiler folding can answer the call.
    let source = b"default\n{\n    state_entry()\n    {\n        llSay(0, \"before\");\n        llSleep(0.05);\n        integer m = (integer)(llGetTime() * 0.0);\n        llModPow(1, 0, m);\n        llSay(0, \"after\");\n    }\n}\n";
    let mut worker = ScriptThread::start().unwrap();
    // As above: the resume drive's `llGetTime` is a scene call, answered
    // by the bridge the region path installs (Q432c, Q510).
    worker.set_scene_bridge(Arc::new(KillTimeBridge)).unwrap();
    let item = Uuid::from_u128(0x33605);
    let (tx, rx) = mpsc::channel::<RegionNote>();
    let sink: RegionSink = Box::new(move |note| {
        let _ = tx.send(note);
    });
    let start = match worker.region_start(
        item,
        asset,
        source,
        CHANGED_REGION_START,
        true,
        sink,
        routing(),
        None,
    ) {
        Ok(start) => start,
        Err(other) => panic!("the start that parks on its sleep refused: {other}"),
    };
    assert!(!start.finished, "the sleep parks the start");
    assert!(start.sleep > 0.0, "the parked start records the sleep");
    assert!(
        !start.ran_state_entry,
        "the sleeping handler did not run to completion"
    );
    assert_eq!(
        start.says,
        vec![HostSay {
            channel: recording.says[0].0,
            message: recording.says[0].1.clone(),
        }],
        "the parked drive's say"
    );
    // The parked drive's say reaches the sink once, as the thread hands
    // every drive's says over.
    match rx.recv_timeout(WAIT) {
        Ok(RegionNote::Says(says)) => assert_eq!(
            says,
            vec![HostSay {
                channel: recording.says[0].0,
                message: recording.says[0].1.clone(),
            }],
            "the say before the sleep"
        ),
        Ok(other) => panic!("the first note is not the say before the sleep: {other:?}"),
        Err(error) => panic!("no say note arrived: {error}"),
    }
    // The resume drive meets the kill: the shout, then the kill note.
    match rx.recv_timeout(WAIT) {
        Ok(RegionNote::Says(says)) => {
            assert_eq!(says.len(), 1, "the shout is one message");
            assert_eq!(
                says[0].channel, recording.says[1].0,
                "the shout is not on the pin's channel"
            );
            assert_eq!(
                says[0].message, recording.says[1].1,
                "the shout is not the pin's recorded shout bytes"
            );
        }
        Ok(other) => panic!("the shout note is not a say: {other:?}"),
        Err(error) => panic!("no shout note arrived: {error}"),
    }
    match rx.recv_timeout(WAIT) {
        Ok(RegionNote::Killed { message }) => assert_eq!(
            message, recording.terminated,
            "the kill note is not the pin's termination reason"
        ),
        Ok(other) => panic!("the third note is not the kill: {other:?}"),
        Err(error) => panic!("no kill note arrived: {error}"),
    }
    if let Ok(note) = rx.recv_timeout(SETTLE) {
        panic!("a note arrived after the kill: {note:?}");
    }
    assert!(
        worker.region_state(item).unwrap().is_none(),
        "the killed script is still held"
    );
    worker.stop().unwrap();
}

/// The kill on the worker entries: the same engine message the pin records
/// as the termination reason comes back from the default-script run, from
/// the scheduled quanta entry and from the one-shot quanta entry, and the
/// failed open keeps no session. The pin's stop applies to a scheduled
/// script; these entries have no session to stop, and the engine's message
/// is what they carry.
#[test]
fn the_kill_error_reaches_the_worker_entries() {
    let recording = kill_recording();
    // The Luau entries take the literal modulus: the engine has no
    // compiler that could fold the call away, which is what the recording's
    // run-time modulus guards against on the pin's side.
    let luau = b"ll.ModPow(1, 0, 0)\n";
    let mut worker = ScriptThread::start().unwrap();
    // The recorded script reaches this entry, and its `llGetTime` is refused
    // here: Q510's binding overrides the engine's own `GetTime` native on
    // every environment, and a worker entry has no region host to answer
    // from, so the run stops at the script's `llGetTime` with Q432c's text
    // instead of reaching the kill. That refusal is the row's behaviour
    // change at this entry — before it the engine answered from underneath
    // the host and the script ran on to the kill — and nothing else pinned
    // it, so it is asserted here rather than left in a comment.
    match worker.run_script(
        include_bytes!("../../../fixtures/script-oracle/int-kill.lsl"),
        true,
    ) {
        Err(ExecError::Engine(message)) => assert!(
            message.contains(NO_HOST),
            "the recorded script's refusal is not Q432c's no-host text: {message}"
        ),
        Ok((say, _)) => panic!(
            "the recorded script answered its own llGetTime and ran on: channel {} message {:?}",
            say.channel,
            String::from_utf8_lossy(&say.message)
        ),
        Err(other) => panic!("the recorded script's refusal is not an engine error: {other}"),
    }
    // The literal is the part the fixture cannot run: that the kill itself
    // still reaches the worker entries, the default-script run taking the
    // same modulus the two Luau entries take. The fixture stays byte for
    // byte the recording's, and the two region tests above run it under the
    // bridge the production path installs.
    let lsl = b"default\n{\n    state_entry()\n    {\n        llSay(0, \"before\");\n        llModPow(1, 0, 0);\n        llSay(0, \"after\");\n    }\n}\n";
    match worker.run_script(lsl, true) {
        Err(ExecError::Engine(message)) => assert_eq!(
            message, recording.terminated,
            "the default-script run does not carry the pin's message"
        ),
        Ok((say, _)) => panic!(
            "the default-script run survived the kill: channel {} message {:?}",
            say.channel,
            String::from_utf8_lossy(&say.message)
        ),
        Err(other) => panic!("the default-script run refused: {other}"),
    }
    match worker.begin_script(1, luau, 0.001, 1.0) {
        Err(ScheduleError::Engine(message)) => assert_eq!(
            message, recording.terminated,
            "the scheduled entry does not carry the pin's message"
        ),
        Ok(slice) => panic!("the scheduled script survived the kill: {slice:?}"),
        Err(other) => panic!("the scheduled entry refused: {other}"),
    }
    // The failed open kept no session: a resume finds nothing.
    assert!(
        worker.resume_script(1).is_err(),
        "the killed script left a session"
    );
    match worker.run_quanta(luau, 0.001, 1.0) {
        Err(ScheduleError::Engine(message)) => assert_eq!(
            message, recording.terminated,
            "the one-shot quanta entry does not carry the pin's message"
        ),
        Ok(run) => panic!("the quanta run survived the kill: {run:?}"),
        Err(other) => panic!("the quanta entry refused: {other}"),
    }
    worker.stop().unwrap();
}
