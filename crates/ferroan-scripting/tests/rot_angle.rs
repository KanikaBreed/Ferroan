// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT

//! The P4.F1.5 rotation axis, angle and angle-between cases (Q339, the `ll`
//! half) against the Phlox recording. The recording is
//! `fixtures/script-oracle/rot.txt`, written by `tools/script-oracle` from a
//! real Phlox engine on the pin: every case said with `llSay` on channel 0
//! as the case name and the exact value of its answer. `rot.lsl` is the
//! script the recording is of and `rot-cases.txt` the name and expression
//! of every said line, both from the tool's one case list.
//!
//! The text is the exact form `rot.txt` uses (Q337): the script's own `F`
//! and `V` functions (the part of `rot.lsl` before `default`) write each
//! float as its sign, its 24-bit significand and its power of two, `+0` or
//! `-0`, `+inf` or `-inf`, or `nan`, so an answer one ulp off the pin's does
//! not match. The cases are replayed here on the Ferroan engine with the
//! same functions, name and expression, and the said text must match the
//! recording byte for byte. Two later tests take recorded cases through the
//! scheduled quanta entry and the region start.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::sync::mpsc;
use std::time::Duration;

use ferroan_scripting::{
    CHANGED_REGION_START, EngineLayout, HostSay, RanEvent, RegionNote, RegionSink, ScriptThread,
    StartRouting,
};
use uuid::Uuid;

fn routing() -> StartRouting {
    StartRouting {
        object: Uuid::nil(),
        flags: 0,
        layout: EngineLayout::from_region("InWorldz.Phlox", true, true),
    }
}

/// The pin the recording is of (REFERENCES.md, `OpenSim-Tranquillity`).
const PIN: &str = "7dbaf74dd6d4c520d31875b7e37a31fade29323a";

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

/// One recorded case: the name, the expression and the said bytes.
type Case = (&'static str, &'static str, Vec<u8>);

/// The pin's recording of the value run, and the script's exact-text
/// functions (`rot.lsl` up to `default`).
struct RotRecording {
    prelude: &'static str,
    cases: Vec<Case>,
}

fn rot_recording() -> RotRecording {
    let text = include_str!("../../../fixtures/script-oracle/rot.txt");
    let cases = include_str!("../../../fixtures/script-oracle/rot-cases.txt");
    let script = include_str!("../../../fixtures/script-oracle/rot.lsl");
    let mut script_hash: Option<String> = None;
    let mut queue: Option<usize> = None;
    let mut said: Vec<(i32, Vec<u8>)> = Vec::new();
    for line in text.lines() {
        let mut words = line.split(' ');
        match words.next() {
            Some("pin") => assert_eq!(
                words.next(),
                Some(PIN),
                "rot.txt is not the recording at the pin"
            ),
            Some("engine") => assert_eq!(
                words.next(),
                Some("InWorldz.Phlox"),
                "rot.txt was not recorded on the pinned Phlox engine"
            ),
            Some("script") => script_hash = words.next().map(str::to_owned),
            Some("said") => {
                let channel: i32 = words.next().unwrap().parse().unwrap();
                let bytes = hex_decode(words.next().unwrap());
                assert!(words.next().is_none(), "a said line has extra words");
                said.push((channel, bytes));
            }
            Some("queue") => queue = words.next().and_then(|n| n.parse::<usize>().ok()),
            _ => panic!("unknown line in rot.txt: {line}"),
        }
    }
    assert_eq!(
        script_hash.as_deref(),
        Some(sha256_hex(script.as_bytes()).as_str()),
        "rot.txt is not the recording of rot.lsl"
    );
    assert_eq!(queue, Some(0), "the recording left events in the queue");
    let prelude = &script[..script
        .find("default\n")
        .expect("rot.lsl has no default state")];
    assert!(
        prelude.contains("string F(float f)") && prelude.contains("string V(vector v)"),
        "rot.lsl does not start with the exact-text functions"
    );

    let names: Vec<(&str, &str)> = cases
        .lines()
        .map(|line| {
            line.split_once('\t')
                .unwrap_or_else(|| panic!("a case line has no tab: {line}"))
        })
        .collect();
    assert_eq!(names.len(), said.len(), "one recording line per case");
    assert!(!names.is_empty());
    let cases = names
        .iter()
        .zip(said.iter())
        .map(|((name, expr), (channel, bytes))| {
            assert_eq!(*channel, 0, "the case {name} was not said on channel 0");
            (*name, *expr, bytes.clone())
        })
        .collect();
    RotRecording { prelude, cases }
}

