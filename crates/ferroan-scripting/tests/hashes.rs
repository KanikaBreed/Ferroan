// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT

//! The P4.F1.9 hash cases (Q343) against the Phlox recordings. The recording
//! is `fixtures/script-oracle/hash.txt`, written by `tools/script-oracle`
//! from a real Phlox engine on the pin: every case said with `llSay` on
//! channel 0 as the case name and the value the pin writes for `(string)(expr)`,
//! with a `ShoutError` line on DEBUG_CHANNEL before the say of every case
//! whose algorithm is unknown. `hash.lsl` is the script the recording is of,
//! and `hash-cases.txt` the name, expression and shout flag of every case,
//! from the tool's one case list.
//!
//! The value cases are replayed here on the Ferroan engine with the same name
//! and expression, and the said text must match the recording byte for byte.
//! Two cases — the two-argument `llSHA256String` — compile on the pin's
//! compiler only; the engine's builtins.txt declares the one-argument form
//! alone and a second equal declaration would make the compiler's symbol
//! lookup platform-dependent (docs/found/Q343.md). Those two are replayed
//! through the SLua path the engine can run, against the same recorded bytes.
//! The one `osSHA256` case is recorded-but-pending: the review round of
//! 9 December held the row's os* half out until the `ossl` routing (Q418)
//! merged (D10; the manager's standing order of 8 December), and that routing
//! has since merged — its patched builtins declare `osSHA256` and the
//! routing's placeholder answers the call — so the hold now rests on the OSSL
//! surface's own row rather than on a missing declaration. The replay skips
//! the case by exact name,
//! [`the_pending_skip_is_pinned_to_the_recorded_os_cases`] pins the skip to the
//! recording's os* cases in both directions, and
//! `an_os_sha256_script_compiles_and_meets_the_unbound_routing` pins what the
//! unbound name answers; the row that registers the held body under `ossl`
//! replays it against the same bytes. Two later tests cover the entries the
//! production path uses: the
//! scheduled quanta entry and the region start see the family through both
//! builtin tables, and the region start records the shouts and the says in
//! the pin's order with the script alive afterwards.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::sync::mpsc;
use std::time::{Duration, Instant};

use ferroan_scripting::{
    CHANGED_REGION_START, DEBUG_CHANNEL, EngineLayout, ExecError, HostSay, RegionNote, RegionSink,
    ScriptThread, StartRouting,
};
use uuid::Uuid;

fn routing() -> StartRouting {
    StartRouting {
        object: Uuid::nil(),
        flags: 0,
        layout: EngineLayout::from_region("InWorldz.Phlox", true, true),
    }
}

/// The pin the recordings are of (REFERENCES.md, `OpenSim-Tranquillity`).
const PIN: &str = "7dbaf74dd6d4c520d31875b7e37a31fade29323a";

/// The longest a test waits for the script thread's scheduler loop.
const WAIT: Duration = Duration::from_secs(30);

/// The pin's fixed window that proves something did not happen
/// (`tools/region-trace-oracle` `Settle`: 200 ms).
const SETTLE: Duration = Duration::from_millis(200);

/// The two cases the engine's LSL compiler cannot express (docs/found/Q343.md).
const NONCE_CASES: [&str; 2] = ["sha256_nonce_empty", "sha256_nonce_abc"];

/// The one case the held `osSHA256` records (docs/found/Q343.md). The row's
/// os* half waits on the OSSL surface's own row: Q418's routing has merged and
/// its patched builtins declare the name, so the entries — `ll.SHA256`,
/// `llcompat.SHA256` and `ossl.osSHA256` — are out, and a script calling
/// `osSHA256` compiles and then meets the routing's placeholder; the case is
/// skipped by exact name, and
/// [`the_pending_skip_is_pinned_to_the_recorded_os_cases`] pins the skip to
/// the recording in both directions. The row that registers the held body
/// under `ossl` replays these against the same bytes.
const PENDING: [&str; 1] = ["os_sha256_abc"];

/// The os* name the pending case records; the skip list is pinned to the
/// recording's cases of it.
const PENDING_FUNCTION: &str = "osSHA256";

