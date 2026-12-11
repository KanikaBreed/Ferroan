// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT

//! P4.F1.6 (Q340), the random numbers and keys, against the Phlox recording
//! in fixtures/script-oracle/random.txt. The recording is a real Phlox run at
//! the pin in docs/REFERENCES.md: sixteen deterministic verdict lines from
//! random.lsl (with random.slua its SLua twin, which is what runs here, since
//! the LSL form's `keyShape` calls `llListFindList`, which no binding in the
//! crate installs), and the throw script random-throw.lsl stopped by
//! iwIntRandRange(0, 2147483647). The random values behind the verdicts are
//! not compared; the row compares the range, the type and the equal-bound
//! result. Two of the sixteen are the pin's clamp boundary: `iwIntRand` at
//! `int.MaxValue` and at `int.MinValue` each answer inside the range
//! `Math.Min` over `max + 1` leaves, so the endpoint the clamp drops is
//! recorded as dropped (docs/found/Q340.md).

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::sync::mpsc;
use std::time::{Duration, Instant};

use ferroan_scripting::{
    CHANGED_REGION_START, EngineLayout, ExecError, RegionNote, RegionSink, ScriptThread,
    StartRouting,
};
use uuid::Uuid;

const RECORDING: &str = include_str!("../../../fixtures/script-oracle/random.txt");
const LSL: &str = include_str!("../../../fixtures/script-oracle/random.lsl");
const SLUA: &str = include_str!("../../../fixtures/script-oracle/random.slua");
const THROW_LSL: &str = include_str!("../../../fixtures/script-oracle/random-throw.lsl");

/// The revision the recording is of (REFERENCES.md, `OpenSim-Tranquillity`).
/// The verdicts a wrong revision produces can be the same words, so the line
/// is compared rather than skipped: D157 puts every recording but the Jolt
/// oracles at this revision, and a fixture regenerated at another one has to
/// fail here instead of being accepted.
const PIN: &str = "7dbaf74dd6d4c520d31875b7e37a31fade29323a";

/// The engine the recording was run on, under the name the recording carries.
const ENGINE: &str = "InWorldz.Phlox";

/// The LSL-mode check: this row's five functions, read back through the
/// engine's list entry type. The recording's type words come from the same
/// numbering (1 int, 2 float, 4 key), so "2 4 1 1 2" is what Phlox's llFrand,
/// llGenerateKey, iwIntRand, iwIntRandRange and iwFrandRange report there.
/// The three `iw*` names reach the engine through the patched compiler's LSL
/// routing (D167, the declarations at `slua-patch/ossl-builtins.txt` 73-75),
/// the path a real LSL script takes, so the case covers that routing's entry
/// types beside the two `ll` functions'.
const LSL_TYPES: &[u8] = b"default { state_entry() { float f = llFrand(5.0); key k = llGenerateKey(); integer a = iwIntRand(5); integer b = iwIntRandRange(1, 5); float c = iwFrandRange(0.0, 1.0); llSay(0, (string)llGetListEntryType([f], 0) + \" \" + (string)llGetListEntryType([k], 0) + \" \" + (string)llGetListEntryType([a], 0) + \" \" + (string)llGetListEntryType([b], 0) + \" \" + (string)llGetListEntryType([c], 0)); } }";

/// The recording's throw, in the SLua form, run bare: the script must stop.
const THROW_BARE: &[u8] =
    b"ll.Say(0, \"before\")\niw.IntRandRange(0, 2147483647)\nll.Say(0, \"after\")";

/// The same throw under pcall: the engine's error text names the call and
/// carries the wording the recording's shout carries.
const THROW_PCALL: &[u8] = b"local ok, err = pcall(iw.IntRandRange, 0, 2147483647)\nll.Say(0, \"ok=\" .. tostring(ok) .. \" err=\" .. tostring(err))";

/// Random.Next's message, which the recording's shout and the engine's error
/// both carry verbatim.
const RANDOM_NEXT_WORDING: &str = "'minValue' cannot be greater than maxValue";

