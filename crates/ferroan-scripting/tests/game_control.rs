// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT

//! Q481's game-control, floater and point-at recording (P4.G9.7).
//!
//! The recording is `fixtures/script-oracle/gamecontrol.txt`, written by
//! `tools/script-oracle` from a real Phlox engine at the pin: one script
//! calling each of the row's seven functions, every chat line the run
//! produced — the three getters' answers said on channel 0 (each with a
//! string and a key-cast argument, because the engine declares the parameter
//! `key` where Phlox declares it `string`), the two `Command not implemented`
//! shouts on DEBUG_CHANNEL (`LSLSystemAPI.cs` 11328-11329 through
//! `NotImplemented` 278 and `ShoutError` 658-662), and the say after each
//! floater call, which arrives with no line of its own because
//! `llOpenFloater` sends the granter's viewer a LoadURL only when the
//! granter is a present, non-child agent (21169-21188) and this harness holds
//! no presence, while `llCloseFloater` is the pin's stub (21190-21194).
//! `gamecontrol.sha256` is that file's SHA-256, the per-set digest the oracle
//! tool writes beside every recording (Q432).
//!
//! The replay runs the same source through the region start — the production
//! path for a loaded prim's scripts — and compares every line. A run that
//! faulted or was killed would hand a `Fault` or `Killed` note instead of the
//! says, so the comparison also proves neither not-implemented call stopped
//! the script and neither floater call threw. The three tests beside it cover
//! the rest: the two other environments that install the names — the default
//! run, which compares the three getters' answers in one say because
//! `run_script` keeps only the first, and the quanta (scheduled) run, which
//! prints all seven, where a registration missing there would answer `nil` as
//! the JSON getters' review found (Q360) — and the compile surface, which
//! refuses the expression form of `llOpenFloater`'s call as the pin does, the
//! one place this row's declaration is not a recording's.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::sync::mpsc;
use std::time::Duration;

use ferroan_scripting::{
    CHANGED_REGION_START, DEBUG_CHANNEL, EngineLayout, ExecError, HostSay, RegionNote, RegionSink,
    ScriptThread, StartRouting,
};
use uuid::Uuid;

/// The pin the recording is of (REFERENCES.md, `OpenSim-Tranquillity`).
const PIN: &str = "7dbaf74dd6d4c520d31875b7e37a31fade29323a";

/// The longest a test waits for the script thread's scheduler loop.
const WAIT: Duration = Duration::from_secs(30);

/// The window that proves nothing more arrived.
const SETTLE: Duration = Duration::from_millis(500);

/// One recording: the lines `gamecontrol.txt` holds.
#[derive(Default)]
struct Recording {
    script: Option<String>,
    asset: Option<String>,
    says: Vec<HostSay>,
    run_state: Option<String>,
}