impl RotRecording {
    fn case(&self, name: &str) -> &Case {
        self.cases
            .iter()
            .find(|case| case.0 == name)
            .unwrap_or_else(|| panic!("the fixture records no {name} case"))
    }

    /// The recorded answer of `name` as floats: the said text after the
    /// case name, decoded from the script's exact form.
    fn floats(&self, name: &str) -> Vec<f32> {
        let said = String::from_utf8(self.case(name).2.clone()).unwrap();
        let value = said
            .strip_prefix(name)
            .and_then(|rest| rest.strip_prefix(' '))
            .unwrap_or_else(|| panic!("the said line of {name} does not start with its name"));
        match value.strip_prefix('<').and_then(|v| v.strip_suffix('>')) {
            Some(parts) => parts.split(',').map(exact_float).collect(),
            None => vec![exact_float(value)],
        }
    }
}

/// The script's exact float text (`F` in `rot.lsl`) as the float it names.
fn exact_float(text: &str) -> f32 {
    if text == "nan" {
        return f32::NAN;
    }
    let (negative, body) = match text.split_at(1) {
        ("+", body) => (false, body),
        ("-", body) => (true, body),
        _ => panic!("not an exact float: {text}"),
    };
    let magnitude = match body {
        "0" => 0.0,
        "inf" => f32::INFINITY,
        _ => {
            let (significand, power) = body
                .split_once('p')
                .unwrap_or_else(|| panic!("not an exact float: {text}"));
            let significand: i32 = significand.parse().unwrap();
            let power: i32 = power.parse().unwrap();
            assert!(
                (1 << 23..1 << 24).contains(&significand),
                "the significand of {text} is not 24 bits"
            );
            // Exact in f64: a 24-bit integer times a power of two inside
            // the float range, and the f32 cast keeps every bit.
            (f64::from(significand) * 2f64.powi(power)) as f32
        }
    };
    if negative { -magnitude } else { magnitude }
}

/// Bit equality, with every NaN equal to every NaN: the script's text
/// cannot tell one NaN from another.
fn same_float(left: f32, right: f32) -> bool {
    (left.is_nan() && right.is_nan()) || left.to_bits() == right.to_bits()
}

