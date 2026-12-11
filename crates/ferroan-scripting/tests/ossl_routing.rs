// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT

//! The OSSL and `iw*` routing (Q418, D167).
//!
//! The pinned SLua engine is built with `slua-patch/`: the generated
//! declarations of every `os*` and `iw*` signature Phlox compiles at the pin,
//! the compiler routing that imports `os*` calls from `ossl` and `iw*` calls
//! from `iw` under their full names, and the overload rule that picks a
//! form by argument types. Until a function's own row binds it, each name
//! answers with the shim's placeholder: an `os*` call meets the OSSL gate's
//! master switch first, then every call answers as Phlox answers a function
//! it does not implement.
//!
//! The recordings are `fixtures/script-oracle/ossl.txt`, written by
//! `tools/script-oracle` from a real Phlox engine on the pin: the gate's
//! stop, Phlox's own unimplemented function (`iwRezPrim`), and which small
//! sources the pin's compiler accepts. `ossl.sha256` is that file's SHA-256,
//! the per-set digest the oracle tool writes beside every recording (Q432).

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;
use std::sync::mpsc;
use std::time::Duration;

use ferroan_config::Config;
use ferroan_scripting::{
    CHANGED_REGION_START, DEBUG_CHANNEL, EngineLayout, HostSay, OsslGate, RanEvent, RegionNote,
    RegionSink, ScheduleError, ScriptThread, StartRouting,
};
use uuid::Uuid;

/// The pin the declarations and the recordings are of (REFERENCES.md,
/// `OpenSim-Tranquillity`).
const PIN: &str = "7dbaf74dd6d4c520d31875b7e37a31fade29323a";

/// The generated declarations the build appends to `builtins.txt`.
const DECLARATIONS: &str = include_str!("../slua-patch/ossl-builtins.txt");

/// The longest a test waits for the script thread's scheduler loop.
const WAIT: Duration = Duration::from_secs(30);

/// The window that proves nothing more arrived.
const SETTLE: Duration = Duration::from_millis(500);

/// One declared signature.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
struct Form {
    ret: String,
    name: String,
    params: Vec<String>,
}

fn forms() -> Vec<Form> {
    DECLARATIONS
        .lines()
        .filter(|line| !line.starts_with("//") && !line.trim().is_empty())
        .map(|line| {
            let (head, rest) = line.split_once('(').expect("a declaration has a (");
            let mut head = head.split_whitespace();
            let ret = head.next().expect("a return type").to_owned();
            let name = head.next().expect("a name").to_owned();
            assert!(head.next().is_none(), "extra words before ( in {line}");
            let inner = rest.strip_suffix(')').expect("a declaration ends with )");
            let params = inner
                .split(',')
                .map(str::trim)
                .filter(|param| !param.is_empty())
                .map(|param| {
                    let mut words = param.split_whitespace();
                    let ty = words.next().unwrap().to_owned();
                    assert!(words.next().is_some(), "a parameter has no name in {line}");
                    assert!(
                        words.next().is_none(),
                        "a parameter has extra words in {line}"
                    );
                    ty
                })
                .collect();
            Form { ret, name, params }
        })
        .collect()
}

const TYPES: [&str; 7] = [
    "integer", "float", "string", "key", "vector", "rotation", "list",
];

/// LSL's implicit argument conversion (Tailslide's `canCoerce`, Phlox's
/// `CanWiden`): integer to float, key and string either way.
fn widens(arg: &str, param: &str) -> bool {
    matches!(
        (arg, param),
        ("integer", "float") | ("key", "string") | ("string", "key")
    )
}

/// The overload rule the patch adds to Tailslide's type check, which is
/// Phlox's `Defaults.SelectOverload`: the best score among forms of the
/// call's arity, 2 per exact argument and 1 per widened one. `Err` names a
/// tie.
fn select<'a>(forms: &[&'a Form], args: &[&str]) -> Result<Option<&'a Form>, String> {
    let mut best: Option<(&'a Form, i32)> = None;
    let mut tied = false;
    for form in forms.iter().filter(|form| form.params.len() == args.len()) {
        let mut score = 0;
        let mut usable = true;
        for (arg, param) in args.iter().zip(&form.params) {
            if *arg == param {
                score += 2;
            } else if widens(arg, param) {
                score += 1;
            } else {
                usable = false;
                break;
            }
        }
        if !usable {
            continue;
        }
        match best {
            Some((_, top)) if score < top => {}
            Some((_, top)) if score == top => tied = true,
            _ => {
                best = Some((form, score));
                tied = false;
            }
        }
    }
    if tied {
        return Err(format!("{args:?} ties"));
    }
    Ok(best.map(|(form, _)| form))
}

