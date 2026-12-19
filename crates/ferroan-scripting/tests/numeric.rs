// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT

//! The P4.F1.11 numeric helpers (Q345) against the Phlox recording.
//!
//! The recording is `fixtures/script-oracle/numeric.txt`, written by
//! `tools/script-oracle` from a real Phlox engine on the pin, in five
//! sections. `values` runs `numeric.lsl` — 179 cases over the row's eleven
//! names — and says one line per case on channel 0 as the case name and the
//! answer's exact text: the vector script's own `F` and `V` functions write
//! each float as its sign, its 24-bit significand and its power of two
//! (`+8388608p-22` is 2.0), `+0` or `-0`, `+inf` or `-inf`, or `nan`, so an
//! answer one ulp off the pin's does not match, and every integer and string
//! answer goes across as `(string)`'s text. `numeric-cases.txt` is the name
//! and expression of every said line, both from the tool's one case list.
//!
//! The four gate sections are the row's evidence for the two paths the pin's
//! gate takes and for the two it does not. `max-denied` turns off
//! `Allow_osGetRezzingObject`, the key `osMax`'s body actually reads
//! (`LSLSystemAPI.cs` 12406-12410, TB288), and the script stops with the
//! gate's text. `perlin-off` turns off the master switch and
//! `osPerlinNoise2D` stops with its text, the bare `OsslCheck()` at 12190.
//! `max-other-key` turns off `Allow_osMax`, the key a port that read the
//! function's own name would read; the pin finds no line for
//! `osGetRezzingObject`, answers the threat test at `None`, and the script
//! says both its lines and stays `Waiting` — the negative control that tells
//! the two verdicts apart. `ungated-off` turns the master switch off a second
//! time, over the six names of the row the pin leaves ungated —
//! `osApproxEquals` in all six of its forms, `osMin`, `osRound`,
//! `osIsNotValidNumber`, `osIsUUID` and `osUnixTimeToTimestamp` — and all
//! eleven lines answer, which is the other half: a gate that stopped one of
//! them would be a gate the pin does not have.
//!
//! Every section is replayed here on the Ferroan engine through the entries
//! the production path uses, and the text must match the recording byte for
//! byte. The recording is the pin's own and its digest (`numeric.sha256`,
//! written by the oracle beside it) covers it, so the comparison is against
//! Phlox's answers, not a Ferroan round trip.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::collections::BTreeMap;
use std::sync::Arc;
use std::sync::mpsc;
use std::time::Duration;
use std::time::Instant;

use ferroan_config::Config;
use ferroan_scripting::{
    CHANGED_REGION_START, EngineLayout, HostSay, OsslGate, RanEvent, RegionNote, RegionSink,
    ScheduleError, ScriptThread, StartRouting,
};
use sha2::{Digest, Sha256};
use uuid::Uuid;

/// The pin the recording is of (REFERENCES.md, `OpenSim-Tranquillity`).
const PIN: &str = "7dbaf74dd6d4c520d31875b7e37a31fade29323a";

/// The longest a test waits for the script thread's scheduler loop.
const WAIT: Duration = Duration::from_secs(30);

/// The window that proves nothing more arrived.
const SETTLE: Duration = Duration::from_millis(500);

/// One of the row's eleven names, the recorded case that proves it and the
/// SLua call that reaches the same body through the scheduled entry.
struct Entry {
    /// The LSL name the patched compiler imports.
    name: &'static str,
    /// The recorded case, from the tool's one case list.
    case: &'static str,
    /// The SLua call the scheduled entry runs. The scheduled entry has no
    /// compiler to type an argument, so the values are written as the
    /// recording's expression reads and the tables are read directly.
    slua: &'static str,
    /// The recorded answer is the script's exact float text, so it is
    /// compared as a float bit for bit; the six integer and string answers
    /// are compared as the text they are.
    float: bool,
}

/// One case of every one of the eleven, each answering a value the
/// placeholder could not: every one says something other than the type's
/// zero, so a name left on its placeholder fails in all three entries.
const ELEVEN: [Entry; 11] = [
    Entry {
        name: "osApproxEquals",
        case: "approx_float_equal",
        slua: "ossl.osApproxEquals(1.0, 1.0)",
        float: false,
    },
    Entry {
        name: "osMax",
        case: "max_plain",
        slua: "ossl.osMax(1.0, 2.0)",
        float: true,
    },
    Entry {
        name: "osMin",
        case: "min_plain",
        slua: "ossl.osMin(1.0, 2.0)",
        float: true,
    },
    Entry {
        name: "osRound",
        case: "round_ndigits_two_half",
        slua: "ossl.osRound(0.125, 2)",
        float: true,
    },
    Entry {
        name: "osIsNotValidNumber",
        case: "not_valid_pos_inf",
        slua: "ossl.osIsNotValidNumber(math.huge)",
        float: false,
    },
    Entry {
        name: "osIsUUID",
        case: "is_uuid_real",
        slua: "ossl.osIsUUID(\"550e8400-e29b-41d4-a716-446655440000\")",
        float: false,
    },
    Entry {
        name: "osPerlinNoise2D",
        case: "perlin_two_octaves",
        slua: "ossl.osPerlinNoise2D(0.5, 0.5, 2, 0.5)",
        float: true,
    },
    Entry {
        name: "osUnixTimeToTimestamp",
        case: "timestamp_modern",
        slua: "ossl.osUnixTimeToTimestamp(1700000000)",
        float: false,
    },
    Entry {
        name: "iwClampInt",
        case: "clamp_int_reversed_bounds",
        slua: "iw.iwClampInt(2147483647, 2147483647, -2147483647 - 1)",
        float: false,
    },
    Entry {
        name: "iwClampFloat",
        case: "clamp_float_above",
        slua: "iw.iwClampFloat(20.0, 1.0, 10.0)",
        float: true,
    },
    Entry {
        name: "iwVerifyType",
        case: "verify_integer",
        slua: "iw.iwVerifyType(\"42\", 1)",
        float: false,
    },
];

