// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT

//! P4.13d's Rust match against the restored-permissions recording,
//! `fixtures/script-oracle/permrestore.txt`.
//!
//! The C# side of the recording is `tests/permrestore_oracle.rs` (P4.19l,
//! Q268); this is the other half the manager's #513 decision leaves to the
//! row that implements the behavior — here P4.13d (Q250), whose pass rule
//! the plan makes this file: "The granter and the mask survive the
//! `<Variables>` document. An empty mask still fails the call P4.12
//! defined." The plan stage — [`ferroan_scripting::plan_document`]'s read of
//! each document's `<Permissions>` element against the pin's gates
//! (`XMRInstCtor.cs` 1058-1080) — is checked against the recording's
//! `perms-granter` and `perms-mask` lines, and the engine stage drives the
//! real script thread: `ScriptThread::region_start_document` carries each
//! document, the restored script's region-start `changed` says the
//! recording's two lines, no `state_entry` rides in, and the fresh start of
//! the denial section says the recording's four lines — the entry, the pin's
//! denial on DEBUG_CHANNEL, and the two zero reads.
//!
//! The wrong implementations the checklist asks for are checked against the
//! same lines. A reader that dropped the mask gate keeps the granter behind
//! a zero mask and the empty section reddens; one that dropped the granter
//! gate keeps the mask behind the zero key and the zerogranter section
//! reddens; one that swapped the two attributes parses the key text as the
//! mask, answers 0, and the grant section reddens; one that never carried
//! the plan's grant to the session reads the zeros and the grant section
//! reddens; a host that pushed the granter as a plain string cannot say the
//! key gate's line (`the_restored_granter_is_a_key_not_a_plain_string`); and
//! a session whose take-controls check was dropped says none of the denial
//! section's four lines; and one whose check always shouts, or whose
//! constant does not name the take-controls bit, fails the probe beside the
//! key gate (`the_take_controls_call_reads_the_restored_mask`), which drives
//! the call from the arrival `changed` the document start posts — the
//! recording reaches the call from `state_entry` at mask 0 only. The arms
//! the recording does not carry are checked
//! at the pin's own shapes beside them: the missing-attribute failures that
//! throw the whole document (`XMRInstCtor.cs` 1089), the granter a zero
//! mask never reads, the unparsable texts the two TryParse answers degrade
//! to, and the refused document's fresh default start.
//!
//! The pin is Pin10 `7dbaf74dd6d4c520d31875b7e37a31fade29323a`
//! (docs/REFERENCES.md); the recording names it, and the fixtures were
//! generated at it by `tools/script-oracle`'s permrestore set (Q268). The
//! `requested`/`held` lines name the C# side's own engine choice; the
//! thread's is the same layout (`routing()` below), and the denial section's
//! `engine` line names the oracle engine whose permission flow Ferroan's
//! session follows (D124, P4.12).

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::sync::mpsc::{self, Receiver};
use std::time::{Duration, Instant};

use ferroan_scripting::{
    CHANGED_REGION_START, DocumentError, EngineLayout, HostSay, RanEvent, RegionNote, RegionSink,
    ScriptThread, StartRouting, assign_global_slots, plan_document, state_names, tokenize,
};
use sha2::{Digest, Sha256};
use uuid::Uuid;

/// The recording's script, `fixtures/script-oracle/permrestore.lsl`.
const SCRIPT: &str = include_str!("../../../fixtures/script-oracle/permrestore.lsl");
/// The grant section's document.
const GRANT_DOC: &str = include_str!("../../../fixtures/script-oracle/permrestore.xml");
/// The empty section's document: the granter key behind a zero mask.
const EMPTY_DOC: &str = include_str!("../../../fixtures/script-oracle/permrestore-empty.xml");
/// The zerogranter section's document: the take-controls mask behind the zero key.
const ZERO_DOC: &str = include_str!("../../../fixtures/script-oracle/permrestore-zerogranter.xml");
/// The recording itself.
const RECORDING: &str = include_str!("../../../fixtures/script-oracle/permrestore.txt");
/// The set's own digest, written by the oracle beside the recording.
const DIGEST: &str = include_str!("../../../fixtures/script-oracle/permrestore.sha256");
/// The Pin10 revision the recording names and the fixtures were generated at.
const PIN: &str = "7dbaf74dd6d4c520d31875b7e37a31fade29323a";
/// The zero key: what the empty, zerogranter and denial sections keep.
const ZERO_KEY: &str = "00000000-0000-0000-0000-000000000000";