fn all_args(arity: usize) -> Vec<Vec<&'static str>> {
    let mut out = vec![Vec::new()];
    for _ in 0..arity {
        out = out
            .into_iter()
            .flat_map(|prefix| {
                TYPES.iter().map(move |ty| {
                    let mut next = prefix.clone();
                    next.push(*ty);
                    next
                })
            })
            .collect();
    }
    out
}

/// The committed declarations are the pin's: the header names Pin10 and the
/// Phlox files they came from, every line parses as `builtins.txt` takes it,
/// and the set has the pin's shape. `cargo xtask ossl-builtins verify`
/// regenerates the file from the pin's `Defaults.cs` and `ISystemAPI.cs`;
/// this test keeps the committed copy honest without the reference tree.
#[test]
fn the_declarations_are_the_pins_phlox_table() {
    assert!(
        DECLARATIONS.contains(&format!("OpenSim-Tranquillity {PIN}")),
        "the declarations do not name the pin"
    );
    assert!(DECLARATIONS.contains("Source/InWorldz.Phlox/Types/Defaults.cs"));
    assert!(DECLARATIONS.contains("Source/InWorldz.Phlox/Glue/ISystemAPI.cs"));
    let forms = forms();
    let os: Vec<&Form> = forms.iter().filter(|f| f.name.starts_with("os")).collect();
    let iw: Vec<&Form> = forms.iter().filter(|f| f.name.starts_with("iw")).collect();
    assert_eq!(
        os.len() + iw.len(),
        forms.len(),
        "a name is neither os* nor iw*"
    );
    // The pin's Phlox table: 291 os* signatures under 260 names, 85 iw*
    // functions with one signature each.
    assert_eq!(os.len(), 291);
    assert_eq!(
        os.iter().map(|f| &f.name).collect::<BTreeSet<_>>().len(),
        260
    );
    assert_eq!(iw.len(), 85);
    assert_eq!(
        iw.iter().map(|f| &f.name).collect::<BTreeSet<_>>().len(),
        85
    );
    for form in &forms {
        assert!(
            form.name.chars().all(|c| c.is_ascii_alphanumeric()),
            "{} is not a plain identifier",
            form.name
        );
        assert!(
            form.ret == "void" || TYPES.contains(&form.ret.as_str()),
            "{} returns {}",
            form.name,
            form.ret
        );
        for param in &form.params {
            assert!(
                TYPES.contains(&param.as_str()),
                "{} takes {param}",
                form.name
            );
        }
        assert!(
            form.params.len() <= 12,
            "{} has more parameters than the shim holds",
            form.name
        );
    }
    let unique: BTreeSet<(&String, &Vec<String>)> =
        forms.iter().map(|f| (&f.name, &f.params)).collect();
    assert_eq!(
        unique.len(),
        forms.len(),
        "two forms take the same parameters"
    );
}

/// The collision lane M found (Q347): `osMatchString` and `iwMatchString`
/// are two functions with two signatures. Under the full-name tables they
/// stay apart: one declaration each, `ossl.osMatchString` returning a list
/// and `iw.iwMatchString` an integer.
#[test]
fn os_and_iw_match_string_are_two_declarations() {
    let forms = forms();
    let os: Vec<&Form> = forms.iter().filter(|f| f.name == "osMatchString").collect();
    let iw: Vec<&Form> = forms.iter().filter(|f| f.name == "iwMatchString").collect();
    assert_eq!(
        os,
        [&Form {
            ret: "list".into(),
            name: "osMatchString".into(),
            params: vec!["string".into(), "string".into(), "integer".into()],
        }]
    );
    assert_eq!(
        iw,
        [&Form {
            ret: "integer".into(),
            name: "iwMatchString".into(),
            params: vec!["string".into(), "string".into(), "integer".into()],
        }]
    );
}