fn sha256_hex(bytes: &[u8]) -> String {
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

/// One section of `numeric.txt`, after its own header lines.
#[derive(Default)]
struct Section {
    script: Option<String>,
    asset: Option<String>,
    says: Vec<HostSay>,
    status: Option<String>,
    on_run_queue: Option<String>,
    run_state: Option<String>,
    queue: Option<usize>,
}

/// `numeric.txt` by section, after checking its digest, the pin and the
/// engine, and that every case the tool lists has the line the engine said.
fn recording() -> BTreeMap<String, Section> {
    let text = include_str!("../../../fixtures/script-oracle/numeric.txt");
    let digest = include_str!("../../../fixtures/script-oracle/numeric.sha256");
    assert_eq!(
        digest.trim(),
        sha256_hex(text.as_bytes()),
        "numeric.sha256 is not the digest of numeric.txt"
    );
    let mut sections: BTreeMap<String, Section> = BTreeMap::new();
    let mut current: Option<String> = None;
    for line in text.lines() {
        let (key, rest) = line
            .split_once(' ')
            .unwrap_or_else(|| panic!("a numeric.txt line has no value: {line}"));
        match key {
            "pin" => assert_eq!(rest, PIN, "numeric.txt is not the recording at the pin"),
            "engine" => assert_eq!(
                rest, "InWorldz.Phlox",
                "numeric.txt was not recorded on the pinned Phlox engine"
            ),
            "section" => {
                current = Some(rest.to_owned());
                sections.entry(rest.to_owned()).or_default();
            }
            "script" => current_section(&mut sections, &mut current).script = Some(rest.to_owned()),
            "asset" => current_section(&mut sections, &mut current).asset = Some(rest.to_owned()),
            "status" => {
                current_section(&mut sections, &mut current).status = Some(rest.to_owned());
            }
            "on-run-queue" => {
                current_section(&mut sections, &mut current).on_run_queue = Some(rest.to_owned());
            }
            "run-state" => {
                current_section(&mut sections, &mut current).run_state = Some(rest.to_owned());
            }
            "queue" => {
                current_section(&mut sections, &mut current).queue = rest.parse().ok();
            }
            "said" => {
                let (channel, bytes) = rest.split_once(' ').expect("a said line has two words");
                current_section(&mut sections, &mut current)
                    .says
                    .push(HostSay {
                        channel: channel.parse().unwrap(),
                        message: hex_decode(bytes),
                    });
            }
            other => panic!("unknown line in numeric.txt: {other}"),
        }
    }
    let cases = value_cases();
    let values = &sections["values"];
    assert_eq!(
        cases.len(),
        values.says.len(),
        "one recording line per case in numeric-cases.txt"
    );
    assert!(!cases.is_empty(), "the case list is empty");
    sections
}

fn current_section<'a>(
    sections: &'a mut BTreeMap<String, Section>,
    current: &mut Option<String>,
) -> &'a mut Section {
    let name = current
        .as_deref()
        .expect("a numeric.txt line before the first section");
    sections.get_mut(name).expect("the section is registered")
}

/// The recording's value cases: the name and expression of every said line,
/// in the file's order.
fn value_cases() -> Vec<(&'static str, &'static str)> {
    include_str!("../../../fixtures/script-oracle/numeric-cases.txt")
        .lines()
        .map(|line| {
            line.split_once('\t')
                .unwrap_or_else(|| panic!("a case line has no tab: {line}"))
        })
        .collect()
}

/// The recorded answer of one value case: the bytes after its name and the
/// space the tool's script puts between them.
fn recorded_answer(recording: &BTreeMap<String, Section>, name: &str) -> Vec<u8> {
    let values = &recording["values"];
    let index = value_cases()
        .iter()
        .position(|(case, _)| *case == name)
        .unwrap_or_else(|| panic!("numeric-cases.txt has no {name} case"));
    let say = &values.says[index];
    assert_eq!(say.channel, 0, "the recorded {name} is not on channel 0");
    let prefix = format!("{name} ");
    say.message
        .strip_prefix(prefix.as_bytes())
        .unwrap_or_else(|| panic!("the recorded {name} does not start with its name"))
        .to_vec()
}

