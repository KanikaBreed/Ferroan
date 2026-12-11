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

use ferroan_scripting::{ExecError, ScriptThread};

const RECORDING: &str = include_str!("../../../fixtures/script-oracle/random.txt");
const LSL: &str = include_str!("../../../fixtures/script-oracle/random.lsl");
const SLUA: &str = include_str!("../../../fixtures/script-oracle/random.slua");
const THROW_LSL: &str = include_str!("../../../fixtures/script-oracle/random-throw.lsl");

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
            ["pin", _] | ["engine", _] => {}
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