/// The same five functions through the quanta entry, where `populate_print`
/// installs the family beside `begin_script`'s environment. Every line is a
/// verdict and not a number, for the reason the recording's own lines give:
/// the values are random and the row compares the range and the shape. The
/// integers go through `tonumber` before a comparison because this Luau fork
/// keeps integer and double values apart and refuses to compare them
/// (docs/found/Q340.md), and the key's line checks the two digits the pin's
/// version-4 GUID carries.
const QUANTA_LUA: &[u8] = b"local f = ll.Frand(5.0)\n\
                           print(tostring(f >= 0.0 and f <= 5.0))\n\
                           local k = tostring(ll.GenerateKey())\n\
                           print(tostring(#k == 36 and string.sub(k, 15, 15) == \"4\" and string.find(\"89ab\", string.sub(k, 20, 20), 1, true) ~= nil))\n\
                           local i = tonumber(iw.IntRand(100))\n\
                           print(tostring(i ~= nil and i >= 0 and i <= 100))\n\
                           local r = tonumber(iw.IntRandRange(1, 5))\n\
                           print(tostring(r ~= nil and r >= 1 and r <= 5))\n\
                           local g = iw.FrandRange(0.0, 1.0)\n\
                           print(tostring(g >= 0.0 and g <= 1.0))\n\
                           print(tostring(llcompat.Frand(5.0) >= 0.0 and llcompat.GenerateKey() ~= nil))\n";

/// The same five through the region-start entry, where `populate_start`
/// installs the family, in the LSL form a region script uses. It avoids
/// `llListFindList`, which no binding in the crate installs, and tests the
/// variant digit with four comparisons for that reason. `llGetSubString` is
/// zero-based, so 14 is the recording's character 15 and 19 its character 20.
const REGION_START_LSL: &[u8] = b"default { state_entry() { float f = llFrand(5.0); key k = llGenerateKey(); string s = (string)k; string v = llGetSubString(s, 19, 19); integer ok = 1; if (f < 0.0 || f > 5.0) ok = 0; if (llStringLength(s) != 36) ok = 0; if (llGetSubString(s, 14, 14) != \"4\") ok = 0; if (v != \"8\" && v != \"9\" && v != \"a\" && v != \"b\") ok = 0; integer i = iwIntRand(100); if (i < 0 || i > 100) ok = 0; integer r = iwIntRandRange(1, 5); if (r < 1 || r > 5) ok = 0; float g = iwFrandRange(0.0, 1.0); if (g < 0.0 || g > 1.0) ok = 0; llSay(0, (string)ok); } }";