/// The whole recorded say of one value case: the name, the space and the
/// answer. That is what the tool's script says and what a replay of the same
/// line says, so a region start's says compare against it directly.
fn recorded_say(recording: &BTreeMap<String, Section>, name: &str) -> HostSay {
    let values = &recording["values"];
    let index = value_cases()
        .iter()
        .position(|(case, _)| *case == name)
        .unwrap_or_else(|| panic!("numeric-cases.txt has no {name} case"));
    values.says[index].clone()
}

fn gate(ini: &str) -> Arc<OsslGate> {
    Arc::new(
        OsslGate::new(&Config::parse(ini).expect("the [OSSL] text parses"))
            .expect("the gate reads"),
    )
}

/// The routing a region-start test hands the script thread: no stored
/// choice, on a region with the shipped ini's layout (Phlox the default, both
/// engines loaded, no saved state). The row's sources carry no `//YEngine:`
/// header, so the routing selects nothing and the start stays on Phlox.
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

/// The ran-event traces one start left, in order. Q240's timer row added the
/// note: a region start that completed events hands them to the sink beside its
/// says (`hand_ran`, `crates/ferroan-scripting/src/thread.rs` 1134-1138), so a
/// test written before it that allowed says alone fails on a note main's own
/// drive makes. The three tests below compare this against the state entry
/// alone and then exclude every other kind of note, which is what keeps their
/// point — that nothing stopped the script — intact.
fn ran_events(notes: &[RegionNote]) -> Vec<Vec<(RanEvent, bool)>> {
    notes
        .iter()
        .filter_map(|note| match note {
            RegionNote::Ran(events) => Some(events.clone()),
            _ => None,
        })
        .collect()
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

fn start(
    worker: &ScriptThread,
    item: u128,
    asset: Uuid,
    source: &[u8],
) -> (Result<(), ScheduleError>, Vec<RegionNote>) {
    let (tx, rx) = mpsc::channel::<RegionNote>();
    let sink: RegionSink = Box::new(move |note| {
        let _ = tx.send(note);
    });
    let result = worker
        .region_start(
            Uuid::from_u128(item),
            asset,
            source,
            CHANGED_REGION_START,
            true,
            sink,
            test_routing(),
            // The URL module the four `ll*` URL calls read (P4.F3.9, Q373);
            // the numeric row's scripts never call them, so this start is
            // handed no module and they would answer the pin's no-module
            // returns (LSLSystemAPI.cs 15393-15422) if one ran.
            None,
        )
        .map(|_| ());
    (result, notes(&rx))
}

/// The termination reason a killed section recorded, after checking the kill
/// and the queue the pin recorded with it.
fn kill_status(section: &Section) -> String {
    let status = section.status.as_deref().expect("a status line");
    assert!(
        status.contains("RunState=Killed") && status.contains("GeneralEnable=False"),
        "the pin did not record the kill: {status}"
    );
    assert_eq!(section.on_run_queue.as_deref(), Some("false"));
    status
        .split_once("terminated=")
        .map(|(_, message)| message.to_owned())
        .expect("the status records the termination reason")
}

/// All 179 recorded cases, replayed on the default-script entry: one run of
/// `numeric.lsl` says the recorded text byte for byte, in order.
///
/// The digest check in [`recording`] ties the file to `numeric.sha256`, the
/// oracle's own, and the `script` line ties it to the script the tool wrote,
/// so what is compared here is the pin's answers and not a Ferroan round
/// trip.
#[test]
fn the_numeric_values_match_the_phlox_recording() {
    let recording = recording();
    let values = &recording["values"];
    let source = include_str!("../../../fixtures/script-oracle/numeric.lsl");
    assert_eq!(
        values.script.as_deref(),
        Some(sha256_hex(source.as_bytes()).as_str()),
        "the recording is not of numeric.lsl"
    );
    assert_eq!(
        values.queue,
        Some(0),
        "the recording left events in the queue"
    );

    // The recorded script calls each of the eleven by name, and the case list
    // and the script come from the tool's one list, so a name the list dropped
    // cannot pass unnoticed behind a shorter comparison.
    for entry in &ELEVEN {
        assert!(
            source.contains(entry.name),
            "numeric.lsl does not call {} and numeric-cases.txt has no case of it",
            entry.name
        );
    }

    let cases = value_cases();
    let mut worker = ScriptThread::start().unwrap();
    let run = worker.run_script_says(source.as_bytes(), true).unwrap();
    worker.stop().unwrap();
    assert_eq!(
        run.fault, None,
        "the run stopped before the end of the 179 cases"
    );
    assert_eq!(
        run.says.len(),
        values.says.len(),
        "Ferroan said {} lines, the recording says {}",
        run.says.len(),
        values.says.len()
    );
    for (index, (got, want)) in run.says.iter().zip(&values.says).enumerate() {
        let (name, _) = cases[index];
        assert_eq!(got.channel, 0, "case {name} did not say on channel 0");
        assert_eq!(
            got.message,
            want.message,
            "case {name}: Ferroan says {:?}, the Phlox recording says {:?}",
            String::from_utf8_lossy(&got.message),
            String::from_utf8_lossy(&want.message)
        );
    }
}

/// One case of every one of the row's eleven names through the region start —
/// the entry the production path runs a loaded prim's LSL on, and the one
/// `populate_start` installs the family for. `numeric.lsl`'s prelude is the
/// tool's own exact-text functions, so the source is that prelude and a
/// `default` saying the eleven lines with the tool's own expressions, and
/// each expected answer is the pin's recorded bytes.
///
/// Eleven lines, not 179: one drive of a held start hands out at most
/// [`START_SAYS`] says, and the values run above carries the rest.
///
/// The verdict is collected from the sink across every drive, not read off
/// the first drive's flags: a drive is bounded — eight windows of 2.5 ms of
/// script time, `script.region-start-slices` — so on a slow or loaded host
/// the first drive stops with `state_entry` still in flight and the script
/// thread's scheduler drives the rest without a further call. The
/// accommodation is the colour replay helper's, from Q354's CI-fix round.
/// The script's start is its `state_entry` alone, so the drive that
/// completes the handler is the drive that finishes, and every drive hands
/// its says before its ran list, which leaves the run whole by the time
/// the completion arrives: the first drive's says are the head of the run,
/// and the recording's eleven lines are the whole of it.
#[test]
fn a_region_start_sees_the_phlox_numeric_values() {
    let recording = recording();
    let full = include_str!("../../../fixtures/script-oracle/numeric.lsl");
    let prelude = &full[..full
        .find("default\n")
        .expect("numeric.lsl has no default state")];
    assert!(
        prelude.contains("string F(float f)") && prelude.contains("string V(vector v)"),
        "numeric.lsl does not start with the exact-text functions"
    );
    let cases = value_cases();
    let mut source = String::from(prelude);
    source.push_str("default\n{\n    state_entry()\n    {\n");
    let mut expected = Vec::new();
    for entry in &ELEVEN {
        let (_, expr) = cases
            .iter()
            .find(|(listed, _)| *listed == entry.case)
            .unwrap_or_else(|| panic!("numeric-cases.txt has no {} case", entry.case));
        source.push_str(&format!(
            "        llSay(0, \"{} \" + {expr});\n",
            entry.case
        ));
        expected.push(recorded_say(&recording, entry.case));
    }
    source.push_str("    }\n}\n");

    let mut worker = ScriptThread::start().unwrap();
    let item = Uuid::from_u128(0x3450_0001);
    let asset = Uuid::parse_str("00000000-0000-0000-0000-000000003459").unwrap();
    let (tx, rx) = mpsc::channel::<RegionNote>();
    let sink: RegionSink = Box::new(move |note| {
        let _ = tx.send(note);
    });
    let opened = worker
        .region_start(
            item,
            asset,
            source.as_bytes(),
            CHANGED_REGION_START,
            true,
            sink,
            test_routing(),
            // No URL module: the numeric row's scripts never call the four
            // `ll*` URL calls (P4.F3.9, Q373), as in the helper's start above.
            None,
        )
        .unwrap();
    // Collected across every drive until the `state_entry` completion
    // arrives, because the first drive's flags are a host-speed contract
    // (the doc above): the run ends with the completion, and every drive
    // hands its says before its ran list.
    let mut run: Vec<HostSay> = Vec::new();
    let mut traces: Vec<Vec<(RanEvent, bool)>> = Vec::new();
    let mut completed = false;
    let deadline = Instant::now() + WAIT;
    while !completed {
        let left = deadline.saturating_duration_since(Instant::now());
        match rx.recv_timeout(left) {
            Ok(RegionNote::Says(says)) => run.extend(says),
            Ok(RegionNote::Ran(events)) => {
                completed = events
                    .iter()
                    .any(|&(event, ran_ok)| event == RanEvent::StateEntry && ran_ok);
                traces.push(events);
            }
            Ok(other) => panic!("the sink got {other:?}"),
            Err(error) => panic!(
                "the region start did not finish within {WAIT:?}: {error}, \
                 after {} said lines",
                run.len()
            ),
        }
    }
    // The timing-independent readout stays on the first drive's record:
    // eleven says cannot reach the [`START_SAYS`] outbox cap on any drive,
    // split or whole.
    assert!(!opened.says_truncated, "the start's says were cut short");
    // The answer is the first drive's says and the run is every drive's:
    // the same lines on a fast host, the answer the head of the run on a
    // loaded one.
    assert!(
        run.starts_with(&opened.says),
        "the first drive's {} says are not the head of the run's {}: the \
         answer is not a prefix once the drives split",
        opened.says.len(),
        run.len()
    );
    assert_eq!(run, expected, "the says every drive recorded");
    // The settle window proves nothing more arrived: no second trace, no
    // fault, no kill. The events are the state entry alone, the generated
    // script carrying no other handler for the start to run.
    while let Ok(note) = rx.recv_timeout(SETTLE) {
        match note {
            RegionNote::Ran(events) => traces.push(events),
            other => panic!("a note arrived inside the settle window: {other:?}"),
        }
    }
    assert_eq!(
        traces,
        vec![vec![(RanEvent::StateEntry, true)]],
        "the start's ran events are not the state entry alone"
    );
    assert!(
        worker.region_state(item).unwrap().is_some(),
        "the finished start stays held"
    );
    worker.stop().unwrap();
}

/// The same eleven answers through the scheduled entry, which is the one
/// `populate_print` installs the family for: a SLua script reads the two
/// tables the patched compiler routes `os*` and `iw*` calls from, and each of
/// the eleven prints the value the pin recorded.
///
/// The five float answers are compared as floats, bit for bit, because the
/// recording writes them in the script's exact text and Luau's `tostring`
/// writes a number as the shortest text that reads back as the same double;
/// the engine holds an LSL float as a double holding a float value, so the
/// text reads back to the answer's exact float. The six integer and string
/// answers are compared as the text they are.
#[test]
fn a_scheduled_script_sees_the_phlox_numeric_values() {
    let recording = recording();
    let mut source = String::new();
    let mut wanted: Vec<(f32, Option<String>)> = Vec::new();
    for entry in &ELEVEN {
        source.push_str(&format!("print(tostring({}))\n", entry.slua));
        let answer = String::from_utf8(recorded_answer(&recording, entry.case)).unwrap();
        wanted.push((
            if entry.float {
                exact_float(&answer)
            } else {
                f32::NAN
            },
            if entry.float { None } else { Some(answer) },
        ));
    }

    let mut worker = ScriptThread::start().unwrap();
    let mut slice = worker
        .begin_script(1, source.as_bytes(), 0.001, 1.0)
        .unwrap();
    let mut steps = 0;
    while slice.status == 1 && steps < 64 {
        slice = worker.resume_script(1).unwrap();
        steps += 1;
    }
    worker.stop().unwrap();
    assert_eq!(
        slice.status, 0,
        "the script did not finish: {}",
        slice.printed
    );
    let printed: Vec<&str> = slice.printed.lines().collect();
    assert_eq!(
        printed.len(),
        ELEVEN.len(),
        "printed {:?}, wanted {} lines",
        slice.printed,
        ELEVEN.len()
    );
    for ((entry, (want_float, want_text)), line) in ELEVEN.iter().zip(&wanted).zip(&printed) {
        match want_text {
            Some(want) => assert_eq!(*line, want.as_str(), "case {}", entry.case),
            None => {
                let got: f32 = (*line).parse::<f64>().unwrap() as f32;
                assert!(
                    (got.is_nan() && want_float.is_nan()) || got.to_bits() == want_float.to_bits(),
                    "case {}: the scheduled entry printed {line}, the recording's is {want_float:e}",
                    entry.case
                );
            }
        }
    }
}

/// The three `iw*` bodies through the other key: the cut name an SLua script
/// calls them by, which the shim binds beside the full name the patched
/// compiler imports (D124, D167) — `register_iw` for `VerifyType`, whose
/// marker carries the `IW_` prefix, and `register_numeric` for the two
/// arithmetic `iwClamp*` bodies, which have no marker. The test above drives
/// the full name only, so this is the key nothing else reaches, and a key
/// that is not there
/// is not a wrong answer but a fault: `iw.ClampInt` reads nil, and calling it
/// stops the script. Each name's type is therefore printed and asserted before
/// the count is compared, and each call is guarded by its own type, so a
/// missing key prints its nil and is skipped and the assertion names it rather
/// than leaving the engine to report a bare "runtime error" from inside
/// `begin_script`. Every answer is then the recorded case its full name
/// answers, both keys reaching one body.
#[test]
fn the_iw_cut_names_reach_the_same_bodies() {
    // The cut key, the call an SLua script writes, the recorded case it must
    // answer, and whether that answer is the script's exact float text.
    const CUT: [(&str, &str, &str, bool); 3] = [
        (
            "ClampInt",
            "iw.ClampInt(2147483647, 2147483647, -2147483647 - 1)",
            "clamp_int_reversed_bounds",
            false,
        ),
        (
            "ClampFloat",
            "iw.ClampFloat(20.0, 1.0, 10.0)",
            "clamp_float_above",
            true,
        ),
        (
            "VerifyType",
            "iw.VerifyType(\"42\", 1)",
            "verify_integer",
            false,
        ),
    ];

    let recording = recording();
    let mut source = String::new();
    for (key, _, _, _) in CUT {
        source.push_str(&format!("print(tostring(type(iw.{key})))\n"));
    }
    let mut wanted: Vec<(f32, Option<String>)> = Vec::new();
    for (key, call, case, float) in CUT {
        source.push_str(&format!(
            "if type(iw.{key}) == \"function\" then print(tostring({call})) end\n"
        ));
        let answer = String::from_utf8(recorded_answer(&recording, case)).unwrap();
        wanted.push((
            if float {
                exact_float(&answer)
            } else {
                f32::NAN
            },
            if float { None } else { Some(answer) },
        ));
    }

    let mut worker = ScriptThread::start().unwrap();
    let mut slice = worker
        .begin_script(1, source.as_bytes(), 0.001, 1.0)
        .unwrap();
    let mut steps = 0;
    while slice.status == 1 && steps < 64 {
        slice = worker.resume_script(1).unwrap();
        steps += 1;
    }
    worker.stop().unwrap();
    assert_eq!(
        slice.status, 0,
        "the script did not finish: {}",
        slice.printed
    );

    let printed: Vec<&str> = slice.printed.lines().collect();
    // The types first: a guarded call that found no function prints nothing, so
    // the line count alone would report five lines for three names and leave the
    // reader to work out which key was missing.
    for ((key, _, _, _), line) in CUT.iter().zip(&printed) {
        assert_eq!(
            *line, "function",
            "iw.{key} is not a function in the scheduled entry, so a script \
             calling the cut name faults instead of reaching the body"
        );
    }
    assert_eq!(
        printed.len(),
        CUT.len() * 2,
        "printed {:?}, wanted {} lines",
        slice.printed,
        CUT.len() * 2
    );
    for (((_, _, case, _), (want_float, want_text)), line) in
        CUT.iter().zip(&wanted).zip(printed[CUT.len()..].iter())
    {
        match want_text {
            Some(want) => assert_eq!(*line, want.as_str(), "case {case}"),
            None => {
                let got: f32 = (*line).parse::<f64>().unwrap() as f32;
                assert!(
                    (got.is_nan() && want_float.is_nan()) || got.to_bits() == want_float.to_bits(),
                    "case {case}: the scheduled entry printed {line}, the \
                     recording's is {want_float:e}"
                );
            }
        }
    }
}

/// `osMax` under the key its body reads, against the pin: the script says
/// "before", `osMax(1.5, 2.5)` stops it with the gate's text, the stop's shout
/// carries the asset key on DEBUG_CHANNEL with the recorded bytes, the start
/// answers the pin's termination reason, and the item is no longer held.
/// "after" is never said.
#[test]
fn the_named_gate_key_stops_os_max() {
    let recording = recording();
    let section = &recording["max-denied"];
    let source = include_str!("../../../fixtures/script-oracle/numeric-max-denied.lsl");
    assert_eq!(
        section.script.as_deref(),
        Some(sha256_hex(source.as_bytes()).as_str()),
        "the recording is not of numeric-max-denied.lsl"
    );
    let terminated = kill_status(section);
    assert!(
        terminated.contains("osGetRezzingObject"),
        "the recorded stop is not the named key's: {terminated}"
    );
    let asset = Uuid::parse_str(section.asset.as_deref().expect("an asset line")).unwrap();

    let mut worker = ScriptThread::start().unwrap();
    worker
        .set_ossl_gate(gate("[OSSL]\nAllow_osGetRezzingObject = false\n"))
        .unwrap();
    let item = Uuid::from_u128(0x3450_0011);
    let (result, notes) = start(&worker, item.as_u128(), asset, source.as_bytes());
    assert_eq!(result, Err(ScheduleError::Engine(terminated.clone())));
    assert_eq!(says(&notes), section.says, "the says are not the pin's");
    assert!(
        matches!(notes.last(), Some(RegionNote::Killed { message }) if *message == terminated),
        "the last note is not the pin's stop: {notes:?}"
    );
    assert!(
        worker.region_state(item).unwrap().is_none(),
        "the stopped script is still held"
    );
    worker.stop().unwrap();
}

/// `osPerlinNoise2D` under the master switch, against the pin: the body's
/// first statement is the bare `OsslCheck()` (`LSLSystemAPI.cs` 12190), so the
/// switch alone stops it, with the switch's own text and no named key in it.
#[test]
fn the_master_switch_stops_os_perlin_noise() {
    let recording = recording();
    let section = &recording["perlin-off"];
    let source = include_str!("../../../fixtures/script-oracle/numeric-perlin-off.lsl");
    assert_eq!(
        section.script.as_deref(),
        Some(sha256_hex(source.as_bytes()).as_str()),
        "the recording is not of numeric-perlin-off.lsl"
    );
    let terminated = kill_status(section);
    assert_eq!(
        terminated, "OSSL Permission Error: All unsafe OSSL funtions disabled",
        "the recorded stop is not the master switch's"
    );
    let asset = Uuid::parse_str(section.asset.as_deref().expect("an asset line")).unwrap();

    let mut worker = ScriptThread::start().unwrap();
    worker
        .set_ossl_gate(gate("[OSSL]\nAllowOSFunctions = false\n"))
        .unwrap();
    let item = Uuid::from_u128(0x3450_0012);
    let (result, notes) = start(&worker, item.as_u128(), asset, source.as_bytes());
    assert_eq!(result, Err(ScheduleError::Engine(terminated.clone())));
    assert_eq!(says(&notes), section.says, "the says are not the pin's");
    assert!(
        matches!(notes.last(), Some(RegionNote::Killed { message }) if *message == terminated),
        "the last note is not the pin's stop: {notes:?}"
    );
    worker.stop().unwrap();
}

/// The negative control (TB288): `Allow_osMax` is not the key `osMax`'s body
/// reads, so turning it off stops nothing. The pin finds no line for
/// `osGetRezzingObject`, answers the threat test at `None`, and the script
/// says both its lines and stays `Waiting`. A port that gated `osMax` on its
/// own name — the mistake this key invites — stops here and fails.
#[test]
fn the_wrong_gate_key_does_not_stop_os_max() {
    let recording = recording();
    let section = &recording["max-other-key"];
    let source = include_str!("../../../fixtures/script-oracle/numeric-max-other-key.lsl");
    assert_eq!(
        section.script.as_deref(),
        Some(sha256_hex(source.as_bytes()).as_str()),
        "the recording is not of numeric-max-other-key.lsl"
    );
    assert_eq!(section.run_state.as_deref(), Some("Waiting"));
    assert_eq!(
        section.says.len(),
        2,
        "the pin recorded {} says, not the two the script makes",
        section.says.len()
    );
    assert!(
        section.status.is_none() && section.on_run_queue.is_none(),
        "the pin recorded a kill for a key it does not read"
    );

    let mut worker = ScriptThread::start().unwrap();
    worker
        .set_ossl_gate(gate("[OSSL]\nAllow_osMax = false\n"))
        .unwrap();
    let (result, notes) = start(&worker, 0x3450_0013, Uuid::nil(), source.as_bytes());
    result.unwrap();
    assert_eq!(says(&notes), section.says, "the says are not the pin's");
    // The start hands the pin's says and the events it ran, and nothing
    // else. The ran note is Q240's timer row: a region start that completed
    // events hands them as `RegionNote::Ran` beside the says, so the
    // exclusion below is that no `Fault` and no `Killed` accompanies them,
    // which is what this section's own point means: the gate stops nothing
    // here. The events are the state entry alone: the script's whole work
    // sits inside it and the start stays `Waiting`.
    assert_eq!(
        ran_events(&notes),
        vec![vec![(RanEvent::StateEntry, true)]],
        "the max-other-key start's ran events are not the state entry alone: {notes:?}"
    );
    assert!(
        notes
            .iter()
            .all(|note| matches!(note, RegionNote::Says(_) | RegionNote::Ran(_))),
        "the max-other-key start left a note other than the pin's says and its ran events: {notes:?}"
    );
    worker.stop().unwrap();
}

/// The other half of the gate (Q345): the master switch off stops `osMax` and
/// `osPerlinNoise2D`, and must stop nothing else in this row. Six of the
/// eleven names carry no `OsslCheck()` at the pin — `osApproxEquals` in all six
/// of its forms, `osMin`, `osRound`, `osIsNotValidNumber`, `osIsUUID` and
/// `osUnixTimeToTimestamp` (`LSLSystemAPI.cs` 12284-12343, 12413-12416,
/// 12428-12433 and 12568-12571, every one of those bodies' own doc comment
/// reading "ungated upstream") — and Q418's placeholder stopped every declared
/// `os*` name on the master switch, so binding these bodies moves them from
/// stopped to answering. That move is the pin's, and before this section
/// nothing recorded it: a port that gated any one of the six on
/// `ossl_master_stop()` passed every test binary of the crate, which is why the
/// section exists. The pin answers all eleven lines and stays `Waiting`.
#[test]
fn the_master_switch_does_not_stop_the_ungated_names() {
    let recording = recording();
    let section = &recording["ungated-off"];
    let source = include_str!("../../../fixtures/script-oracle/numeric-ungated-off.lsl");
    assert_eq!(
        section.script.as_deref(),
        Some(sha256_hex(source.as_bytes()).as_str()),
        "the recording is not of numeric-ungated-off.lsl"
    );
    assert_eq!(section.run_state.as_deref(), Some("Waiting"));
    assert_eq!(
        section.says.len(),
        11,
        "the pin recorded {} says, not the eleven the script makes",
        section.says.len()
    );
    assert!(
        section.status.is_none() && section.on_run_queue.is_none(),
        "the pin recorded a kill for names its gate does not read"
    );

    let mut worker = ScriptThread::start().unwrap();
    worker
        .set_ossl_gate(gate("[OSSL]\nAllowOSFunctions = false\n"))
        .unwrap();
    let (result, notes) = start(&worker, 0x3450_0016, Uuid::nil(), source.as_bytes());
    result.unwrap();
    assert_eq!(says(&notes), section.says, "the says are not the pin's");
    // The start hands the pin's says and the events it ran, and nothing
    // else. The ran note is Q240's timer row: a region start that completed
    // events hands them as `RegionNote::Ran` beside the says, so the
    // exclusion below is that no `Fault` and no `Killed` accompanies them,
    // which is what this section's own point means: the gate stops nothing
    // here. The events are the state entry alone: the script's whole work
    // sits inside it and the start stays `Waiting`.
    assert_eq!(
        ran_events(&notes),
        vec![vec![(RanEvent::StateEntry, true)]],
        "the ungated-off start's ran events are not the state entry alone: {notes:?}"
    );
    assert!(
        notes
            .iter()
            .all(|note| matches!(note, RegionNote::Says(_) | RegionNote::Ran(_))),
        "the ungated-off start left a note other than the pin's says and its ran events: {notes:?}"
    );
    worker.stop().unwrap();
}

/// The readouts of one limit id, counted from the diag metrics. Only
/// [`the_octave_bound_refuses_a_count_the_pin_would_run`] in this file raises
/// `script.perlin-octaves`, so the delta over its own runs is sound with
/// cargo's test threads.
fn refuse_hits(id: &str) -> u64 {
    let prefix = format!("ferroan_limit_hits_total{{limit=\"{id}\",action=\"refuse\"}} ");
    ferroan_diag::metrics()
        .lines()
        .find_map(|line| line.strip_prefix(&prefix))
        .and_then(|count| count.trim().parse().ok())
        .unwrap_or(0)
}

/// The octave bound (Q345), which the pin does not have. Its loop runs whatever
/// count a script hands it (`TerrainUtil.cs` 110-122), so
/// `osPerlinNoise2D(0.5, 0.5, 2000000000, 0.5)` runs the nine-cell noise chain
/// about two billion times over on the one thread every region's scripts and
/// the region frame's blocking commands share. Ferroan refuses a count above
/// `PERLIN_OCTAVES_MAX` in the shim — 1,024, the largest whose every
/// `Math.Pow(2, i)` is finite on the runtime the pin runs on — before the loop,
/// reports the crossing as `script.perlin-octaves` with the count asked for, and
/// stops the script. A count at the cap answers and leaves no readout, so a cap
/// set too low fails here and one set too high fails on the count over it.
#[test]
fn the_octave_bound_refuses_a_count_the_pin_would_run() {
    // 1,024 and 1,025 are `PERLIN_OCTAVES_MAX` and one over it.
    const AT_CAP: &str = concat!(
        "default\n{\n    state_entry()\n    {\n",
        "        float f = osPerlinNoise2D(0.5, 0.5, 1024, 0.5);\n",
        "        llSay(0, \"answer \" + (string)f);\n",
        "    }\n}\n",
    );
    const OVER: &str = concat!(
        "default\n{\n    state_entry()\n    {\n",
        "        llSay(0, \"before\");\n",
        "        float f = osPerlinNoise2D(0.5, 0.5, 1025, 0.5);\n",
        "        llSay(0, \"after \" + (string)f);\n",
        "    }\n}\n",
    );
    let texts = |notes: &[RegionNote]| -> Vec<String> {
        says(notes)
            .iter()
            .map(|say| String::from_utf8_lossy(&say.message).into_owned())
            .collect()
    };

    let mut worker = ScriptThread::start().unwrap();

    // A count at the cap runs the whole chain and says its answer.
    let before = refuse_hits(ferroan_diag::SCRIPT_PERLIN_OCTAVES);
    let (result, notes) = start(&worker, 0x3450_0014, Uuid::nil(), AT_CAP.as_bytes());
    result.unwrap();
    let said = texts(&notes);
    assert_eq!(
        said.len(),
        1,
        "the script at the cap should say one line: {said:?}"
    );
    assert!(
        said[0].starts_with("answer "),
        "the script at the cap should answer: {said:?}"
    );
    assert_eq!(
        refuse_hits(ferroan_diag::SCRIPT_PERLIN_OCTAVES),
        before,
        "a count at the cap is not a crossing"
    );

    // One over the cap: the call is refused before the loop, the script never
    // reaches its second say, and the crossing leaves one readout.
    let before = refuse_hits(ferroan_diag::SCRIPT_PERLIN_OCTAVES);
    let (result, notes) = start(&worker, 0x3450_0015, Uuid::nil(), OVER.as_bytes());
    let said = texts(&notes);
    assert!(
        said.iter().all(|text| !text.starts_with("after ")),
        "the refused call let the script on: {said:?}"
    );
    assert!(
        said.iter().any(|text| text == "before"),
        "the script should have run up to the call: {said:?}"
    );
    assert!(
        result.is_err(),
        "the refused call should stop the script, got {result:?}"
    );
    assert_eq!(
        refuse_hits(ferroan_diag::SCRIPT_PERLIN_OCTAVES),
        before + 1,
        "the refusal should be reported as script.perlin-octaves"
    );
    // The counter above carries the id and nothing else — it matches the
    // metric line's own labels and throws them away — so `docs/LIMITS.md`'s
    // promise for this row ("the readout's observed value is the count asked
    // for") was unasserted: a bridge handing over the cap in place of the
    // count, or zero, would still move the counter. The rendered line is
    // asserted here in the shape this repository already uses for the same
    // promise (`crates/ferroan-region/src/inventory.rs` 687-691 and
    // `crates/ferroan-scene/src/frame.rs` 29803), carrying the bound, the
    // count and the route the shim hands over at `executor.cpp` 3997-4002
    // through `executor.rs` 3805-3811.
    let report = ferroan_diag::render();
    assert!(
        report.contains(
            "limit script.perlin-octaves hard refuse configured=1024 observed=1025 route=script.perlin"
        ),
        "the refusal's readout should carry the bound and the count asked for: {report}"
    );
    worker.stop().unwrap();
}

/// The script's exact float text (`F` in `numeric.lsl`) as the float it names.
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
            // Exact in f64: a 24-bit integer times a power of two inside the
            // float range, and the f32 cast keeps every bit.
            (f64::from(significand) * 2f64.powi(power)) as f32
        }
    };
    if negative { -magnitude } else { magnitude }
}