/// The seven LSL names the default-script replay compiles, one per installed
/// entry (`llMD5String` … `llHash`, `iwSHA256String` sharing the family's
/// `SHA256String`): every one of them must keep at least one replayed case,
/// so a widened skip list cannot retire an entry's comparisons silently.
const INSTALLED: [&str; 7] = [
    "llMD5String",
    "llSHA1String",
    "llSHA256String",
    "iwSHA256String",
    "llComputeHash",
    "llHMAC",
    "llHash",
];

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

/// One recorded case: the name and expression from `hash-cases.txt`, the
/// shout the pin spoke before the say when the case flags one, and the say.
struct HashCase {
    name: &'static str,
    expr: &'static str,
    shouts: bool,
    shout: Option<Vec<u8>>,
    say: Vec<u8>,
}

impl HashCase {
    /// The recorded say with the `"<name> "` prefix the script writes off,
    /// the value the pin answered for the expression.
    fn value(&self) -> String {
        let prefix = format!("{} ", self.name);
        let text = String::from_utf8(self.say.clone()).unwrap();
        assert!(
            text.starts_with(&prefix),
            "the {name} say does not carry its name: {text}",
            name = self.name
        );
        text[prefix.len()..].to_owned()
    }
}

struct HashRecording {
    cases: Vec<HashCase>,
}

fn hash_recording() -> HashRecording {
    let text = include_str!("../../../fixtures/script-oracle/hash.txt");
    let cases = include_str!("../../../fixtures/script-oracle/hash-cases.txt");
    let script = include_str!("../../../fixtures/script-oracle/hash.lsl");
    let mut script_hash: Option<String> = None;
    let mut queue: Option<usize> = None;
    let mut said: Vec<(i32, Vec<u8>)> = Vec::new();
    for line in text.lines() {
        let mut words = line.split(' ');
        match words.next() {
            Some("pin") => assert_eq!(
                words.next(),
                Some(PIN),
                "hash.txt is not the recording at the pin"
            ),
            Some("engine") => assert_eq!(
                words.next(),
                Some("InWorldz.Phlox"),
                "hash.txt was not recorded on the pinned Phlox engine"
            ),
            Some("script") => script_hash = words.next().map(str::to_owned),
            Some("said") => {
                let channel: i32 = words.next().unwrap().parse().unwrap();
                let bytes = hex_decode(words.next().unwrap());
                assert!(words.next().is_none(), "a said line has extra words");
                said.push((channel, bytes));
            }
            Some("queue") => queue = words.next().and_then(|n| n.parse::<usize>().ok()),
            _ => panic!("unknown line in hash.txt: {line}"),
        }
    }
    assert_eq!(
        script_hash.as_deref(),
        Some(sha256_hex(script.as_bytes()).as_str()),
        "hash.txt is not the recording of hash.lsl"
    );
    assert_eq!(queue, Some(0), "the recording left events in the queue");

    // The chat comes in case order: a shouted case carries its DEBUG_CHANNEL
    // line immediately before its channel-0 say. Walk the two lists together.
    let mut at = 0usize;
    let mut out = Vec::new();
    for line in cases.lines() {
        let mut fields = line.split('\t');
        let name = fields.next().unwrap();
        let expr = fields
            .next()
            .unwrap_or_else(|| panic!("a case line has no expression: {line}"));
        let flag = fields
            .next()
            .unwrap_or_else(|| panic!("a case line has no shout flag: {line}"));
        assert!(
            fields.next().is_none(),
            "a case line has extra fields: {line}"
        );
        assert!(
            flag == "0" || flag == "1",
            "the {name} shout flag is {flag}"
        );
        let shouts = flag == "1";
        let shout = if shouts {
            let (channel, bytes) = said
                .get(at)
                .unwrap_or_else(|| panic!("the {name} shout is missing"));
            at += 1;
            assert_eq!(
                *channel, DEBUG_CHANNEL,
                "the {name} shout is not on DEBUG_CHANNEL"
            );
            assert!(
                bytes.starts_with(b"Script error: "),
                "the {name} shout does not carry the pin's prefix"
            );
            Some(bytes.clone())
        } else {
            None
        };
        let (channel, bytes) = said
            .get(at)
            .unwrap_or_else(|| panic!("the {name} say is missing"));
        at += 1;
        assert_eq!(*channel, 0, "the {name} say was not said on channel 0");
        out.push(HashCase {
            name,
            expr,
            shouts,
            shout,
            say: bytes.clone(),
        });
    }
    assert_eq!(at, said.len(), "every recorded line belongs to a case");
    assert!(!out.is_empty());
    HashRecording { cases: out }
}