/// Every case, replayed on the Ferroan engine: the default-script run says
/// the recorded text byte for byte. The recording is the pin's, and its own
/// digest (`rot.sha256`, written by the oracle beside it) covers it, so the
/// comparison is against Phlox's own answers, not a Ferroan round trip.
#[test]
fn the_rot_cases_match_the_phlox_recording() {
    let text = include_str!("../../../fixtures/script-oracle/rot.txt");
    let digest = include_str!("../../../fixtures/script-oracle/rot.sha256");
    assert_eq!(
        sha256_hex(text.as_bytes()),
        digest.trim(),
        "the digest does not cover the recording"
    );

    let recording = rot_recording();
    let mut worker = ScriptThread::start().unwrap();
    for (name, expr, said) in &recording.cases {
        let source = format!(
            "{}default{{state_entry(){{llSay(0, \"{name} \" + {expr});}}}}",
            recording.prelude
        );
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

/// The scheduled entry sees the three through both builtin tables:
/// `populate_print` installs them where `begin_script` and `run_quanta`
/// build their environment. The script prints each component; Luau's
/// `tostring` writes a number as the shortest text that reads back as the
/// same double, and the engine's floats are doubles holding float values,
/// so the text reads back to the answer's exact float. The values are the
/// recording's.
#[test]
fn a_scheduled_script_sees_the_phlox_rot_values() {
    let recording = rot_recording();
    let source = b"local a = ll.Rot2Axis(quaternion(0.6, 0, 0, -0.8))\n\
                   print(tostring(a.x)) print(tostring(a.y)) print(tostring(a.z))\n\
                   local u = ll.Rot2Axis(quaternion(1, 2, 3, 4))\n\
                   print(tostring(u.x)) print(tostring(u.y)) print(tostring(u.z))\n\
                   print(tostring(ll.Rot2Angle(quaternion(0.005, 0, 0, 0.9999875))))\n\
                   print(tostring(ll.Rot2Angle(quaternion(0.1, -0.2, 0.3, -0.9))))\n\
                   print(tostring(ll.AngleBetween(quaternion(1, 2, 3, 4), quaternion(4, 3, 2, 1))))\n\
                   print(tostring(ll.AngleBetween(quaternion(0, 0, 0, 0), quaternion(0, 0, 0, 0))))\n\
                   local c = llcompat.Rot2Axis(quaternion(0.1, -0.2, 0.3, -0.9))\n\
                   print(tostring(c.x)) print(tostring(c.y)) print(tostring(c.z))\n\
                   print(tostring(llcompat.Rot2Angle(quaternion(1, 2, 3, 4))))\n\
                   print(tostring(llcompat.AngleBetween(quaternion(0, 0, 0, 1), quaternion(1, 0, 0, 0))))\n";
    let mut wanted: Vec<f32> = Vec::new();
    for name in [
        "rot2axis_neg_w",
        "rot2axis_unnormalized",
        "rot2angle_tiny",
        "rot2angle_mixed",
        "angle_unnormalized",
        "angle_zero_both",
        "rot2axis_mixed",
        "rot2angle_unnormalized",
        "angle_half_turn",
    ] {
        wanted.extend(recording.floats(name));
    }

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
    let printed: Vec<f32> = slice
        .printed
        .lines()
        .map(|line| line.parse::<f64>().unwrap() as f32)
        .collect();
    assert_eq!(printed.len(), wanted.len(), "printed: {:?}", slice.printed);
    for (i, (got, want)) in printed.iter().zip(wanted.iter()).enumerate() {
        assert!(
            same_float(*got, *want),
            "printed value {i} is {got:e} ({:#010x}), the recording's is {want:e} ({:#010x})",
            got.to_bits(),
            want.to_bits()
        );
    }
    worker.stop().unwrap();
}

/// The region-start entry sees the three too: `populate_start` installs
/// them where the production region start runs user LSL. Recorded cases
/// through `llSay`, the said bytes the pin recorded, and the session held
/// after the start as any finished start is.
#[test]
fn a_region_start_sees_the_phlox_rot_values() {
    let recording = rot_recording();
    let wanted = [
        "rot2axis_tiny",
        "rot2axis_inf",
        "rot2angle_neg_w",
        "angle_near_parallel",
    ];
    let selected: Vec<&Case> = wanted.iter().map(|name| recording.case(name)).collect();
    let mut source = String::from(recording.prelude);
    source.push_str("default\n{\n    state_entry()\n    {\n");
    for (name, expr, _) in &selected {
        source.push_str(&format!("        llSay(0, \"{name} \" + {expr});\n"));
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
    let item = Uuid::from_u128(0x33903);
    let asset = Uuid::from_u128(0x933903);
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
    // The drive's completed events ride to the sink beside the says, as one
    // `Ran` note handed after them (P4.6), and nothing else may arrive in the
    // window. This is Q339's assertion that the sink goes silent, held to the
    // note this row's handoff gives it: the trace is fixed to what this start's
    // own script can produce rather than to the start's report of it, because
    // the note is a clone of the `RegionStart::ran` the caller holds, so
    // comparing the two pins only the handoff and a drive that recorded another
    // code would change both sides and pass. This script defines exactly one
    // handler, `state_entry`, and no `changed()` for the posted
    // `changed(CHANGED_REGION_START)` to run, so the completed events are that
    // one event. The comparison stays because it pins the other fault: a
    // handoff that sent a list other than the one the start reported.
    match rx.recv_timeout(SETTLE) {
        Ok(RegionNote::Ran(ran)) => {
            assert!(!ran.is_empty(), "the finished start ran no event");
            assert_eq!(
                ran,
                vec![RanEvent::StateEntry],
                "the ran trace is not the one this start's script defines"
            );
            assert_eq!(ran, start.ran, "the ran note is not the start's own list");
        }
        Ok(other) => panic!("the note after the says is not the ran trace: {other:?}"),
        Err(error) => panic!("no ran note arrived: {error}"),
    }
    if let Ok(note) = rx.recv_timeout(SETTLE) {
        panic!("a note arrived inside the settle window: {note:?}");
    }
    assert!(
        worker.region_state(item).unwrap().is_some(),
        "the finished start stays held"
    );
    worker.stop().unwrap();
}