/// Every overloaded name in the pin's set resolves without a tie for every
/// argument-type tuple of every declared arity, so the patch's rule never
/// meets the ambiguity Phlox reports, and a name has at most one form with
/// no parameters. `osSlerp` has its rotation and its vector form
/// (`OSSL_Api.cs` 6005–6024).
#[test]
fn no_overload_of_the_pin_set_ties() {
    let forms = forms();
    let mut by_name: BTreeMap<&str, Vec<&Form>> = BTreeMap::new();
    for form in &forms {
        by_name.entry(form.name.as_str()).or_default().push(form);
    }
    let overloaded: Vec<&str> = by_name
        .iter()
        .filter(|(_, forms)| forms.len() > 1)
        .map(|(name, _)| *name)
        .collect();
    assert_eq!(
        overloaded.len(),
        23,
        "the pin overloads 23 names: {overloaded:?}"
    );
    assert!(overloaded.contains(&"osSlerp"));
    for name in overloaded {
        let group = &by_name[name];
        let arities: BTreeSet<usize> = group.iter().map(|form| form.params.len()).collect();
        for arity in arities {
            for args in all_args(arity) {
                if let Err(tie) = select(group, &args) {
                    panic!("{name}: {tie}");
                }
            }
        }
        assert!(
            group.iter().filter(|form| form.params.is_empty()).count() <= 1,
            "{name} has two forms with no parameters"
        );
    }
    let slerp = &by_name["osSlerp"];
    assert_eq!(
        select(slerp, &["vector", "vector", "integer"])
            .unwrap()
            .unwrap()
            .ret,
        "vector"
    );
    assert_eq!(
        select(slerp, &["rotation", "rotation", "float"])
            .unwrap()
            .unwrap()
            .ret,
        "rotation"
    );
    assert!(
        select(slerp, &["vector", "rotation", "float"])
            .unwrap()
            .is_none()
    );
}

/// A gate from ini text, shared the way the region frame shares it: the
/// script thread holds an `Arc` of the same gate the frame installed.
fn gate(ini: &str) -> Arc<OsslGate> {
    Arc::new(
        OsslGate::new(&Config::parse(ini).expect("the [OSSL] text parses"))
            .expect("the gate reads"),
    )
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

/// The routing a region-start test hands the script thread, as the
/// script thread's own tests do: no stored choice, on a region with the
/// shipped ini's layout (Phlox the default, both engines loaded, no saved
/// state). Q418's sources carry no `//YEngine:` header, so the routing
/// selects nothing and the start stays on Phlox.
fn test_routing() -> StartRouting {
    StartRouting {
        object: Uuid::nil(),
        flags: 0,
        layout: EngineLayout::from_region("InWorldz.Phlox", true, true),
    }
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
        )
        .map(|_| ());
    (result, notes(&rx))
}

fn shout(name: &str) -> HostSay {
    HostSay {
        channel: DEBUG_CHANNEL,
        message: format!("Script error: Command not implemented: {name}").into_bytes(),
    }
}

fn said(text: &str) -> HostSay {
    HostSay {
        channel: 0,
        message: text.as_bytes().to_vec(),
    }
}

/// The pair through a compiled LSL script: each call reaches its own
/// table's entry, and each answers its own return type. `osMatchString`'s
/// list carries the group's value and its index, so one group of one match
/// is two entries; `iwMatchString`'s integer is the match count, and a
/// pattern the source does not hold counts none. Neither call shouts: both
/// are bound (Q347 replaced the placeholders this test was written
/// against).
#[test]
fn os_and_iw_match_string_reach_their_own_tables() {
    let source = b"default\n{\n    state_entry()\n    {\n        list l = osMatchString(\"abc\", \"b\", 0);\n        integer i = iwMatchString(\"abc\", \"z\", 4);\n        llSay(0, \"os \" + (string)llGetListLength(l) + \" iw \" + (string)i);\n    }\n}\n";
    let mut worker = ScriptThread::start().unwrap();
    let (result, notes) = start(&worker, 0x4180_0001, Uuid::nil(), source);
    result.unwrap();
    assert_eq!(says(&notes), [said("os 2 iw 0")]);
    worker.stop().unwrap();
}

/// The same pair from SLua: `ossl` holds `osMatchString` and `iw` holds
/// `iwMatchString`, each under its full name, and neither table holds the
/// other's name or a name with the prefix cut.
#[test]
fn the_tables_hold_full_names_apart() {
    let source = b"local apart = type(ossl.osMatchString) == \"function\"\n\
        and type(iw.iwMatchString) == \"function\"\n\
        and ossl.iwMatchString == nil and iw.osMatchString == nil\n\
        and ossl.MatchString == nil and iw.MatchString == nil\n\
        and ll.osMatchString == nil and ll.MatchString == nil\n\
        ll.Say(0, if apart then \"apart\" else \"mixed\")\n";
    let worker = ScriptThread::start().unwrap();
    let (say, _) = worker.run_script(source, false).unwrap();
    assert_eq!(say, said("apart"));
}