fn sha256_hex(bytes: &[u8]) -> String {
    use sha2::{Digest, Sha256};
    Sha256::digest(bytes)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

fn hex_decode(text: &str) -> Vec<u8> {
    assert!(text.len().is_multiple_of(2), "a half byte in the recording");
    (0..text.len() / 2)
        .map(|i| u8::from_str_radix(&text[2 * i..2 * i + 2], 16).unwrap())
        .collect()
}

/// `gamecontrol.txt`, after checking its digest, the pin and the engine.
fn recording() -> Recording {
    let text = include_str!("../../../fixtures/script-oracle/gamecontrol.txt");
    let digest = include_str!("../../../fixtures/script-oracle/gamecontrol.sha256");
    assert_eq!(
        digest.trim(),
        sha256_hex(text.as_bytes()),
        "gamecontrol.sha256 is not the digest of gamecontrol.txt"
    );
    let mut recording = Recording::default();
    for line in text.lines() {
        let (key, rest) = line
            .split_once(' ')
            .unwrap_or_else(|| panic!("a gamecontrol.txt line has no value: {line}"));
        match key {
            "pin" => assert_eq!(rest, PIN, "gamecontrol.txt is not the recording at the pin"),
            "engine" => {
                assert_eq!(
                    rest, "InWorldz.Phlox",
                    "gamecontrol.txt is not Phlox's recording"
                )
            }
            "script" => recording.script = Some(rest.to_owned()),
            "asset" => recording.asset = Some(rest.to_owned()),
            "said" => {
                let (channel, bytes) = rest.split_once(' ').expect("a said line has two words");
                recording.says.push(HostSay {
                    channel: channel.parse().unwrap(),
                    message: hex_decode(bytes),
                });
            }
            "run-state" => recording.run_state = Some(rest.to_owned()),
            other => panic!("unknown line in gamecontrol.txt: {other}"),
        }
    }
    assert!(recording.script.is_some() && recording.asset.is_some());
    assert!(recording.run_state.is_some());
    recording
}

/// The routing a region-start test hands the script thread, as the
/// script thread's own tests do: no stored choice, on a region with the
/// shipped ini's layout (Phlox the default, both engines loaded, no saved
/// state). Q481's source carries no `//YEngine:` header, so the routing
/// selects nothing and the start stays on Phlox.
fn test_routing() -> StartRouting {
    StartRouting {
        object: Uuid::nil(),
        flags: 0,
        layout: EngineLayout::from_region("InWorldz.Phlox", true, true),
    }
}

/// The notes one region start leaves, until the sink is quiet.
fn notes(rx: &mpsc::Receiver<RegionNote>) -> Vec<RegionNote> {
    let mut out = Vec::new();
    let mut wait = WAIT;
    while let Ok(note) = rx.recv_timeout(wait) {
        out.push(note);
        wait = SETTLE;
    }
    out
}

fn says(notes: &[RegionNote]) -> Vec<HostSay> {
    notes
        .iter()
        .flat_map(|note| match note {
            RegionNote::Says(says) => says.clone(),
            _ => Vec::new(),
        })
        .collect()
}

/// The whole run against the pin: every say in order — the three getters'
/// answers for both argument kinds, the two not-implemented shouts on
/// DEBUG_CHANNEL, each immediately before the say that follows its own call,
/// and the two floater calls silent — with the start finishing and no fault
/// or kill note. The two shouts carry the pin's text, so a binding that
/// shouted nothing, or different text, or stopped the script where the pin
/// goes on, fails here.
#[test]
fn the_game_control_run_matches_the_phlox_recording() {
    let recording = recording();
    let source = include_str!("../../../fixtures/script-oracle/gamecontrol.lsl");
    assert_eq!(
        recording.script.as_deref(),
        Some(sha256_hex(source.as_bytes()).as_str()),
        "the recording is not of gamecontrol.lsl"
    );
    assert_eq!(
        recording.run_state.as_deref(),
        Some("Waiting"),
        "the pin's script did not finish waiting"
    );
    let asset = Uuid::parse_str(recording.asset.as_deref().expect("an asset line")).unwrap();

    let mut worker = ScriptThread::start().unwrap();
    let (tx, rx) = mpsc::channel::<RegionNote>();
    let sink: RegionSink = Box::new(move |note| {
        let _ = tx.send(note);
    });
    let result = worker
        .region_start(
            Uuid::from_u128(0x4810_0001),
            asset,
            source.as_bytes(),
            CHANGED_REGION_START,
            true,
            sink,
            test_routing(),
        )
        .map(|_| ());
    assert!(
        result.is_ok(),
        "the region start did not finish: {result:?}"
    );
    let notes = notes(&rx);
    assert!(
        notes.iter().all(|note| matches!(note, RegionNote::Says(_))),
        "the start left a note other than says: {notes:?}"
    );
    assert_eq!(says(&notes), recording.says, "the says are not the pin's");

    // The two shouts are on DEBUG_CHANNEL, the channel the pin routes a
    // script error on (SlConst.cs 77); the row names both not-implemented
    // calls, so neither may be missing nor moved to channel 0.
    let shouts: Vec<&HostSay> = recording
        .says
        .iter()
        .filter(|say| say.channel == DEBUG_CHANNEL)
        .collect();
    assert_eq!(
        shouts.len(),
        2,
        "the recording holds two shouts, not {}",
        shouts.len()
    );
    for shout in shouts {
        let text = String::from_utf8(shout.message.clone()).expect("the shout is ASCII");
        assert!(
            text.starts_with("Script error: Command not implemented: ll"),
            "a shout is not the pin's not-implemented text: {text:?}"
        );
    }
    worker.stop().unwrap();
}

/// The default-script run resolves the three getters too, in the environment a
/// fresh default script runs in. The reads sit in one `llSay` because
/// `run_script` keeps the first say and drops the rest — `ll_say` returns once
/// the record already holds one (`executor.cpp` 418-420) — so three separate
/// lines would leave the buttons and axes answers computed and unobserved, and
/// a binding answering the wrong integer for either would pass here. One line
/// compares all three against the pin's no-data reads at once: -1, 0 and the
/// empty list's length 0 (`LSLSystemAPI.cs` 10537-10541). A getter this
/// environment did not install would fault the expression, and the run phase
/// returns a fault as an error (`executor.rs` 399-401), so the `unwrap` below
/// fails. The four calls beside the getters stay unobserved in this
/// environment for the same first-say reason; the quanta test below covers all
/// seven, its record taking every `print`.
#[test]
fn the_default_run_answers_the_three_getters() {
    let source = b"default\n{\n    state_entry()\n    {\n\
        llSay(0, \"mode \" + (string)llGetGameControlMode(\"not a key\") + \" buttons \" + (string)llGetGameControlModeButtons(\"not a key\") + \" axes \" + (string)llGetListLength(llGetGameControlModeAxes(\"not a key\")));\n\
    }\n}\n";
    let mut worker = ScriptThread::start().unwrap();
    let (say, _) = worker.run_script(source, true).unwrap();
    assert_eq!(
        say,
        HostSay {
            channel: 0,
            message: b"mode -1 buttons 0 axes 0".to_vec(),
        },
        "the default run did not answer all three getters"
    );
    worker.stop().unwrap();
}

/// The pin declares `llOpenFloater` void (`ISystemAPI.cs` 1066, its compiler
/// table `Defaults.cs` 4510-4516), so a script that uses the call's value does
/// not compile at the pin. The engine's table is what LSL resolves against and
/// it shipped this one `integer` (`builtins.txt` 324), so the expression form
/// used to compile here while the pin refused it;
/// `slua-patch/ll-declarations.patch` corrects the copy the build makes, the
/// two tables agree, and the engine refuses the same expression for the reason
/// the pin does: a void call's value is not a value (`logger.cc` 209, "May not
/// cast %s to %s"), the refusal every other void call's value meets. The
/// statement form the recording uses still runs and still says, so what the
/// correction removes is the call's value and not the name.
///
/// Nothing here is measured against a recording: the recording's call is a
/// statement (`gamecontrol.lsl`) and the fixture is unchanged. The pin's side of
/// the comparison is the pin's own compiler, run on the same expression: it
/// refuses the cast with "Cannot cast void to string" and the declaration with
/// "Cannot assign void to integer", while the statement form and an integer
/// call's value compile (`docs/found/Q481.md` records the verdicts and the
/// probe that printed them). The refusal is measured on the default-script run,
/// the path the two tests beside it use; the production region start is the
/// replay's, and its script calls the name as a statement.
#[test]
fn an_expression_form_of_the_floater_call_is_refused() {
    let source = b"default\n{\n    state_entry()\n    {\n\
        llSay(0, \"value \" + (string)llOpenFloater(\"floater\", \"\", []));\n\
    }\n}\n";
    let mut worker = ScriptThread::start().unwrap();
    match worker.run_script(source, true) {
        Err(ExecError::Compile(message)) => assert!(
            message.contains("May not cast none to string"),
            "the refusal is not the engine's void-value one: {message:?}"
        ),
        other => panic!("the expression form compiled, as it did before the patch: {other:?}"),
    }

    // The recording's own form, a statement call, still runs and still says.
    let source = b"default\n{\n    state_entry()\n    {\n\
        llOpenFloater(\"floater\", \"http://example.invalid/\", []);\n\
        llSay(0, \"after openfloater\");\n\
    }\n}\n";
    let (say, _) = worker.run_script(source, true).unwrap();
    assert_eq!(
        say,
        HostSay {
            channel: 0,
            message: b"after openfloater".to_vec(),
        },
        "the statement form did not run"
    );
    worker.stop().unwrap();
}

/// The quanta (scheduled) environment resolves the family on both builtin
/// tables, and a not-implemented call neither faults nor stops the script
/// there: that environment installs no `ll.Say`, so the shout is dropped the
/// way the OSSL placeholder's is, and the `after` print proves the call went
/// on. The getters answer the same three values, the axes pair reading the
/// empty list's length with Lua's `#`: `.` binds tighter than that unary
/// operator, so it takes the call's result and not the `ll` table, and the
/// length is the one thing a script can read of the answer, as the recording's
/// `axes` lines carry it.
#[test]
fn a_quanta_script_sees_the_family() {
    let source = br#"print(tostring(ll.GetGameControlMode("x")))
print(tostring(llcompat.GetGameControlMode("x")))
print(tostring(ll.GetGameControlModeButtons("x")))
print(tostring(llcompat.GetGameControlModeButtons("x")))
print(tostring(#ll.GetGameControlModeAxes("x")))
print(tostring(#llcompat.GetGameControlModeAxes("x")))
ll.PointAt(vector(1, 2, 3))
ll.StopPointAt()
print("after pointat")
ll.OpenFloater("f", "http://example.invalid/", {})
ll.CloseFloater("f")
print("after floaters")
"#;
    let mut worker = ScriptThread::start().unwrap();
    let run = worker.run_quanta(source, 0.001, 1.0).unwrap();
    assert_eq!(
        run.first_status, 0,
        "the script did not finish: {}",
        run.printed
    );
    let lines: Vec<&str> = run.printed.lines().collect();
    assert_eq!(
        lines,
        [
            "-1",
            "-1",
            "0",
            "0",
            "0",
            "0",
            "after pointat",
            "after floaters"
        ],
        "printed: {:?}",
        run.printed
    );
    worker.stop().unwrap();
}