/// Every installed case, replayed on the Ferroan engine: the default-script
/// run says the recorded text byte for byte, and a shouted case's first chat
/// is the pin's shout — the recorded bytes, on the recorded channel. The two
/// nonce cases compile on the pin's compiler only and are replayed through
/// the SLua path in their own test; the one pending `osSHA256` case is
/// skipped by exact name while the OSSL surface's own row holds it out, and
/// the count assertion at the end proves the replay walked every case neither
/// skip carries. The recording is the pin's, and its own digest (`hash.sha256`,
/// written by the oracle beside it) covers it, so the comparison is against
/// Phlox's own answers, not a Ferroan round trip.
#[test]
fn the_hash_cases_match_the_phlox_recording() {
    let text = include_str!("../../../fixtures/script-oracle/hash.txt");
    let digest = include_str!("../../../fixtures/script-oracle/hash.sha256");
    assert_eq!(
        sha256_hex(text.as_bytes()),
        digest.trim(),
        "the digest does not cover the recording"
    );

    let recording = hash_recording();
    let mut worker = ScriptThread::start().unwrap();
    let mut replayed = 0;
    for case in &recording.cases {
        if NONCE_CASES.contains(&case.name) || PENDING.contains(&case.name) {
            continue;
        }
        replayed += 1;
        let source = format!(
            "default{{state_entry(){{llSay(0, \"{} \" + (string)({}));}}}}",
            case.name, case.expr
        );
        let (run, _) = worker
            .run_script(source.as_bytes(), true)
            .unwrap_or_else(|error| panic!("case {}: {error}", case.name));
        if case.shouts {
            let shout = case.shout.as_ref().unwrap();
            assert_eq!(
                run.channel, DEBUG_CHANNEL,
                "case {} did not shout on DEBUG_CHANNEL",
                case.name
            );
            assert_eq!(
                run.message,
                *shout,
                "case {}: Ferroan shouts {:?}, the Phlox recording says {:?}",
                case.name,
                String::from_utf8_lossy(&run.message),
                String::from_utf8_lossy(shout)
            );
        } else {
            assert_eq!(
                run.channel, 0,
                "case {} did not say on channel 0",
                case.name
            );
            assert_eq!(
                run.message,
                case.say,
                "case {}: Ferroan says {:?}, the Phlox recording says {:?}",
                case.name,
                String::from_utf8_lossy(&run.message),
                String::from_utf8_lossy(&case.say)
            );
        }
    }
    worker.stop().unwrap();
    // The skip lists can neither go stale nor widen silently: a name added
    // to PENDING or NONCE_CASES that the recording does not hold skips
    // nothing, and this count fails against it. The pinning test below
    // checks the names themselves in both directions.
    assert_eq!(
        replayed,
        recording.cases.len() - NONCE_CASES.len() - PENDING.len(),
        "the replay did not walk every installed case"
    );
}

/// The skip list is pinned to the recording in both directions and to the
/// installed set — the pattern Q355's list-edit row set for its nine pending
/// `osOldList2ListStrided` cases: every name in [`PENDING`] must be one of
/// the recording's `osSHA256` cases, every recorded case of that function
/// must be in [`PENDING`], and every LSL name the default-script replay
/// compiles must keep at least one replayed case, so neither a stale nor a
/// widened skip list, and no retired entry, leaves the suite green.
#[test]
fn the_pending_skip_is_pinned_to_the_recorded_os_cases() {
    let recording = hash_recording();
    let os_prefix = format!("{PENDING_FUNCTION}(");
    let os_cases: Vec<&str> = recording
        .cases
        .iter()
        .filter(|case| case.expr.starts_with(&os_prefix))
        .map(|case| case.name)
        .collect();
    assert!(
        !os_cases.is_empty(),
        "the recording holds no {PENDING_FUNCTION} case for the skip to be pinned to"
    );
    for name in PENDING {
        assert!(
            os_cases.contains(&name),
            "PENDING skips {name}, which is not one of the recording's {PENDING_FUNCTION} cases"
        );
    }
    for name in &os_cases {
        assert!(
            PENDING.contains(name),
            "the recording holds the {PENDING_FUNCTION} case {name}, which PENDING does not skip"
        );
    }
    for function in INSTALLED {
        let prefix = format!("{function}(");
        assert!(
            recording.cases.iter().any(|case| {
                !PENDING.contains(&case.name)
                    && !NONCE_CASES.contains(&case.name)
                    && case.expr.starts_with(&prefix)
            }),
            "no replayed case exercises {function}, so the skip retired it"
        );
    }
}