/// The compiler picks `osSlerp`'s form by argument types (D167's rule):
/// vectors reach the vector form and its vector answer, an integer amount
/// widens to the float, and rotations reach the rotation form. The
/// placeholder answers each form's zero, so the said text shows which form
/// the compiled call reached.
#[test]
fn the_overload_reaches_the_form_its_arguments_pick() {
    let source = b"default\n{\n    state_entry()\n    {\n        llSay(0, (string)osSlerp(ZERO_VECTOR, <1.0, 0.0, 0.0>, 1));\n        llSay(0, (string)osSlerp(ZERO_ROTATION, ZERO_ROTATION, 0.5));\n    }\n}\n";
    let mut worker = ScriptThread::start().unwrap();
    let (result, notes) = start(&worker, 0x4180_0002, Uuid::nil(), source);
    result.unwrap();
    assert_eq!(
        says(&notes),
        [
            shout("osSlerp"),
            said("<0.00000, 0.00000, 0.00000>"),
            shout("osSlerp"),
            said("<0.00000, 0.00000, 0.00000, 1.00000>"),
        ]
    );
    worker.stop().unwrap();
}

/// `iw*` functions are not OSSL: with the gate's master switch off an `iw*`
/// call still answers, while the next `os*` call stops the script. The two
/// answers are the bound functions' own — the integer 1 and the two-entry
/// list — so the said text shows each call reaching its own table.
#[test]
fn the_gate_stops_os_calls_and_not_iw_calls() {
    let source = b"default\n{\n    state_entry()\n    {\n        integer i = iwMatchString(\"a\", \"a\", 0);\n        llSay(0, \"iw \" + (string)i);\n        list l = osMatchString(\"a\", \"a\", 0);\n        llSay(0, \"os \" + (string)llGetListLength(l));\n    }\n}\n";
    let mut worker = ScriptThread::start().unwrap();
    worker
        .set_ossl_gate(&gate("[OSSL]\nAllowOSFunctions = false\n"))
        .unwrap();
    let asset = Uuid::from_u128(0x4180_00aa);
    let (result, notes) = start(&worker, 0x4180_0003, asset, source);
    let denial = "OSSL Permission Error: All unsafe OSSL funtions disabled";
    assert_eq!(result, Err(ScheduleError::Engine(denial.to_owned())));
    assert_eq!(
        says(&notes),
        [
            said("iw 1"),
            HostSay {
                channel: DEBUG_CHANNEL,
                message: format!(
                    "Script error: Script {asset} encountered a problem and was stopped: {denial}"
                )
                .into_bytes(),
            },
        ]
    );
    assert!(matches!(
        notes.last(),
        Some(RegionNote::Killed { message }) if message == denial
    ));

    // The switch back on: the same thread's next start answers again.
    worker
        .set_ossl_gate(&gate("[OSSL]\nAllowOSFunctions = true\n"))
        .unwrap();
    let (result, notes) = start(&worker, 0x4180_0004, asset, source);
    result.unwrap();
    assert_eq!(says(&notes), [said("iw 1"), said("os 2")]);
    worker.stop().unwrap();
}

/// `PermissionErrorToOwner` prefixes the gate's text, and the stop carries
/// the prefixed text verbatim (`OsslGate.cs` 115–119).
#[test]
fn the_owner_prefix_reaches_the_stop() {
    let source =
        b"default\n{\n    state_entry()\n    {\n        osSetRot(\"\", ZERO_ROTATION);\n    }\n}\n";
    let mut worker = ScriptThread::start().unwrap();
    worker
        .set_ossl_gate(&gate(
            "[OSSL]\nAllowOSFunctions = false\nPermissionErrorToOwner = true\n",
        ))
        .unwrap();
    let (result, _) = start(&worker, 0x4180_0005, Uuid::nil(), source);
    assert_eq!(
        result,
        Err(ScheduleError::Engine(
            "(OWNER)OSSL Permission Error: All unsafe OSSL funtions disabled".to_owned()
        ))
    );
    worker.stop().unwrap();
}