fn sha256(bytes: &[u8]) -> String {
    use sha2::{Digest, Sha256};
    Sha256::digest(bytes)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

fn unhex(text: &str) -> Vec<u8> {
    assert!(
        text.len().is_multiple_of(2),
        "odd hex in random.txt: {text}"
    );
    (0..text.len() / 2)
        .map(|i| u8::from_str_radix(&text[2 * i..2 * i + 2], 16).unwrap())
        .collect()
}

struct Recording {
    script: String,
    slua: String,
    verdicts: Vec<String>,
    throw_script: String,
    throw_asset: String,
    throw_said: (i32, Vec<u8>),
    throw_state: String,
    throw_shout: (i32, Vec<u8>),
}

fn parse(text: &str) -> Recording {
    let mut rec = Recording {
        script: String::new(),
        slua: String::new(),
        verdicts: Vec::new(),
        throw_script: String::new(),
        throw_asset: String::new(),
        throw_said: (0, Vec::new()),
        throw_state: String::new(),
        throw_shout: (0, Vec::new()),
    };
    for line in text.lines() {
        let words: Vec<&str> = line.split(' ').collect();
        match words.as_slice() {
            ["pin", pin] => {
                assert_eq!(*pin, PIN, "random.txt is not the recording at the pin")
            }
            ["engine", engine] => assert_eq!(
                *engine, ENGINE,
                "random.txt was not recorded on the pinned Phlox engine"
            ),
            ["script", hash] => rec.script = (*hash).to_owned(),
            ["slua", hash] => rec.slua = (*hash).to_owned(),
            ["verdict", rest @ ..] => rec.verdicts.push(rest.join(" ")),
            ["throw", "script", hash] => rec.throw_script = (*hash).to_owned(),
            ["throw", "asset", asset] => rec.throw_asset = (*asset).to_owned(),
            ["throw", "said", channel, hex] => {
                rec.throw_said = (channel.parse().unwrap(), unhex(hex))
            }
            ["throw", "state", state] => rec.throw_state = (*state).to_owned(),
            ["throw", "shout", channel, hex] => {
                rec.throw_shout = (channel.parse().unwrap(), unhex(hex))
            }
            _ => panic!("unknown line in random.txt: {line}"),
        }
    }
    rec
}

/// The sixteen verdict lines, replayed on the Ferroan engine from the SLua
/// twin: every line must match the recording exactly, in order. The values
/// behind them are random; the words are not.
#[test]
fn the_random_verdicts_match_the_phlox_recording() {
    let rec = parse(RECORDING);
    assert_eq!(rec.script, sha256(LSL.as_bytes()), "random.lsl drifted");
    assert_eq!(rec.slua, sha256(SLUA.as_bytes()), "random.slua drifted");
    assert_eq!(
        rec.verdicts.len(),
        16,
        "the recording holds sixteen verdicts"
    );

    let mut worker = ScriptThread::start().unwrap();
    let (said, _) = worker
        .run_script(SLUA.as_bytes(), false)
        .expect("the verdict script ran");
    assert_eq!(said.channel, 0);
    let message = String::from_utf8(said.message).unwrap();
    let lines: Vec<&str> = message.split('\n').collect();
    assert_eq!(
        lines.len(),
        rec.verdicts.len(),
        "the script said a different number of lines"
    );
    for (got, want) in lines.iter().zip(&rec.verdicts) {
        assert_eq!(
            *got,
            want.as_str(),
            "a verdict line differs from the recording"
        );
    }
    worker.stop().unwrap();
}

/// The five functions in LSL mode, the form a real LSL script uses: the
/// entry types must be the ones the recording's type words are built from,
/// the three `iw*` names included through the patched compiler's routing.
#[test]
fn the_lsl_mode_random_functions_report_the_recorded_types() {
    let mut worker = ScriptThread::start().unwrap();
    let (said, _) = worker
        .run_script(LSL_TYPES, true)
        .expect("the LSL script ran");
    assert_eq!(said.channel, 0);
    assert_eq!(String::from_utf8_lossy(&said.message), "2 4 1 1 2");
    worker.stop().unwrap();
}

/// The throw the recording describes: iwIntRandRange(0, 2147483647) stops the
/// script. Phlox's facts are recorded (the say before, the shout on
/// DEBUG_CHANNEL naming the asset, the killed state); on Ferroan the bare call
/// must fault, and the pcall'd call must carry the same wording.
#[test]
fn the_wrap_throw_stops_the_script_as_the_recording_shows() {
    let rec = parse(RECORDING);
    assert_eq!(
        rec.throw_script,
        sha256(THROW_LSL.as_bytes()),
        "random-throw.lsl drifted"
    );
    assert_eq!(rec.throw_said, (0, b"before".to_vec()));
    assert_eq!(rec.throw_state, "Killed");
    assert_eq!(
        rec.throw_shout.0, 2147483647,
        "the shout is on DEBUG_CHANNEL"
    );
    let shout = String::from_utf8(rec.throw_shout.1.clone()).unwrap();
    assert!(
        shout.contains(&format!("Script {}", rec.throw_asset)),
        "the shout does not name the asset: {shout}"
    );
    assert!(
        shout.contains(RANDOM_NEXT_WORDING),
        "the shout does not carry Random.Next's message: {shout}"
    );

    let mut worker = ScriptThread::start().unwrap();
    let bare = worker.run_script(THROW_BARE, false);
    assert!(
        matches!(bare, Err(ExecError::Engine(_))),
        "the bare throw must stop the script: {bare:?}"
    );
    // The recording's `throw said 0 before` is a fact about delivery and not
    // only about the fault: Phlox handed over the say the script made before
    // the throwing call, and never handed `random-throw.lsl`'s "after".
    // `run_script` returns the fault alone, so this second run keeps every
    // say the bare script made and asserts both halves of the recording.
    let run = worker
        .run_script_says(THROW_BARE, false)
        .expect("the run recorded its says");
    assert_eq!(
        run.says.len(),
        1,
        "the pre-fault chat is not the one the recording carries: {:?}",
        run.says
    );
    assert_eq!(run.says[0].channel, 0, "the say is not on channel 0");
    assert_eq!(
        String::from_utf8_lossy(&run.says[0].message),
        "before",
        "the say delivered before the fault is not the recording's"
    );
    let fault = run.fault.expect("the script did not fault");
    assert!(
        fault.contains(RANDOM_NEXT_WORDING),
        "the fault does not carry Random.Next's message: {fault}"
    );
    let (said, _) = worker
        .run_script(THROW_PCALL, false)
        .expect("the pcall script ran");
    let message = String::from_utf8(said.message).unwrap();
    assert!(
        message.contains("ok=false"),
        "pcall did not see the throw: {message}"
    );
    assert!(
        message.contains("iwIntRandRange"),
        "the error does not name the call: {message}"
    );
    assert!(
        message.contains(RANDOM_NEXT_WORDING),
        "the error does not carry the recording's wording: {message}"
    );
    worker.stop().unwrap();
}

/// The routing a region start carries: no stored choice, on a region with the
/// shipped ini's layout, the routing `tests/region_trace.rs` uses. The source
/// compiles, so the routing decides nothing here.
fn routing() -> StartRouting {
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

/// The notes the sink was handed, inside a bound. A fault or a kill is the
/// one thing a `start.says` assertion cannot see, and the bound keeps a note
/// that never arrives from holding the test; `region_start` has already
/// returned by the time this runs, so the window is only for what is left.
fn drain(notes: &mpsc::Receiver<RegionNote>) {
    let until = Instant::now() + Duration::from_secs(1);
    loop {
        let left = until.saturating_duration_since(Instant::now());
        match notes.recv_timeout(left) {
            Ok(RegionNote::Fault(fault)) => panic!("the session faulted: {fault}"),
            Ok(RegionNote::Killed { message }) => panic!("the script was killed: {message}"),
            Ok(_) => {}
            Err(mpsc::RecvTimeoutError::Timeout) | Err(mpsc::RecvTimeoutError::Disconnected) => {
                break;
            }
        }
    }
}

/// The family installs at the third site too. `populate_print` builds the
/// environment `begin_script` and `run_quanta` use, so a name missing there
/// would leave a scheduled script calling nil while every test above passed.
/// This runs the recording's five through the quanta entry, and each line
/// says whether the call resolved and answered inside its bound.
#[test]
fn the_quanta_entry_resolves_the_random_family() {
    let mut worker = ScriptThread::start().unwrap();
    let run = worker
        .run_quanta(QUANTA_LUA, 0.001, 1.0)
        .expect("the quanta entry ran");
    assert_eq!(
        run.first_status, 0,
        "the quanta slice did not finish: {}",
        run.printed
    );
    let lines: Vec<&str> = run.printed.lines().collect();
    assert_eq!(lines.len(), 6, "printed: {:?}", run.printed);
    for (n, line) in lines.iter().enumerate() {
        assert_eq!(
            *line,
            "true",
            "verdict line {} is not true, so a name did not resolve or a bound \
             was missed: {}",
            n + 1,
            run.printed
        );
    }
    worker.stop().unwrap();
}

/// The same five through the region-start entry, where `populate_start`
/// builds the environment, in the LSL form a region script uses. The script
/// says "1" only when every call resolved and every bound held, so a missing
/// install fails it as a nil call and a wrong bound fails it as "0".
#[test]
fn the_region_start_entry_resolves_the_random_family() {
    let mut thread = ScriptThread::start().unwrap();
    let item = Uuid::from_u128(0x340F16);
    let asset = Uuid::from_u128(0x9340F16);
    let (sink, notes) = channel_sink();
    let start = thread
        .region_start(
            item,
            asset,
            REGION_START_LSL,
            CHANGED_REGION_START,
            true,
            sink,
            routing(),
        )
        .expect("the region start was accepted");
    drain(&notes);
    assert!(
        start.ran_state_entry,
        "the region start did not run state_entry"
    );
    assert!(
        !start.says_truncated,
        "the say outbox stopped at a cap: {:?}",
        start.says
    );
    assert_eq!(
        start.says.len(),
        1,
        "the start did not say exactly the one verdict: {:?}",
        start.says
    );
    assert_eq!(start.says[0].channel, 0, "the verdict is not on channel 0");
    assert_eq!(
        String::from_utf8_lossy(&start.says[0].message),
        "1",
        "a call did not resolve or a bound was missed in the region-start environment"
    );
    thread.stop().unwrap();
}
