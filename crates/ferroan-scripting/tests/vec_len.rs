// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT

//! The P4.F1.3 vector length, normalization and distance cases (Q337)
//! against the Phlox recording. The recording is
//! `fixtures/script-oracle/vec.txt`, written by `tools/script-oracle` from a
//! real Phlox engine on the pin: every case said with `llSay` on channel 0
//! as the case name and the exact value of its answer. `vec.lsl` is the
//! script the recording is of and `vec-cases.txt` the name and expression
//! of every said line, both from the tool's one case list.
//!
//! The text is exact, not `(string)`'s six decimals: the script's own `F`
//! and `V` functions (the part of `vec.lsl` before `default`) write each
//! float as its sign, its 24-bit significand and its power of two
//! (`+10485760p-21` is 5.0), `+0` or `-0`, `+inf` or `-inf`, or `nan`, so
//! an answer one ulp off the pin's does not match. The cases are replayed
//! here on the Ferroan engine with the same functions, name and expression,
//! and the said text must match the recording byte for byte. Two later
//! tests take recorded cases through the scheduled quanta entry and the
//! region start, the entries the production path uses.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::sync::mpsc;
use std::time::Duration;

use ferroan_scripting::{
    CHANGED_REGION_START, EngineLayout, HostSay, RegionNote, RegionSink, ScriptThread, StartRouting,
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
/// functions (`vec.lsl` up to `default`).
struct VecRecording {
    prelude: &'static str,
    cases: Vec<Case>,
}

fn vec_recording() -> VecRecording {
    let text = include_str!("../../../fixtures/script-oracle/vec.txt");
    let cases = include_str!("../../../fixtures/script-oracle/vec-cases.txt");
    let script = include_str!("../../../fixtures/script-oracle/vec.lsl");
    let mut script_hash: Option<String> = None;
    let mut queue: Option<usize> = None;
    let mut said: Vec<(i32, Vec<u8>)> = Vec::new();
    for line in text.lines() {
        let mut words = line.split(' ');
        match words.next() {
            Some("pin") => assert_eq!(
                words.next(),
                Some(PIN),
                "vec.txt is not the recording at the pin"
            ),
            Some("engine") => assert_eq!(
                words.next(),
                Some("InWorldz.Phlox"),
                "vec.txt was not recorded on the pinned Phlox engine"
            ),
            Some("script") => script_hash = words.next().map(str::to_owned),
            Some("said") => {
                let channel: i32 = words.next().unwrap().parse().unwrap();
                let bytes = hex_decode(words.next().unwrap());
                assert!(words.next().is_none(), "a said line has extra words");
                said.push((channel, bytes));
            }
            Some("queue") => queue = words.next().and_then(|n| n.parse::<usize>().ok()),
            _ => panic!("unknown line in vec.txt: {line}"),
        }
    }
    assert_eq!(
        script_hash.as_deref(),
        Some(sha256_hex(script.as_bytes()).as_str()),
        "vec.txt is not the recording of vec.lsl"
    );
    assert_eq!(queue, Some(0), "the recording left events in the queue");
    let prelude = &script[..script
        .find("default\n")
        .expect("vec.lsl has no default state")];
    assert!(
        prelude.contains("string F(float f)") && prelude.contains("string V(vector v)"),
        "vec.lsl does not start with the exact-text functions"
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
    VecRecording { prelude, cases }
}

impl VecRecording {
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

/// The script's exact float text (`F` in `vec.lsl`) as the float it names.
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
/// the recorded text byte for byte. The recording is the pin's, and the
/// digest covers the whole recording set, so the comparison is against
/// Phlox's own answers, not a Ferroan round trip.
#[test]
fn the_vec_cases_match_the_phlox_recording() {
    let defaults = include_str!("../../../fixtures/script-oracle/default.txt");
    let flood = include_str!("../../../fixtures/script-oracle/flood.txt");
    let strings = include_str!("../../../fixtures/script-oracle/strings.txt");
    let overflow = include_str!("../../../fixtures/script-oracle/overflow.txt");
    let reset = include_str!("../../../fixtures/script-oracle/reset.txt");
    let permissions = include_str!("../../../fixtures/script-oracle/permissions.txt");
    let int = include_str!("../../../fixtures/script-oracle/int.txt");
    let int_kill = include_str!("../../../fixtures/script-oracle/int-kill.txt");
    let parse = include_str!("../../../fixtures/script-oracle/parsestring2list.txt");
    let min_delay = include_str!("../../../fixtures/script-oracle/mindelay.txt");
    let timers = include_str!("../../../fixtures/script-oracle/timers.txt");
    let text = include_str!("../../../fixtures/script-oracle/vec.txt");
    let json = include_str!("../../../fixtures/script-oracle/json.txt");
    let json_get = include_str!("../../../fixtures/script-oracle/json-lone-surrogate-get.txt");
    let json_list = include_str!("../../../fixtures/script-oracle/json-lone-surrogate-list.txt");
    let digest = include_str!("../../../fixtures/script-oracle/digest.txt");
    assert_eq!(
        sha256_hex(
            format!(
                "{defaults}{flood}{strings}{overflow}{reset}{permissions}{int}{int_kill}{parse}{min_delay}{timers}{text}{json}{json_get}{json_list}"
            )
            .as_bytes()
        ),
        digest.trim(),
        "the digest does not cover the recordings"
    );

    let recording = vec_recording();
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
/// same double, and
/// the engine's floats are doubles holding float values, so the text reads
/// back to the answer's exact float. The values are the recording's.
#[test]
fn a_scheduled_script_sees_the_phlox_vec_values() {
    let recording = vec_recording();
    let source = b"print(tostring(ll.VecMag(vector(9.12, 8.96, -8.87))))\n\
                   print(tostring(ll.VecMag(vector(3, 4, 0))))\n\
                   local n = ll.VecNorm(vector(3.03, 5.77, -8.12))\n\
                   print(tostring(n.x)) print(tostring(n.y)) print(tostring(n.z))\n\
                   local z = ll.VecNorm(vector(0.0009, 0, 0))\n\
                   print(tostring(z.x)) print(tostring(z.y)) print(tostring(z.z))\n\
                   print(tostring(ll.VecDist(vector(0.1, 0.2, 0.3), vector(-0.4, 0.5, 1.7))))\n\
                   print(tostring(llcompat.VecMag(vector(0.1, 0.2, 0.3))))\n\
                   local c = llcompat.VecNorm(vector(-3, 4, -12))\n\
                   print(tostring(c.x)) print(tostring(c.y)) print(tostring(c.z))\n\
                   print(tostring(llcompat.VecDist(vector(1, 2, 3), vector(4, 6, 8))))\n";
    let mut wanted: Vec<f32> = Vec::new();
    for name in [
        "vecmag_rounding",
        "vecmag_345",
        "vecnorm_divide",
        "vecnorm_cutoff_below",
        "vecdist_fraction",
        "vecmag_fraction",
        "vecnorm_neg",
        "vecdist_123",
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
fn a_region_start_sees_the_phlox_vec_values() {
    let recording = vec_recording();
    let wanted = [
        "vecmag_rounding",
        "vecnorm_divide",
        "vecnorm_inf",
        "vecdist_overflow",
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
    let item = Uuid::from_u128(0x33703);
    let asset = Uuid::from_u128(0x933703);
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
    // `Ran` note handed after them (P4.6): the start reported its own list
    // and the sink is handed that same list, so a drive that dropped a code
    // or altered one fails here instead of passing on silence. Nothing else
    // may arrive in the window.
    match rx.recv_timeout(SETTLE) {
        Ok(RegionNote::Ran(ran)) => {
            assert!(!ran.is_empty(), "the finished start ran no event");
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