// ── Against the Phlox recording ──────────────────────────────────────────

/// One section of `ossl.txt`.
#[derive(Default)]
struct Section {
    script: Option<String>,
    asset: Option<String>,
    says: Vec<HostSay>,
    status: Option<String>,
    on_run_queue: Option<String>,
    run_state: Option<String>,
    cases: Vec<(String, bool)>,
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

/// `ossl.txt` by section, after checking its digest, the pin and the engine.
fn recording() -> BTreeMap<String, Section> {
    let text = include_str!("../../../fixtures/script-oracle/ossl.txt");
    let digest = include_str!("../../../fixtures/script-oracle/ossl.sha256");
    assert_eq!(
        digest.trim(),
        sha256_hex(text.as_bytes()),
        "ossl.sha256 is not the digest of ossl.txt"
    );
    let mut sections: BTreeMap<String, Section> = BTreeMap::new();
    let mut current: Option<String> = None;
    for line in text.lines() {
        let (key, rest) = line
            .split_once(' ')
            .unwrap_or_else(|| panic!("an ossl.txt line has no value: {line}"));
        if key == "pin" {
            assert_eq!(rest, PIN, "ossl.txt is not the recording at the pin");
            continue;
        }
        if key == "engine" {
            assert_eq!(rest, "InWorldz.Phlox", "ossl.txt is not Phlox's recording");
            continue;
        }
        if key == "section" {
            current = Some(rest.to_owned());
            sections.entry(rest.to_owned()).or_default();
            continue;
        }
        let name = current.clone().expect("a line before the first section");
        let section = sections.get_mut(&name).unwrap();
        match key {
            "script" => section.script = Some(rest.to_owned()),
            "asset" => section.asset = Some(rest.to_owned()),
            "said" => {
                let (channel, bytes) = rest.split_once(' ').expect("a said line has two words");
                section.says.push(HostSay {
                    channel: channel.parse().unwrap(),
                    message: hex_decode(bytes),
                });
            }
            "status" => section.status = Some(rest.to_owned()),
            "on-run-queue" => section.on_run_queue = Some(rest.to_owned()),
            "run-state" => section.run_state = Some(rest.to_owned()),
            "case" => {
                let (case, verdict) = rest.split_once(' ').expect("a case line has two words");
                let compiled = match verdict {
                    "compiled" => true,
                    "refused" => false,
                    other => panic!("unknown verdict {other}"),
                };
                section.cases.push((case.to_owned(), compiled));
            }
            _ => panic!("unknown line in ossl.txt: {line}"),
        }
    }
    sections
}

/// The gate's master switch off, against the pin: the script says
/// "before", its `osGetSimulatorVersion` call stops it with the gate's text,
/// the stop's shout carries the asset key on DEBUG_CHANNEL with the
/// recorded bytes, the start answers the pin's termination reason, and the
/// item is no longer held. "after" is never said.
#[test]
fn the_gate_stop_matches_the_phlox_recording() {
    let recording = recording();
    let section = &recording["disabled"];
    let source = include_str!("../../../fixtures/script-oracle/ossl-disabled.lsl");
    assert_eq!(
        section.script.as_deref(),
        Some(sha256_hex(source.as_bytes()).as_str()),
        "the recording is not of ossl-disabled.lsl"
    );
    let status = section.status.as_deref().expect("a status line");
    assert!(status.contains("RunState=Killed") && status.contains("GeneralEnable=False"));
    assert_eq!(section.on_run_queue.as_deref(), Some("false"));
    let terminated = status
        .split_once("terminated=")
        .map(|(_, message)| message.to_owned())
        .expect("the status records the termination reason");
    let asset = Uuid::parse_str(section.asset.as_deref().expect("an asset line")).unwrap();

    let mut worker = ScriptThread::start().unwrap();
    worker
        .set_ossl_gate(&gate("[OSSL]\nAllowOSFunctions = false\n"))
        .unwrap();
    let item = Uuid::from_u128(0x4180_0010);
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

/// Phlox's own unimplemented function, against the pin: `iwRezPrim` shouts
/// `Command not implemented: iwRezPrim` on DEBUG_CHANNEL, the script goes
/// on, and the call answers NULL_KEY. Ferroan's placeholder gives the same
/// three says, byte for byte, and the start finishes.
#[test]
fn the_unimplemented_answer_matches_the_phlox_recording() {
    let recording = recording();
    let section = &recording["unimplemented"];
    let source = include_str!("../../../fixtures/script-oracle/ossl-unimplemented.lsl");
    assert_eq!(
        section.script.as_deref(),
        Some(sha256_hex(source.as_bytes()).as_str()),
        "the recording is not of ossl-unimplemented.lsl"
    );
    assert_eq!(section.run_state.as_deref(), Some("Waiting"));
    let mut worker = ScriptThread::start().unwrap();
    let (result, notes) = start(&worker, 0x4180_0011, Uuid::nil(), source.as_bytes());
    result.unwrap();
    assert_eq!(says(&notes), section.says, "the says are not the pin's");
    // The start hands the pin's says and the events it ran, and nothing else.
    // The ran note is the timer row's: a region start that completed events
    // hands them as `RegionNote::Ran` (`hand_ran`,
    // `crates/ferroan-scripting/src/thread.rs` 1113-1118), so the exclusion
    // below is that no `Fault` and no `Killed` accompanies them, which is what
    // the doc above means by the script going on and the start finishing. The
    // ran events are the state entry alone: the unimplemented call sits inside
    // it, the start does not fault, and the fixture's script carries no other
    // handler for the start to run.
    assert_eq!(
        notes
            .iter()
            .filter_map(|note| match note {
                RegionNote::Ran(events) => Some(events.clone()),
                _ => None,
            })
            .collect::<Vec<_>>(),
        vec![vec![RanEvent::StateEntry]],
        "the start's ran events are not the state entry alone: {notes:?}"
    );
    assert!(
        notes
            .iter()
            .all(|note| matches!(note, RegionNote::Says(_) | RegionNote::Ran(_))),
        "the start left a note other than the pin's says and its ran events: {notes:?}"
    );
    worker.stop().unwrap();
}

/// Which sources compile, against the pin's compiler: declared `os*` and
/// `iw*` names, each overload form the arguments pick (with an integer
/// widening to a float), return types that do not fit, a missing argument,
/// the `osMatchString` and `iwMatchString` pair, a made-up name, a
/// YEngine-only name and a name with the prefix cut. Each body compiles on
/// Ferroan exactly when it compiled on Phlox, and each refusal is the pinned
/// compiler's parse error on the body's own line.
#[test]
fn the_compile_cases_match_the_phlox_recording() {
    let recording = recording();
    let section = &recording["compile"];
    let listed = include_str!("../../../fixtures/script-oracle/ossl-cases.txt");
    let bodies: Vec<(&str, &str)> = listed
        .lines()
        .map(|line| line.split_once('\t').expect("a compile line has a tab"))
        .collect();
    assert_eq!(
        bodies.len(),
        section.cases.len(),
        "ossl-cases.txt and ossl.txt disagree"
    );
    assert!(section.cases.iter().any(|(_, compiled)| *compiled));
    assert!(section.cases.iter().any(|(_, compiled)| !*compiled));
    let mut worker = ScriptThread::start().unwrap();
    for (index, ((name, body), (case, compiled))) in bodies.iter().zip(&section.cases).enumerate() {
        assert_eq!(name, case, "the case lists are out of order");
        let source =
            format!("default\n{{\n    state_entry()\n    {{\n        {body}\n    }}\n}}\n");
        let (tx, _rx) = mpsc::channel::<RegionNote>();
        let sink: RegionSink = Box::new(move |note| {
            let _ = tx.send(note);
        });
        // A parcel-paused start compiles and instantiates the script and
        // runs nothing.
        let result = worker.region_start(
            Uuid::from_u128(0x4180_1000 + index as u128),
            Uuid::nil(),
            source.as_bytes(),
            CHANGED_REGION_START,
            false,
            sink,
            test_routing(),
        );
        if *compiled {
            assert!(
                result.is_ok(),
                "{name}: Phlox compiled it, Ferroan answered {result:?}"
            );
        } else {
            // The refusal must be the pinned compiler's own, on the case's
            // line (line 5 of the wrapper above), so that no other refusal —
            // a full queue, a memory fault, a stopped thread — can stand in
            // for Phlox's verdict.
            let refused = matches!(
                &result,
                Err(ScheduleError::Engine(message))
                    if message.starts_with(": Parse Errors:\nLine 5: ")
            );
            assert!(
                refused,
                "{name}: Phlox refused it, Ferroan did not refuse it at compile time: {result:?}"
            );
        }
    }
    worker.stop().unwrap();
}