/// The held entry stays out of both builtin tables: `ll.SHA256` and
/// `llcompat.SHA256` read as nil through the SLua path the scheduled entry
/// runs, so re-installing the os* half — against D10 and the manager's
/// standing order of 8 December, whose condition (Q418's routing) has merged
/// and whose next step is the OSSL surface's own row — fails here and not
/// only in review.
#[test]
fn the_held_sha256_entry_is_not_installed() {
    let source = b"print(tostring(ll.SHA256 == nil))\n\
                   print(tostring(llcompat.SHA256 == nil))\n";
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
    assert_eq!(lines.len(), 2, "printed: {:?}", slice.printed);
    for line in &lines {
        assert_eq!(
            *line, "true",
            "the held os* entry is installed again: ll.SHA256 or llcompat.SHA256 is not nil"
        );
    }
    worker.stop().unwrap();
}

/// The held entry after Q418's routing merged, in both directions. The patched
/// compiler declares `osSHA256` (slua-patch/ossl-builtins.txt 134, D167), so
/// the script compiles where the review round of 9 December had it refused at
/// compile, and the call meets the routing's placeholder: this row's os* half
/// is still out, no entry is bound, and `register_ossl` answers every declared
/// name with the pin's "Command not implemented" text and its return type's
/// zero. The pin answers the call with the hex of SHA-256 over the UTF-8
/// source (LSLSystemAPI.cs 12436-12439, "ungated upstream" at 12435), so
/// nothing here claims parity and the recorded case stays pending. The refusal
/// arm is the other direction: a compile refusal here means the declaration
/// went back out, which is the state this test replaced, and
/// [`ExecError::Compile`] names it apart from a run-time failure
/// ([`ExecError::Engine`], Q294's split of the two phases). Binding
/// `ossl.osSHA256` to the held body turns the say assertions red, and then
/// this test becomes the replay of `os_sha256_abc` against the recorded bytes.
#[test]
fn an_os_sha256_script_compiles_and_meets_the_unbound_routing() {
    let source = "default{state_entry(){llSay(0, (string)(osSHA256(\"abc\")));}}";
    let mut worker = ScriptThread::start().unwrap();
    let run = match worker.run_script_says(source.as_bytes(), true) {
        Ok(run) => run,
        Err(ExecError::Compile(message)) => panic!(
            "the declared osSHA256 script was refused at compile, so the declaration is out \
             again: {message}"
        ),
        Err(other) => panic!("the declared osSHA256 script failed another way: {other:?}"),
    };
    assert_eq!(
        run.fault, None,
        "the script faulted rather than meeting the placeholder"
    );
    assert_eq!(
        run.says.len(),
        2,
        "the run's chat is not the placeholder's shout and the case's own say: {:?}",
        run.says
    );
    assert_eq!(
        run.says[0].channel, DEBUG_CHANNEL,
        "the placeholder did not shout on DEBUG_CHANNEL"
    );
    assert_eq!(
        run.says[0].message,
        format!("Script error: Command not implemented: {PENDING_FUNCTION}").into_bytes(),
        "the shout is not the routing's own text for the held name"
    );
    assert_eq!(
        run.says[1].channel, 0,
        "the case's own say was not on channel 0"
    );
    assert!(
        run.says[1].message.is_empty(),
        "the placeholder answered a value for the held name: {:?}",
        String::from_utf8_lossy(&run.says[1].message)
    );
    // The recording's own answer for the case, which the hold keeps out.
    let recording = hash_recording();
    let pending = recording
        .cases
        .iter()
        .find(|case| case.name == PENDING[0])
        .unwrap_or_else(|| panic!("the fixture records no {} case", PENDING[0]));
    assert!(
        !run.says.iter().any(|say| say.message == pending.say),
        "the held {PENDING_FUNCTION} answered the recording's value {}, so the entry is \
         bound again",
        pending.value()
    );
    worker.stop().unwrap();
}