/// The script's slot map and state-name table, from its own tokens: the
/// script declares no globals, and its one state is `default`.
fn tables() -> (Vec<ferroan_scripting::Global>, Vec<String>) {
    let parsed = tokenize(SCRIPT).unwrap_or_else(|e| panic!("tokenize: {e}"));
    (
        assign_global_slots(&parsed.tokens),
        state_names(&parsed.tokens),
    )
}

fn sha256(text: &str) -> String {
    Sha256::digest(text.as_bytes())
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

fn hex_bytes(hex: &str) -> Vec<u8> {
    hex.as_bytes()
        .chunks(2)
        .map(|pair| {
            let digit = |c: u8| match c {
                b'0'..=b'9' => c - b'0',
                b'a'..=b'f' => c - b'a' + 10,
                _ => panic!("not hex: {}", String::from_utf8_lossy(pair)),
            };
            (digit(pair[0]) << 4) | digit(pair[1])
        })
        .collect()
}

/// One section of the recording: its name and the lines it carries, in
/// order — the shape `tests/permrestore_oracle.rs` parses.
#[derive(Clone)]
struct Section {
    name: String,
    lines: Vec<String>,
}

impl Section {
    /// The text after the first space of every line keyed `key`, in order.
    /// A longer key that starts with `key` — `state-entry` against
    /// `state` — does not match, because what follows the key has to be a
    /// space.
    fn values(&self, key: &str) -> Vec<&str> {
        self.lines
            .iter()
            .filter_map(|line| line.strip_prefix(key))
            .filter_map(|rest| rest.strip_prefix(' '))
            .collect()
    }

    /// The one line keyed `key`.
    fn only(&self, key: &str) -> &str {
        let found = self.values(key);
        assert_eq!(
            found.len(),
            1,
            "{} holds {} {key} lines",
            self.name,
            found.len()
        );
        found[0]
    }
}

/// The recording parsed into its header and its four sections. The header
/// slots are filled only before the first `section` line: the denial section
/// carries an `engine` line of its own, and that line belongs to the section.
fn recording() -> (String, String, String, Vec<Section>) {
    let mut pin = None;
    let mut engine = None;
    let mut script = None;
    let mut sections: Vec<Section> = Vec::new();
    let mut header = true;
    for line in RECORDING.lines() {
        if header {
            if let Some(name) = line.strip_prefix("section ") {
                sections.push(Section {
                    name: name.to_owned(),
                    lines: Vec::new(),
                });
                header = false;
            } else if let Some(rest) = line.strip_prefix("pin ") {
                pin = Some(rest.to_owned());
            } else if let Some(rest) = line.strip_prefix("engine ") {
                engine = Some(rest.to_owned());
            } else if let Some(rest) = line.strip_prefix("script ") {
                script = Some(rest.to_owned());
            } else {
                panic!("a line before any section: {line}");
            }
        } else if let Some(name) = line.strip_prefix("section ") {
            sections.push(Section {
                name: name.to_owned(),
                lines: Vec::new(),
            });
        } else if let Some(section) = sections.last_mut() {
            section.lines.push(line.to_owned());
        } else {
            panic!("a line with no section: {line}");
        }
    }
    (
        pin.expect("the recording names no pin"),
        engine.expect("the recording carries no engine"),
        script.expect("the recording names no script"),
        sections,
    )
}

/// The three document sections with their fixtures, in the recording's
/// order: grant, empty, zerogranter.
fn document_sections() -> (Vec<Section>, Vec<&'static str>) {
    let (_pin, _engine, _script, sections) = recording();
    assert_eq!(
        sections.iter().map(|s| s.name.as_str()).collect::<Vec<_>>(),
        ["grant", "empty", "zerogranter", "denial"]
    );
    (
        sections[..3].to_vec(),
        [GRANT_DOC, EMPTY_DOC, ZERO_DOC].to_vec(),
    )
}

/// The drain's per-note wait: a gap this long with the expected completions
/// in hand ends the drain; without them the drain keeps waiting to the
/// [`WAIT`] bound.
const DRAIN: Duration = Duration::from_millis(250);

/// The longest the converging drain waits for a start's expected completions
/// across every drive.
const WAIT: Duration = Duration::from_secs(30);

/// The routing the recording's starts carry: the requested layout, Phlox
/// the default with both engines loaded, as `variables_restore.rs`'s
/// routing does. The recording's `requested`/`held` lines name the C# side's
/// own routing decision; the thread's is the same layout.
fn routing() -> StartRouting {
    StartRouting {
        object: Uuid::nil(),
        flags: 0,
        layout: EngineLayout::from_region("InWorldz.Phlox", true, true),
    }
}

/// A sink that hands every note to the test, as `variables_restore.rs`'s
/// does.
fn channel_sink() -> (RegionSink, Receiver<RegionNote>) {
    let (tx, rx) = mpsc::channel();
    let sink: RegionSink = Box::new(move |note| {
        let _ = tx.send(note);
    });
    (sink, rx)
}

/// Every note the start handed over across every drive: the says in order.
/// One region-start drive is a budget of eight 2.5 ms wall-clock windows
/// (`kRegionStartSlices` × `kRegionStartQuanta`, `executor.cpp` 11144 and
/// 11154, the count from `ferroan_executor.h` 38), and a loaded host can
/// end it before the start finishes — at the slice cap, or on the engine's
/// punishment sleep on a window that overruns three times its quanta
/// (`Script.cpp` `tryYield`, `executor.cpp` 11151-11152) — with the script
/// thread's scheduler driving the rest without a further call
/// (`schedule_held`, `thread.rs` 2410). The read therefore converges: it
/// ends when every expected completion (`completed`) has arrived in the ran
/// trace and a quiet window has passed with no further notes. A first
/// drive's `ran_state_entry`/`ran_changed`/`finished` readouts are a
/// host-speed contract neither the pin nor production guarantees — the
/// pin's slice is a count of interpreter ticks per pass
/// (`PhloxExecutionScheduler.cs` 66-69, `DoTimeslices` at 1406), so a slow
/// machine spans more passes with the same observable output — which is why
/// the drain, not those readouts, carries the completions; the same
/// accommodation `url_bounds.rs`'s release test records. A fault or a kill
/// fails the test, and a start whose completions never arrive fails at the
/// [`WAIT`] bound.
fn start_says(notes: &Receiver<RegionNote>, completed: &[RanEvent]) -> Vec<HostSay> {
    let mut says = Vec::new();
    let mut ran: Vec<(RanEvent, bool)> = Vec::new();
    let until = Instant::now() + WAIT;
    loop {
        let done = completed.iter().all(|event| {
            ran.iter()
                .any(|(seen, completed_ok)| seen == event && *completed_ok)
        });
        match notes.recv_timeout(DRAIN) {
            Ok(RegionNote::Says(more)) => says.extend(more),
            Ok(RegionNote::Ran(entries)) => ran.extend(entries.iter().copied()),
            Ok(RegionNote::Fault(fault)) => panic!("the session faulted: {fault}"),
            Ok(RegionNote::Killed { message }) => panic!("the script was killed: {message}"),
            Err(mpsc::RecvTimeoutError::Timeout) => {
                if done {
                    break;
                }
                assert!(
                    Instant::now() < until,
                    "the start never delivered its completions: {} says, ran {ran:?}",
                    says.len()
                );
            }
            Err(mpsc::RecvTimeoutError::Disconnected) => {
                panic!("the sink closed before the start converged");
            }
        }
    }
    says
}

/// One say as its channel and text.
fn say_pair(say: &HostSay) -> (i32, String) {
    (
        say.channel,
        String::from_utf8(say.message.clone()).expect("the fixture script says text"),
    )
}

/// The recording's tie to its fixtures: the digest covers the recording,
/// the script line is this source's hash, the pin is the one the fixtures
/// were generated at, and each document section's `document` line is the
/// hash of the fixture this file feeds it.
#[test]
fn the_recording_ties_to_its_fixtures() {
    let (pin, engine, script_hash, sections) = recording();
    assert_eq!(
        sha256(RECORDING),
        DIGEST.trim(),
        "the digest does not cover the recording"
    );
    assert_eq!(pin, PIN, "the recording names another pin");
    assert_eq!(
        script_hash,
        sha256(SCRIPT),
        "the recording is not of permrestore.lsl"
    );
    assert_eq!(
        engine, "YEngine",
        "the document sections did not end on the engine whose reader is the row's"
    );
    let (_, fixtures) = document_sections();
    for (section, fixture) in sections[..3].iter().zip(fixtures) {
        assert_eq!(
            section.only("document"),
            sha256(fixture),
            "{} is not a recording of its fixture",
            section.name
        );
    }
}

/// The plan stage: each document's `<Permissions>` element reads to what the
/// recording says the reader kept. The expected values are the recording's
/// `perms-granter` and `perms-mask` lines, not literals; the three sections
/// differ from the recording's own lines, so a gate the reader dropped
/// reddens the section whose document exercises it.
#[test]
fn the_plan_keeps_what_the_recording_keeps() {
    let (globals, names) = tables();
    assert_eq!(names, ["default"], "the fixture script's state table");
    let (sections, fixtures) = document_sections();
    for (section, fixture) in sections.iter().zip(fixtures) {
        let plan = plan_document(fixture.as_bytes(), &globals, &names)
            .unwrap_or_else(|e| panic!("the {} document: {e}", section.name));
        assert_eq!(
            plan.perms.granter.to_string(),
            section.only("perms-granter"),
            "{}: the granter the reader keeps",
            section.name
        );
        assert_eq!(
            plan.perms.mask,
            section.only("perms-mask").parse::<i32>().expect("the mask"),
            "{}: the mask the reader keeps",
            section.name
        );
    }
    // The three sections are three shapes, from the recording's own lines:
    // the grant keeps a granter key and a non-zero mask, and the two gate
    // sections each keep the zero key and 0. A reader that kept one value
    // for all three would match at most one section.
    let grant = &sections[0];
    assert_ne!(grant.only("perms-granter"), ZERO_KEY);
    assert_ne!(grant.only("perms-mask"), "0");
    for section in &sections[1..] {
        assert_eq!(section.only("perms-granter"), ZERO_KEY);
        assert_eq!(section.only("perms-mask"), "0");
    }
}

/// The pin's `<Permissions>` case at the arms the recording does not carry
/// (`XMRInstCtor.cs` 1058-1080): the missing attributes the pin's
/// `GetNamedItem` null dereference turns into the whole document's
/// `Xstate fail decode` (1089), the granter a zero mask never reads, the two
/// TryParse degradations, the swapped attributes, the negative mask the
/// integer parse answers, and a second element the gates reject leaving an
/// earlier grant standing (the assignment is inside the gates, so a later
/// rejection does not clear it).
#[test]
fn the_gates_arms_the_recording_does_not_carry() {
    let (globals, names) = tables();
    let grant_attrs = "<Permissions granter=\"00000000-0000-0000-0000-000000001919\" mask=\"4\"/>";
    assert!(
        GRANT_DOC.contains(grant_attrs),
        "the grant fixture's element"
    );

    // The missing mask attribute: GetNamedItem answers null, the .Value read
    // throws, and the catch fails the whole document — even with a granter
    // the gates would have read.
    let no_mask = GRANT_DOC.replace(
        grant_attrs,
        "<Permissions granter=\"00000000-0000-0000-0000-000000001919\"/>",
    );
    assert_ne!(no_mask, GRANT_DOC, "the mask substitution must land");
    let error = plan_document(no_mask.as_bytes(), &globals, &names)
        .expect_err("the missing mask attribute must fail the document");
    assert!(
        matches!(&error, DocumentError::Decode(text) if text == "Xstate fail decode"),
        "{error}"
    );

    // The missing granter attribute under a non-zero mask: the same whole
    // document failure.
    let no_granter = GRANT_DOC.replace(grant_attrs, "<Permissions mask=\"4\"/>");
    assert_ne!(no_granter, GRANT_DOC, "the granter substitution must land");
    let error = plan_document(no_granter.as_bytes(), &globals, &names)
        .expect_err("the missing granter attribute must fail the document");
    assert!(
        matches!(&error, DocumentError::Decode(text) if text == "Xstate fail decode"),
        "{error}"
    );

    // The missing granter attribute under a zero mask: the gate never reads
    // it, so the element is no failure and nothing survives.
    let zero_no_granter = GRANT_DOC.replace(grant_attrs, "<Permissions mask=\"0\"/>");
    assert_ne!(
        zero_no_granter, GRANT_DOC,
        "the zero substitution must land"
    );
    let plan = plan_document(zero_no_granter.as_bytes(), &globals, &names)
        .expect("a zero mask reads no granter, so the element cannot fail");
    assert_eq!(plan.perms.granter, Uuid::nil());
    assert_eq!(plan.perms.mask, 0);

    // The unparsable granter text under a non-zero mask: UUID.TryParse
    // answers the zero key (UUID.cs 846-864) and the granter gate rejects —
    // the entry is no failure and nothing survives, the recording's
    // zerogranter shape reached by text instead of by the zero key.
    let broken_granter = GRANT_DOC.replace(
        "granter=\"00000000-0000-0000-0000-000000001919\"",
        "granter=\"not-a-uuid\"",
    );
    assert_ne!(
        broken_granter, GRANT_DOC,
        "the granter substitution must land"
    );
    let plan = plan_document(broken_granter.as_bytes(), &globals, &names)
        .expect("the unparsable granter degrades to the zero key");
    assert_eq!(plan.perms.granter, Uuid::nil());
    assert_eq!(plan.perms.mask, 0);

    // The garbage mask text: int.TryParse answers 0, the granter gate never
    // runs, and nothing survives — even behind a granter the parse would
    // have taken.
    let garbage_mask = GRANT_DOC.replace("mask=\"4\"", "mask=\"abc\"");
    assert_ne!(garbage_mask, GRANT_DOC, "the mask substitution must land");
    let plan = plan_document(garbage_mask.as_bytes(), &globals, &names)
        .expect("the unparsable mask degrades to 0");
    assert_eq!(plan.perms.granter, Uuid::nil());
    assert_eq!(plan.perms.mask, 0);

    // The swapped attributes: the key text is not an integer, the mask
    // parses to 0, and nothing survives — the swap is a wrong read, not a
    // failure.
    let swapped = GRANT_DOC.replace(
        grant_attrs,
        "<Permissions granter=\"4\" mask=\"00000000-0000-0000-0000-000000001919\"/>",
    );
    assert_ne!(swapped, GRANT_DOC, "the swap must land");
    let plan = plan_document(swapped.as_bytes(), &globals, &names)
        .expect("the swapped attributes parse as zero mask");
    assert_eq!(plan.perms.granter, Uuid::nil());
    assert_eq!(plan.perms.mask, 0);

    // The negative mask: int.TryParse answers -4, the mask gate passes, and
    // a non-zero granter takes the grant as parsed — the pin's shape, the
    // recording not carrying it.
    let negative = GRANT_DOC.replace("mask=\"4\"", "mask=\"-4\"");
    assert_ne!(negative, GRANT_DOC, "the negative substitution must land");
    let plan =
        plan_document(negative.as_bytes(), &globals, &names).expect("the negative mask parses");
    assert_eq!(
        plan.perms.granter.to_string(),
        "00000000-0000-0000-0000-000000001919"
    );
    assert_eq!(plan.perms.mask, -4);

    // The second element the gates reject leaves an earlier grant standing:
    // the pin assigns inside the gates (1074-1075), so a later zero-mask
    // element does not clear what an earlier element took.
    let grant_then_rejected = GRANT_DOC.replace(
        grant_attrs,
        &format!(
            "{grant_attrs}<Permissions granter=\"00000000-0000-0000-0000-000000001919\" mask=\"0\"/>"
        ),
    );
    assert_ne!(
        grant_then_rejected, GRANT_DOC,
        "the second element must land"
    );
    let plan = plan_document(grant_then_rejected.as_bytes(), &globals, &names)
        .expect("the rejected second element is no failure");
    assert_eq!(
        plan.perms.granter.to_string(),
        "00000000-0000-0000-0000-000000001919"
    );
    assert_eq!(plan.perms.mask, 4);
}

/// The engine stage, the three document sections end to end through the real
/// script thread: each recording's item and asset carries its document, the
/// restored running script's region-start `changed` says the recording's two
/// lines and nothing else — no `state_entry` say rides in (the recording's
/// `state-entry none`, against the import's readouts) — and the session holds
/// finished and unpaused, as the pin's registered interpreter does.
#[test]
fn the_restore_end_to_end_says_the_recording_lines() {
    let (sections, fixtures) = document_sections();
    let thread = ScriptThread::start().expect("the script thread starts");
    for (section, fixture) in sections.iter().zip(fixtures) {
        let item = Uuid::parse_str(section.only("item")).expect("the recording's item");
        let asset = Uuid::parse_str(section.only("asset")).expect("the recording's asset");
        let (sink, notes) = channel_sink();
        let start = thread
            .region_start_document(
                item,
                asset,
                SCRIPT.as_bytes(),
                fixture.as_bytes(),
                CHANGED_REGION_START,
                true,
                sink,
                routing(),
                None,
                None,
            )
            .expect("the restore starts");
        assert!(
            start.failure.is_none(),
            "{}: {:?}",
            section.name,
            start.failure
        );
        let plan = start.plan.as_ref().expect("the document was planned");
        assert_eq!(
            plan.perms.granter.to_string(),
            section.only("perms-granter"),
            "{}: the plan the engine took",
            section.name
        );
        assert_eq!(
            plan.perms.mask,
            section.only("perms-mask").parse::<i32>().expect("the mask"),
            "{}: the plan the engine took",
            section.name
        );
        // The readouts the recording's `state-entry none` answers: the
        // import posts no state_entry, and the region-start changed is owed.
        // Their running is not a first-drive readout here — the drive is a
        // budget of eight 2.5 ms wall-clock windows a loaded host can end
        // mid-start, with the scheduler driving the rest — so the drain
        // below converges on the ran trace's completions instead, as the
        // helper's doc and `url_bounds.rs` record; the held session's
        // finished flag below is the start's finishing witness.
        assert!(!start.start.queued_state_entry, "{}", section.name);
        assert!(!start.start.ran_state_entry, "{}", section.name);
        assert!(start.start.queued_changed, "{}", section.name);
        // The changed handler's two says: the recording's lines, on channel
        // 0 as the C# run's were, and nothing else — a restore that kept the
        // pending events would say "entry mask ..." first and carry a third
        // line.
        let says: Vec<(i32, String)> = start_says(&notes, &[RanEvent::Changed])
            .iter()
            .map(say_pair)
            .collect();
        let want: Vec<(i32, String)> = section
            .values("said")
            .iter()
            .map(|text| (0, (*text).to_owned()))
            .collect();
        assert_eq!(
            says, want,
            "{}: the changed handler must say the recording's lines",
            section.name
        );
        let held = thread.region_state(item).expect("the read").expect("held");
        assert!(
            held.finished && !held.paused,
            "{}: the session holds",
            section.name
        );
    }
}

/// The denial section end to end: the same source rezzed fresh on the
/// session whose permission flow Ferroan follows, so the start sequence is
/// the pin's — `state_entry` says the empty mask, the take-controls call the
/// mask check refuses shouts the pin's text on DEBUG_CHANNEL (the call P4.12
/// defined), and the arrival changed reads the empty mask and the zero key.
/// The expected lines are the recording's, hex decoded; the fresh run holds
/// the zeros the pin's item holds before any grant.
#[test]
fn the_denial_section_matches_the_fresh_run() {
    let (_pin, _engine, _script, sections) = recording();
    let denial = &sections[3];
    assert_eq!(denial.name, "denial");
    // The four recorded lines: channel and text, in the order the run
    // speaks them.
    let mut want: Vec<(i32, String)> = Vec::new();
    for line in denial.values("said") {
        let mut parts = line.splitn(3, ' ');
        let channel: i32 = parts
            .next()
            .expect("a said line has a channel")
            .parse()
            .expect("the channel is a number");
        let text = String::from_utf8(hex_bytes(parts.next().expect("a said line has hex")))
            .expect("the hex is text");
        assert!(
            parts.next().is_none(),
            "a said line holds more than a channel and hex"
        );
        want.push((channel, text));
    }
    assert_eq!(
        want.len(),
        4,
        "the denial script said other than the four lines"
    );

    let thread = ScriptThread::start().expect("the script thread starts");
    let item = Uuid::from_u128(25001);
    let (sink, notes) = channel_sink();
    let start = thread
        .region_start(
            item,
            item,
            SCRIPT.as_bytes(),
            CHANGED_REGION_START,
            true,
            sink,
            routing(),
            None,
        )
        .expect("the fresh start runs");
    // The fresh start's queue: state_entry posted, the arrival changed
    // posted. Their running converges in the drain below, not in the first
    // drive's readouts — the drive is a budget of eight 2.5 ms windows a
    // loaded host can end mid-start (`start_says`' doc carries the family),
    // and the held session's finished flag below is the start's finishing
    // witness.
    assert!(start.queued_state_entry);
    assert!(start.queued_changed);
    let says: Vec<(i32, String)> = start_says(&notes, &[RanEvent::StateEntry, RanEvent::Changed])
        .iter()
        .map(say_pair)
        .collect();
    assert_eq!(
        says, want,
        "the fresh run must say the recording's four lines"
    );
    let held = thread.region_state(item).expect("the read").expect("held");
    assert!(held.finished && !held.paused);
}

/// The restored granter is a key, not a plain string: the grant document's
/// restore answers the gate's true branch only when the engine's key
/// equality compares the interned key userdata (llsl.cpp
/// `push_uuid_common` 1142-1188, the reading Q247's key gate rides and
/// `variables_restore.rs`'s `the_restored_key_is_a_key_not_a_plain_string`
/// carries for the global slot). A host that pushed the granter as a plain
/// Lua string answers the comparison false and says the else line — the
/// recording's text lines cannot tell the two apart, because `(string)` on
/// either renders the same characters, and this gate is what tells them.
/// The compared text is the recording's own `perms-granter` line, checked
/// against the grant fixture's attribute at run time so a regenerated
/// recording with another key fails here loudly.
#[test]
fn the_restored_granter_is_a_key_not_a_plain_string() {
    let (sections, fixtures) = document_sections();
    let grant_granter = sections[0].only("perms-granter");
    assert!(
        GRANT_DOC.contains(&format!("granter=\"{grant_granter}\"")),
        "the recording's grant line is the fixture's granter attribute"
    );
    assert_ne!(grant_granter, ZERO_KEY);
    let gate_script = format!(
        "default\n{{\n    changed(integer n)\n    {{\n        if (llGetPermissionsKey() == (key)\"{grant_granter}\")\n        {{\n            llSay(0, \"granter is the key\");\n        }}\n        else\n        {{\n            llSay(0, \"granter is not the key\");\n        }}\n    }}\n}}\n"
    );
    let thread = ScriptThread::start().expect("the script thread starts");
    let item = Uuid::from_u128(25002);
    let (sink, notes) = channel_sink();
    let start = thread
        .region_start_document(
            item,
            item,
            gate_script.as_bytes(),
            fixtures[0].as_bytes(),
            CHANGED_REGION_START,
            true,
            sink,
            routing(),
            None,
            None,
        )
        .expect("the gate restore starts");
    assert!(start.failure.is_none());
    let says: Vec<String> = start_says(&notes, &[RanEvent::Changed])
        .iter()
        .map(|say| {
            assert_eq!(say.channel, 0, "the gate script says on channel 0");
            String::from_utf8(say.message.clone()).expect("the gate script says text")
        })
        .collect();
    assert_eq!(
        says,
        vec!["granter is the key".to_owned()],
        "the restored granter must be the engine's key, not a plain string"
    );
}

/// The take-controls call reads the restored mask: the pin's `llTakeControls`
/// checks the grant's mask first (`LSLSystemAPI.cs` 3420-3429) — without
/// `PERMISSION_TAKE_CONTROLS` (`SlConst.cs` 218) it refuses with its own text
/// on DEBUG_CHANNEL, and with the bit set it proceeds into the scene's half,
/// where the granter's absence answers the pin's own no-presence silence
/// (3430-3431) and the session holds no presence. The recording exercises
/// the refusal from `state_entry` at mask 0 only — an import posts no
/// `state_entry` — so this probe drives the call from the arrival `changed`
/// the document start posts: the grant document's mask takes controls
/// silently and the run says on and finishes, and the same call under a mask
/// without the bit still refuses with the pin's text. An always-shout host,
/// an always-silent host, or a constant that does not name bit 4 fails here.
#[test]
fn the_take_controls_call_reads_the_restored_mask() {
    let take_script = "default\n{\n    changed(integer n)\n    {\n        llTakeControls(CONTROL_LBUTTON, TRUE, FALSE);\n        llSay(0, \"after take\");\n    }\n}\n";
    let no_bit = GRANT_DOC.replace(
        "<Permissions granter=\"00000000-0000-0000-0000-000000001919\" mask=\"4\"/>",
        "<Permissions granter=\"00000000-0000-0000-0000-000000001919\" mask=\"1\"/>",
    );
    assert_ne!(no_bit, GRANT_DOC, "the mask substitution must land");

    let thread = ScriptThread::start().expect("the script thread starts");
    // The grant document: the take-controls bit is set, the call is silent
    // and the run says on and finishes.
    let grant_item = Uuid::from_u128(25004);
    let (sink, notes) = channel_sink();
    let grant = thread
        .region_start_document(
            grant_item,
            grant_item,
            take_script.as_bytes(),
            GRANT_DOC.as_bytes(),
            CHANGED_REGION_START,
            true,
            sink,
            routing(),
            None,
            None,
        )
        .expect("the grant restore starts");
    assert!(grant.failure.is_none());
    // The changed's running and the start's finishing are not first-drive
    // readouts here; the drain below converges on the ran trace's Changed
    // completion instead (`start_says`' doc).
    assert!(grant.start.queued_changed);
    let says: Vec<(i32, String)> = start_says(&notes, &[RanEvent::Changed])
        .iter()
        .map(say_pair)
        .collect();
    assert_eq!(
        says,
        vec![(0, "after take".to_owned())],
        "the granted mask must take controls silently"
    );

    // The same call under a mask without the bit: the pin's refusal, then
    // the say that follows it.
    let no_bit_item = Uuid::from_u128(25005);
    let (sink, notes) = channel_sink();
    let denied = thread
        .region_start_document(
            no_bit_item,
            no_bit_item,
            take_script.as_bytes(),
            no_bit.as_bytes(),
            CHANGED_REGION_START,
            true,
            sink,
            routing(),
            None,
            None,
        )
        .expect("the no-bit restore starts");
    assert!(denied.failure.is_none());
    assert!(denied.start.queued_changed);
    // The pin's refusal the recording carries, not a transcription of a
    // cited C# line: the row's rule is that expected values are not copied
    // out of the cited lines (TASKS.md P4.13d), and the denial section's one
    // non-zero-channel `said` line is the pin's llTakeControls denial shout
    // (the header above names it on DEBUG_CHANNEL), hex decoded the way the
    // denial replay reads it. The probe drives the changed arrival the
    // recording does not carry, but the refusal it must produce is the
    // recording's, so the channel and the text are read from it.
    let (_pin, _engine, _script, sections) = recording();
    let denial = &sections[3];
    assert_eq!(denial.name, "denial");
    let refusals: Vec<(i32, String)> = denial
        .values("said")
        .into_iter()
        .filter_map(|line| {
            let mut parts = line.splitn(3, ' ');
            let channel: i32 = parts.next()?.parse().ok()?;
            let text = String::from_utf8(hex_bytes(parts.next()?)).ok()?;
            if parts.next().is_some() || channel == 0 {
                return None;
            }
            Some((channel, text))
        })
        .collect();
    assert_eq!(
        refusals.len(),
        1,
        "the denial section carries other than one non-zero-channel refusal shout"
    );
    let says: Vec<(i32, String)> = start_says(&notes, &[RanEvent::Changed])
        .iter()
        .map(say_pair)
        .collect();
    assert_eq!(
        says,
        vec![refusals[0].clone(), (0, "after take".to_owned()),],
        "a mask without the bit must still refuse with the pin's text"
    );
}

/// A document whose `<Permissions>` element the reader fails whole does not
/// refuse the start: the pin's reader failure deletes the state file and
/// re-runs the fresh default state (`XMRInstCtor.cs` 376-440), so the
/// failure rides the record and the start runs as if there were no document
/// — which for this source is the denial section's own four lines: the
/// fresh script's empty mask, the refused take with the pin's text, and the
/// arrival changed reading the zeros the fresh session holds.
#[test]
fn a_refused_document_falls_back_to_the_fresh_zeros() {
    let grant_attrs = "<Permissions granter=\"00000000-0000-0000-0000-000000001919\" mask=\"4\"/>";
    let no_mask = GRANT_DOC.replace(
        grant_attrs,
        "<Permissions granter=\"00000000-0000-0000-0000-000000001919\"/>",
    );
    assert_ne!(no_mask, GRANT_DOC, "the mask substitution must land");
    let (_pin, _engine, _script, sections) = recording();
    let denial = &sections[3];
    let mut want: Vec<(i32, String)> = Vec::new();
    for line in denial.values("said") {
        let mut parts = line.splitn(3, ' ');
        let channel: i32 = parts
            .next()
            .expect("a channel")
            .parse()
            .expect("the number");
        let text = String::from_utf8(hex_bytes(parts.next().expect("the hex"))).expect("the text");
        want.push((channel, text));
    }

    let thread = ScriptThread::start().expect("the script thread starts");
    let item = Uuid::from_u128(25003);
    let (sink, notes) = channel_sink();
    let start = thread
        .region_start_document(
            item,
            item,
            SCRIPT.as_bytes(),
            no_mask.as_bytes(),
            CHANGED_REGION_START,
            true,
            sink,
            routing(),
            None,
            None,
        )
        .expect("the refused document still starts");
    assert!(start.plan.is_none());
    assert!(
        matches!(&start.failure, Some(DocumentError::Decode(text)) if text == "Xstate fail decode"),
        "{:?}",
        start.failure
    );
    assert_eq!(start.current_state, 0);
    // The fresh start's queue and the zeros the fresh session holds: the
    // recording's denial lines, which is what a fresh run of this source
    // says. state_entry's running converges in the drain below, with the
    // arrival changed's, not in the first drive's readout (`start_says`'
    // doc carries the family).
    assert!(start.start.queued_state_entry);
    let says: Vec<(i32, String)> = start_says(&notes, &[RanEvent::StateEntry, RanEvent::Changed])
        .iter()
        .map(say_pair)
        .collect();
    assert_eq!(
        says, want,
        "the fallback's fresh start says the denial section's lines"
    );
}