/// The two-argument `llSHA256String` through the SLua path: the engine's LSL
/// compiler declares the one-argument form alone (builtins.txt 396), and the
/// entry dispatches on the argument count, so the nonce form is reachable
/// from a scheduled script. Both builtin tables, against the recorded bytes.
#[test]
fn the_nonce_cases_match_through_the_slua_path() {
    let recording = hash_recording();
    let empty = recording
        .cases
        .iter()
        .find(|case| case.name == "sha256_nonce_empty")
        .unwrap_or_else(|| panic!("the fixture records no sha256_nonce_empty case"));
    let abc = recording
        .cases
        .iter()
        .find(|case| case.name == "sha256_nonce_abc")
        .unwrap_or_else(|| panic!("the fixture records no sha256_nonce_abc case"));
    let source = b"print(ll.SHA256String(\"\", 0))\n\
                   print(ll.SHA256String(\"abc\", 7))\n\
                   print(llcompat.SHA256String(\"\", 0))\n\
                   print(llcompat.SHA256String(\"abc\", 7))\n";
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
    assert_eq!(lines.len(), 4, "printed: {:?}", slice.printed);
    let expected = [empty.value(), abc.value(), empty.value(), abc.value()];
    for (line, want) in lines.iter().zip(expected.iter()) {
        assert_eq!(
            *line, want,
            "the SLua nonce form is not the recorded sha256 nonce value"
        );
    }
    worker.stop().unwrap();
}

/// The scheduled entry sees the family through both builtin tables
/// (`populate_print` installs it where `begin_script` and `run_quanta` build
/// their environment). A recorded value per shape: the two nonce-free digest
/// entries, the iwSHA256String entry (the same `ll.SHA256String` the
/// one-argument `llSHA256String` imports), the `md5_sha1` form, the base64
/// HMAC and the integer hash. The held `osSHA256` entry is not among them —
/// `the_held_sha256_entry_is_not_installed` pins it out of both tables.
#[test]
fn a_scheduled_script_sees_the_phlox_hash_values() {
    let recording = hash_recording();
    let wanted = [
        "md5_abc_zero",
        "sha1_abc",
        "sha256_abc",
        "iw_sha256_abc",
        "compute_md5_sha1",
        "hmac_sha256",
        "hash_abc",
        "hash_surrogate",
    ];
    let selected: Vec<&HashCase> = wanted
        .iter()
        .map(|name| {
            recording
                .cases
                .iter()
                .find(|case| case.name == *name)
                .unwrap_or_else(|| panic!("the fixture records no {name} case"))
        })
        .collect();
    let calls = [
        "print(ll.MD5String(\"abc\", 0))",
        "print(ll.SHA1String(\"abc\"))",
        "print(ll.SHA256String(\"abc\"))",
        "print(ll.SHA256String(\"abc\"))",
        "print(ll.ComputeHash(\"abc\", \"md5_sha1\"))",
        "print(ll.HMAC(\"abc\", \"key\", \"sha256\"))",
        "print(tostring(ll.Hash(\"abc\")))",
        "print(tostring(ll.Hash(\"😀\")))",
        "print(llcompat.MD5String(\"abc\", 0))",
    ];
    let mut source = String::new();
    for call in calls {
        source.push_str(call);
        source.push('\n');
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
    assert_eq!(
        slice.status, 0,
        "the script did not finish: {}",
        slice.printed
    );
    let lines: Vec<&str> = slice.printed.lines().collect();
    // The eight selected values plus the llcompat repeat of the first.
    assert_eq!(lines.len(), 9, "printed: {:?}", slice.printed);
    let mut want: Vec<String> = selected.iter().map(|case| case.value()).collect();
    want.push(selected[0].value());
    for (line, expected) in lines.iter().zip(want.iter()) {
        assert_eq!(
            *line, expected,
            "a scheduled hash value is not the recorded one"
        );
    }
    worker.stop().unwrap();
}

/// The says the sink was handed, in order. Q240's timer row hands the events a
/// completed start ran as [`RegionNote::Ran`] (`hand_ran`,
/// `crates/ferroan-scripting/src/thread.rs` 1113-1119), and that note may ride
/// in before or after the says, so the loop skips it and asserts on nothing
/// else — the shape `collect_says` takes in `src/thread.rs` and
/// `says_then_settle` in `tests/region_trace.rs`.
fn sink_says(rx: &mpsc::Receiver<RegionNote>, wait: Duration) -> Vec<HostSay> {
    let mut says = Vec::new();
    loop {
        match rx.recv_timeout(wait) {
            Ok(RegionNote::Says(more)) => {
                says.extend(more);
                break;
            }
            Ok(RegionNote::Ran(_)) => {}
            Ok(RegionNote::Fault(fault)) => panic!("the session faulted: {fault}"),
            Ok(RegionNote::Killed { message }) => panic!("the script was killed: {message}"),
            Err(error) => panic!("no say note arrived: {error}"),
        }
    }
    says
}

/// Nothing but a ran-event trace reaches the sink inside the window: every say
/// was handed over once, and the trace is Q240's and not this row's. The window
/// is bounded, so a note that keeps arriving cannot hold the test, and the loop
/// breaks on a timeout or a closed channel as `assert_quiet` in `src/thread.rs`
/// does.
fn assert_quiet(rx: &mpsc::Receiver<RegionNote>, window: Duration) {
    let until = Instant::now() + window;
    loop {
        let left = until.saturating_duration_since(Instant::now());
        match rx.recv_timeout(left) {
            Ok(RegionNote::Ran(_)) => {}
            Ok(note) => panic!("a note arrived inside the settle window: {note:?}"),
            Err(_) => break,
        }
    }
}

/// The region start sees the whole family in the production order: every
/// installed case in list order, the shout of a flagged case recorded
/// before the case's own say, the session held after the start as any
/// finished start is, and nothing inside the settle window but Q240's ran-event
/// trace — the pin shouts and keeps running (LSLSystemAPI.cs 658-662). The two
/// nonce cases are not in the script; the SLua test above carries their
/// recorded values, and the one pending `osSHA256` case is held out with them:
/// builtins declare the name, so the script would compile with it and meet
/// the routing's placeholder instead of the recorded hex.
#[test]
fn a_region_start_sees_the_phlox_hash_values() {
    let recording = hash_recording();
    let selected: Vec<&HashCase> = recording
        .cases
        .iter()
        .filter(|case| !NONCE_CASES.contains(&case.name) && !PENDING.contains(&case.name))
        .collect();
    let mut source = String::from("default\n{\n    state_entry()\n    {\n");
    for case in &selected {
        source.push_str(&format!(
            "        llSay(0, \"{} \" + (string)({}));\n",
            case.name, case.expr
        ));
    }
    source.push_str("    }\n}\n");
    let mut expected = Vec::new();
    for case in &selected {
        if let Some(shout) = &case.shout {
            expected.push(HostSay {
                channel: DEBUG_CHANNEL,
                message: shout.clone(),
            });
        }
        expected.push(HostSay {
            channel: 0,
            message: case.say.clone(),
        });
    }

    let mut worker = ScriptThread::start().unwrap();
    let item = Uuid::from_u128(0x33605);
    let asset = Uuid::from_u128(0x933605);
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
    assert_eq!(
        sink_says(&rx, WAIT),
        expected,
        "the says the sink was handed"
    );
    assert_quiet(&rx, SETTLE);
    assert!(
        worker.region_state(item).unwrap().is_some(),
        "the finished start stays held"
    );
    worker.stop().unwrap();
}

/// The drop count for one limit id in the process-wide ferroan-diag readout:
/// the `ferroan_limit_hits_total` row `ferroan_diag::drop_bound` increments
/// for the id, the same reading the other crates' bound tests take. The start
/// outbox's truncation reports as a drop, not a refusal.
fn drop_hits(id: &str) -> u64 {
    let needle = format!("ferroan_limit_hits_total{{limit=\"{id}\",action=\"drop\"}} ");
    ferroan_diag::metrics()
        .lines()
        .find_map(|line| line.strip_prefix(&needle))
        .and_then(|count| count.trim().parse().ok())
        .unwrap_or(0)
}

/// The region-start outbox's says cap, driven by the family's own shout: the
/// self-review's finding at the merged tip named the gap — no test reached
/// `FERROAN_EXECUTOR_START_SAYS`/`FERROAN_EXECUTOR_START_SAY_BYTES`, and no
/// mutation removed either check, so a regression in the shout truncation
/// readout would ship green. Sixty-five unsupported-algorithm calls in one
/// drive stop the outbox at the 64 bound, the sixty-fifth shout is dropped,
/// the record says truncated and the readout counts the drop in the unit that
/// reached its limit. The shout counts as the one say it is: the guards and
/// the caps are the ones `ll_start_say` runs. The pin carries no matching cap
/// — Phlox delivers every region-start chat inside the script's own call
/// (docs/LIMITS.md `script.start-says`) — so what this test pins is
/// Ferroan's observation bound, and the sixty-four delivered shouts are the
/// pin's own recorded sha224 shout text, byte for byte. The bytes-cap branch
/// is a backstop the shout cannot reach: the shout text is capped at
/// `script.chat-bytes`, and 64 capped messages land exactly on the 65,536-byte
/// cap, so the says cap always fires first; the readout's unit mapping is
/// pinned by the crate's own truncation-report unit test.
#[test]
fn a_region_start_outbox_stops_the_shouts_at_the_says_cap() {
    let recording = hash_recording();
    let sha224 = recording
        .cases
        .iter()
        .find(|case| case.name == "compute_sha224")
        .unwrap_or_else(|| panic!("the fixture records no compute_sha224 case"));
    let shout = sha224
        .shout
        .clone()
        .unwrap_or_else(|| panic!("the compute_sha224 case carries no shout"));

    let mut source = String::from("default\n{\n    state_entry()\n    {\n");
    for _ in 0..65 {
        source.push_str("        ");
        source.push_str(sha224.expr);
        source.push_str(";\n");
    }
    source.push_str("    }\n}\n");

    let expected: Vec<HostSay> = (0..64)
        .map(|_| HostSay {
            channel: DEBUG_CHANNEL,
            message: shout.clone(),
        })
        .collect();

    let before = drop_hits(ferroan_diag::SCRIPT_START_SAYS);
    let mut worker = ScriptThread::start().unwrap();
    let item = Uuid::from_u128(0x33606);
    let asset = Uuid::from_u128(0x933606);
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
    assert!(
        start.says_truncated,
        "the outbox did not report itself truncated at the cap"
    );
    assert_eq!(start.says, expected, "the says the start recorded");
    assert_eq!(
        sink_says(&rx, WAIT),
        expected,
        "the says the sink was handed"
    );
    assert_quiet(&rx, SETTLE);
    assert!(
        worker.region_state(item).unwrap().is_some(),
        "the finished start stays held"
    );
    assert_eq!(
        drop_hits(ferroan_diag::SCRIPT_START_SAYS),
        before + 1,
        "the truncation readout did not count the drop"
    );
    worker.stop().unwrap();
}

/// The quanta environment installs no chat sink, so an unknown algorithm's
/// shout is dropped and the script keeps running — the pin's `HostSimChat`
/// drops a chat no module receives (`LSLSystemAPI.cs` 658-662). The shout
/// reaches `host_shout`'s `ChatSink::None` branch over the print environment's
/// `PrintRecord` host context, which no other test in this file drives with an
/// unknown algorithm. The two empty answers sit between two recorded values in
/// the same print record, so a regression that wrote the shout through that
/// record, or raised instead of dropping, fails here on the lines or on the
/// status. Both builtin tables, and both entries that shout.
#[test]
fn an_unknown_algorithm_shout_is_dropped_where_no_chat_sink_is() {
    let recording = hash_recording();
    let md5 = recording
        .cases
        .iter()
        .find(|case| case.name == "compute_md5")
        .unwrap_or_else(|| panic!("the fixture records no compute_md5 case"));
    let sha224 = recording
        .cases
        .iter()
        .find(|case| case.name == "compute_sha224")
        .unwrap_or_else(|| panic!("the fixture records no compute_sha224 case"));
    let rot13 = recording
        .cases
        .iter()
        .find(|case| case.name == "hmac_unknown")
        .unwrap_or_else(|| panic!("the fixture records no hmac_unknown case"));
    let source = b"print(ll.ComputeHash(\"abc\", \"md5\"))\n\
                   print(ll.ComputeHash(\"abc\", \"sha224\"))\n\
                   print(llcompat.HMAC(\"abc\", \"key\", \"rot13\"))\n\
                   print(llcompat.ComputeHash(\"abc\", \"md5\"))\n";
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
    let want = [md5.value(), sha224.value(), rot13.value(), md5.value()];
    assert_eq!(lines.len(), want.len(), "printed: {:?}", slice.printed);
    for (line, expected) in lines.iter().zip(want.iter()) {
        assert_eq!(
            *line,
            expected.as_str(),
            "the dropped shout changed what the print record holds"
        );
    }
    worker.stop().unwrap();
}
