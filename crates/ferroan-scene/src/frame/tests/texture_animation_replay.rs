// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT

//! Q432d's worked example for need 1 — the `llSetLinkTextureAnim` recording
//! against the pin: `fixtures/script-oracle/texture-animation.txt`, written by
//! `tools/script-oracle` from a real Phlox engine on the Tranquillity pin,
//! replayed here on the Ferroan frame through the region-start path (D39: the
//! frame owns the scene state, and the script thread blocks for the answer
//! while this frame thread answers its own request loop).
//!
//! The recording holds four sections, one per fact the pin's write must keep
//! separately observable — the animation has no LSL getter, so the compare
//! reads the parts' final bytes through the frame:
//!
//! - root: a solo prim, the full flag word and the ALL_SIDES face written
//!   through LINK_THIS; the part's 16 bytes on the state line.
//! - linkset: a root and a child with the script in the root; the child's
//!   truncating write (sizex 300 and sizey -1 crossing as the pin's unsigned
//!   casts 44 and 255), the root's own, and a link past the last prim that
//!   changes nothing. Both parts' bytes are recorded, so a write that hit the
//!   wrong prim fails.
//! - set: the LINK_SET fan-out; both parts carry the same bytes.
//! - clear: an animation on, then the off mode's empty bytes.
//!
//! The animation posts no script event, so every section's queue line is 0,
//! and the write answers void and shouts nothing: the case says are the
//! script's own markers, and a debug-channel say would fail the pin's run
//! before the recording is written.
//!
//! Each section carries its own script and case list — the four `-cases.txt`
//! files name and express every case — and the recording's own `script` line
//! ties each section to its script's hash; `texture-animation.sha256` covers
//! the recording. The `sides` and `prim` lines are the recording's identity
//! of the parts the state lines refer to: the replay ties them by the pinned
//! uuids below and carries the rest, because the owner mask and the side
//! count are the fixture's own shape facts, not the write's.
//!
//! The file carries one test outside the recording: the binding's
//! float-range edge, [`an_out_of_range_start_stores_the_pins_infinity_bytes`].
//! No recording drives an out-of-range double through a scene float binding,
//! and the scene path's three timing floats ride `scene_float`, whose
//! narrowing past the float range is the pin's `Convert.ToSingle` infinity;
//! the test's expected bytes are the recording's own root bytes with that
//! start field replaced, and its doc names what it kills and what it cannot.

use super::*;
use ferroan_scripting::RegionNote;

/// The pin the recording is of (REFERENCES.md, `OpenSim-Tranquillity`).
const TA_PIN: &str = "7dbaf74dd6d4c520d31875b7e37a31fade29323a";

/// The longest the replay waits for the frame's say note.
const TA_WAIT: Duration = Duration::from_secs(30);

/// The recorded part uuids of the replay (the oracle's TaRoot/TaChild).
const TA_ROOT_UUID: u128 = 0x432d_0001;
const TA_CHILD_UUID: u128 = 0x432d_0002;

/// The rezzed script's item id per section, distinct per run so no two
/// sections share a session.
const TA_ITEM_ROOT: u128 = 0x432d_0011;
const TA_ITEM_LINKSET: u128 = 0x432d_0012;
const TA_ITEM_SET: u128 = 0x432d_0013;
const TA_ITEM_CLEAR: u128 = 0x432d_0014;
/// The float-range edge's own item id, outside the recording's four and
/// outside the block `iw_inventory_replay.rs` holds: the two files shared
/// 0x432d_0015 until this round's review named it, and while each run builds
/// its own frame and script thread so nothing broke, the value meant two
/// things across the item's replay files.
const TA_ITEM_RANGE: u128 = 0x432d_0018;

/// One prim line's identity: the role and the uuid. The line's owner and
/// owner mask are parsed and format-checked but not held — they are the
/// fixture's own shape facts, and the write under test touches neither.
struct TaPrim {
    role: String,
    uuid: Uuid,
}

/// One part's recorded animation bytes: the hex the pin's `AddTextureAnimation`
/// stored, or the off mode's empty blob.
#[derive(Debug)]
enum TaAnim {
    Empty,
    Bytes(Vec<u8>),
}

/// One recorded section: its name, engine, script hash, sides, the prim
/// identity lines, the said bytes in case order, the parts' final animation
/// bytes and the queue the run left.
struct TaSection {
    name: String,
    engine: String,
    script: String,
    sides: i32,
    prims: Vec<TaPrim>,
    says: Vec<Vec<u8>>,
    root_anim: Option<TaAnim>,
    child_anim: Option<TaAnim>,
    queue: Option<usize>,
}

/// One section's script source and case list, keyed by the section name.
struct TaScript {
    name: &'static str,
    source: &'static str,
    cases: Vec<(String, String)>,
    hash: String,
}

/// The recording and its eight input files, every tie checked: the digest
/// over the recording, the pin, the engine, each section's script hash, the
/// per-section case counts, the shape — four sections in the order the oracle
/// runs them, the solo sections without a child prim line, and the queues
/// empty everywhere.
struct TaRecording {
    sections: Vec<TaSection>,
    scripts: Vec<TaScript>,
}

impl TaRecording {
    fn section(&self, name: &str) -> &TaSection {
        self.sections
            .iter()
            .find(|section| section.name == name)
            .unwrap_or_else(|| panic!("the recording holds no {name} section"))
    }

    fn script(&self, name: &str) -> &TaScript {
        self.scripts
            .iter()
            .find(|script| script.name == name)
            .unwrap_or_else(|| panic!("the replay holds no {name} script"))
    }
}

/// One word of a line, panicking with the line's kind when it is missing.
fn ta_word(words: &mut std::str::Split<'_, char>, what: &str, line: &str) -> String {
    words
        .next()
        .unwrap_or_else(|| panic!("a {what} is missing from: {line}"))
        .to_owned()
}

/// A uuid word, parsed and checked for the recording's form.
fn ta_uuid(words: &mut std::str::Split<'_, char>, what: &str, line: &str) -> Uuid {
    let text = ta_word(words, what, line);
    text.parse()
        .unwrap_or_else(|error| panic!("a {what} is not a uuid ({error}): {line}"))
}

fn ta_recording() -> TaRecording {
    let text = include_str!("../../../../../fixtures/script-oracle/texture-animation.txt");
    let digest = include_str!("../../../../../fixtures/script-oracle/texture-animation.sha256");
    assert_eq!(
        ta_sha256(text.as_bytes()),
        digest.trim(),
        "the digest does not cover the recording"
    );

    // The four scripts and case lists, each hashed against its section's
    // `script` line below.
    let mut scripts: Vec<TaScript> = Vec::new();
    for (name, source) in [
        (
            "root",
            include_str!("../../../../../fixtures/script-oracle/texture-animation-root.lsl"),
        ),
        (
            "linkset",
            include_str!("../../../../../fixtures/script-oracle/texture-animation-linkset.lsl"),
        ),
        (
            "set",
            include_str!("../../../../../fixtures/script-oracle/texture-animation-set.lsl"),
        ),
        (
            "clear",
            include_str!("../../../../../fixtures/script-oracle/texture-animation-clear.lsl"),
        ),
    ] {
        let cases_text = match name {
            "root" => include_str!(
                "../../../../../fixtures/script-oracle/texture-animation-root-cases.txt"
            ),
            "linkset" => include_str!(
                "../../../../../fixtures/script-oracle/texture-animation-linkset-cases.txt"
            ),
            "set" => include_str!(
                "../../../../../fixtures/script-oracle/texture-animation-set-cases.txt"
            ),
            _ => include_str!(
                "../../../../../fixtures/script-oracle/texture-animation-clear-cases.txt"
            ),
        };
        let cases: Vec<(String, String)> = cases_text
            .lines()
            .map(|line| {
                let (case, expr) = line
                    .split_once('\t')
                    .unwrap_or_else(|| panic!("a case line has no tab: {line}"));
                (case.to_owned(), expr.to_owned())
            })
            .collect();
        assert!(!cases.is_empty(), "the {name} case list is empty");
        scripts.push(TaScript {
            name,
            source,
            cases,
            hash: ta_sha256(source.as_bytes()),
        });
    }

    let mut sections: Vec<TaSection> = Vec::new();
    for line in text.lines() {
        let mut words = line.split(' ');
        let kind = words
            .next()
            .unwrap_or_else(|| panic!("an empty line in texture-animation.txt"));
        match kind {
            "pin" => {
                assert_eq!(
                    words.next(),
                    Some(TA_PIN),
                    "texture-animation.txt is not the recording at the pin"
                );
                assert!(words.next().is_none(), "a pin line has extra words");
            }
            "section" => {
                let name = ta_word(&mut words, "section name", line);
                assert!(words.next().is_none(), "a section line has extra words");
                sections.push(TaSection {
                    name,
                    engine: String::new(),
                    script: String::new(),
                    sides: -1,
                    prims: Vec::new(),
                    says: Vec::new(),
                    root_anim: None,
                    child_anim: None,
                    queue: None,
                });
            }
            "engine" => {
                let engine = ta_word(&mut words, "engine name", line);
                assert!(words.next().is_none(), "an engine line has extra words");
                current_ta_section(&mut sections).engine = engine;
            }
            "script" => {
                let hash = ta_word(&mut words, "script hash", line);
                assert!(words.next().is_none(), "a script line has extra words");
                current_ta_section(&mut sections).script = hash;
            }
            "sides" => {
                let sides: i32 =
                    ta_word(&mut words, "sides", line)
                        .parse()
                        .unwrap_or_else(|error| {
                            panic!("a sides line is not a number ({error}): {line}")
                        });
                assert!(words.next().is_none(), "a sides line has extra words");
                current_ta_section(&mut sections).sides = sides;
            }
            "prim" => {
                let role = ta_word(&mut words, "prim role", line);
                let uuid = ta_uuid(&mut words, "prim uuid", line);
                // The line reads `owner <uuid> mask <x8>`; the labels tie
                // each word to its field.
                assert_eq!(
                    ta_word(&mut words, "prim owner label", line),
                    "owner",
                    "a prim line's owner label is missing: {line}"
                );
                let _owner = ta_uuid(&mut words, "prim owner", line);
                assert_eq!(
                    ta_word(&mut words, "prim mask label", line),
                    "mask",
                    "a prim line's mask label is missing: {line}"
                );
                let _mask: u32 = u32::from_str_radix(&ta_word(&mut words, "prim mask", line), 16)
                    .unwrap_or_else(|error| panic!("a prim mask is not hex ({error}): {line}"));
                assert!(words.next().is_none(), "a prim line has extra words");
                current_ta_section(&mut sections)
                    .prims
                    .push(TaPrim { role, uuid });
            }
            "said" => {
                let channel: i32 = ta_word(&mut words, "said channel", line)
                    .parse()
                    .unwrap_or_else(|error| {
                        panic!("the said channel is not a number ({error}): {line}")
                    });
                let bytes = ta_hex(&ta_word(&mut words, "said hex", line), line);
                assert!(words.next().is_none(), "a said line has extra words");
                assert_eq!(channel, 0, "the recording holds a say on channel {channel}");
                current_ta_section(&mut sections).says.push(bytes);
            }
            "root-anim" | "child-anim" => {
                let anim = ta_anim(&mut words, line);
                let section = current_ta_section(&mut sections);
                if kind == "root-anim" {
                    assert!(
                        section.root_anim.is_none(),
                        "the {} section records two root animation lines",
                        section.name
                    );
                    section.root_anim = Some(anim);
                } else {
                    assert!(
                        section.child_anim.is_none(),
                        "the {} section records two child animation lines",
                        section.name
                    );
                    section.child_anim = Some(anim);
                }
            }
            "queue" => {
                let count: usize = ta_word(&mut words, "queue count", line)
                    .parse()
                    .unwrap_or_else(|error| {
                        panic!("the queue count is not a number ({error}): {line}")
                    });
                assert!(words.next().is_none(), "a queue line has extra words");
                current_ta_section(&mut sections).queue = Some(count);
            }
            other => panic!("unknown line in texture-animation.txt: {other}"),
        }
    }

    let names: Vec<&str> = sections.iter().map(|s| s.name.as_str()).collect();
    assert_eq!(
        names,
        ["root", "linkset", "set", "clear"],
        "the recording's sections are not the four texture-animation facts"
    );
    for section in &sections {
        assert_eq!(
            section.engine, "InWorldz.Phlox",
            "the {} section was not recorded on the pinned Phlox engine",
            section.name
        );
        let script = scripts
            .iter()
            .find(|script| script.name == section.name)
            .unwrap_or_else(|| panic!("the {} section has no script of its own", section.name));
        assert_eq!(
            section.script, script.hash,
            "the {} section is not the recording of its own script",
            section.name
        );
        assert_eq!(
            section.says.len(),
            script.cases.len(),
            "the {} section recorded {} says for {} cases",
            section.name,
            section.says.len(),
            script.cases.len()
        );
        assert_eq!(
            section.queue,
            Some(0),
            "the {} section left events in the queue",
            section.name
        );
        assert!(
            section.root_anim.is_some(),
            "the {} section records no root animation",
            section.name
        );
        assert!(
            section.sides > 0,
            "the {} section records no sides",
            section.name
        );
        let root = section
            .prims
            .iter()
            .find(|prim| prim.role == "root")
            .unwrap_or_else(|| panic!("the {} section records no root prim", section.name));
        assert_eq!(
            root.uuid,
            Uuid::from_u128(TA_ROOT_UUID),
            "the {} section's root prim is not the pinned uuid",
            section.name
        );
        let child_count = section
            .prims
            .iter()
            .filter(|prim| prim.role == "child")
            .count();
        let linkset = section.name == "linkset" || section.name == "set";
        assert_eq!(
            child_count,
            usize::from(linkset),
            "the {} section records {} child prim lines, the run's shape is {}",
            section.name,
            child_count,
            linkset
        );
        if linkset {
            let child = section
                .prims
                .iter()
                .find(|prim| prim.role == "child")
                .expect("the linkset shape checked the child line");
            assert_eq!(
                child.uuid,
                Uuid::from_u128(TA_CHILD_UUID),
                "the {} section's child prim is not the pinned uuid",
                section.name
            );
            assert!(
                section.child_anim.is_some(),
                "the {} section records no child animation",
                section.name
            );
        } else {
            assert!(
                section.child_anim.is_none(),
                "the {} section records a child animation outside a linkset run",
                section.name
            );
        }
    }

    TaRecording { sections, scripts }
}

/// The section the parse is filling: every line but `pin` belongs to the
/// section above it, and a line before any section fails the test.
fn current_ta_section(sections: &mut [TaSection]) -> &mut TaSection {
    sections
        .last_mut()
        .expect("a texture-animation.txt line before any section")
}

/// One animation word: the off mode's `empty`, or the recorded hex.
fn ta_anim(words: &mut std::str::Split<'_, char>, line: &str) -> TaAnim {
    let value = ta_word(words, "animation", line);
    assert!(words.next().is_none(), "an animation line has extra words");
    if value == "empty" {
        return TaAnim::Empty;
    }
    TaAnim::Bytes(ta_hex(&value, line))
}

/// Hex bytes, the recording's own encoding.
fn ta_hex(text: &str, line: &str) -> Vec<u8> {
    assert_eq!(text.len() % 2, 0, "an odd-length hex in: {line}");
    (0..text.len() / 2)
        .map(|i| {
            u8::from_str_radix(&text[i * 2..i * 2 + 2], 16)
                .unwrap_or_else(|error| panic!("a hex byte is invalid ({error}): {line}"))
        })
        .collect()
}

fn ta_sha256(bytes: &[u8]) -> String {
    use sha2::{Digest, Sha256};
    Sha256::digest(bytes)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

/// One stored part for the replay: a blank part with the given uuid and link
/// number, holding one running LSL item when it names one.
fn ta_part(uuid: Uuid, link_num: i32, item: Option<u128>) -> ObjectPart {
    let mut part = crate::xml::blank_part();
    part.uuid = uuid;
    part.link_num = link_num;
    if let Some(item) = item {
        let mut row = crate::xml::blank_item(1);
        row.item_id = Uuid::from_u128(item);
        row.inv_type = INV_TYPE_LSL;
        row.running = true;
        part.items.push(row);
    }
    part
}

/// A frame holding one group with the given parts.
fn ta_frame(parts: Vec<ObjectPart>) -> TerrainFrame {
    TerrainFrame::with_objects(
        None,
        Arc::new(vec![ObjectGroup {
            from_item_id: Uuid::nil(),
            rez_parameter: None,
            parts,
        }]),
        None,
    )
    .unwrap()
}

/// The region start of one stored item through the frame: the answer's says
/// and the sink's notes, the production path's (D39).
///
/// The region start answers **one drive, not the whole sequence**
/// (`RegionStart`'s `ran_state_entry`/`finished` are that drive's readout,
/// and the script thread's scheduler drives the rest). A drive the engine
/// parks — the eight slices of work budgeting it out, or a sleep the run
/// itself asked for — leaves `state_entry` unrun in *that* drive; since
/// Q630a the cap is interpreter work on the engine's work clock, and the
/// drive drops the engine's slowness punishment instead of serving it as
/// the script's park, so a loaded host no longer splits a drive by itself.
/// The scheduler resumes the held session at its wake and the resume drive
/// runs the rest, handing its say to the sink. So every drive's says reach
/// the sink, and this helper waits the section's say on the sink rather
/// than racing the first drive's outcome: asserting the first drive's
/// `ran_state_entry`/`finished` reddens on a split run (the
/// region-start-window flake family, whose member this file's range edge
/// joined). A normal
/// one-drive run is unchanged — it finished, so the first drive and the
/// sink carry the same says — and a parked run is judged on the say the
/// resume drive made and the bytes the scene call stored, which is what the
/// sections compare.
fn start_ta_script(
    frame: &TerrainFrame,
    part: Uuid,
    item: u128,
    source: &str,
) -> (Vec<HostSay>, Vec<HostSay>) {
    let item = RegionScriptItem {
        item_id: Uuid::from_u128(item),
        part_id: part,
        asset_id: Uuid::nil(),
    };
    let (tx, rx) = mpsc::channel();
    let sink: RegionSink = Box::new(move |note| {
        let _ = tx.send(note);
    });
    let outcome = frame
        .start_region_script(item, source.as_bytes(), true, sink, shipped_layout())
        .unwrap()
        .blocking_wait()
        .unwrap();
    let (first_says, ran_state_entry, finished) = match outcome {
        RegionScriptOutcome::Started {
            says,
            ran_state_entry,
            finished,
            ..
        } => (says, ran_state_entry, finished),
        other => panic!("the section did not start: {other:?}"),
    };
    // Every drive hands its says to the sink, so this is the run's whole say
    // sequence whether the first drive ran `state_entry` to the end or a
    // resume drive did after the engine parked the first one.
    let notes = match rx.recv_timeout(TA_WAIT) {
        Ok(RegionNote::Says(says)) => says,
        Ok(other) => panic!("the sink got {other:?}"),
        Err(error) => panic!("no say note arrived: {error}"),
    };
    assert!(
        ran_state_entry || !notes.is_empty(),
        "state_entry did not run: the first drive left it unrun and the sink got no say"
    );
    if ran_state_entry {
        assert!(finished, "the region start did not finish");
    }
    // The says the run made: the first drive's when it finished the sequence,
    // the sink's — the resume drive's — when the engine parked the first one.
    let says = if ran_state_entry {
        first_says
    } else {
        notes.clone()
    };
    (says, notes)
}

/// The replay's read of one part's animation bytes, through the frame: the
/// stored scene's own read, on the frame thread, after the run's writes
/// landed.
fn read_anim(frame: &TerrainFrame, uuid: Uuid) -> Vec<u8> {
    let local = frame
        .objects
        .local_id_of_uuid(uuid)
        .unwrap_or_else(|| panic!("no live part carries {uuid}"));
    frame
        .part_state(local)
        .unwrap()
        .blocking_wait()
        .unwrap()
        .unwrap_or_else(|| panic!("the part {uuid} is not live"))
        .texture_animation
}

/// The recorded animation against the replay's bytes: the off mode's empty
/// blob, or the pin's stored 16 bytes byte for byte.
fn assert_anim(what: &str, want: &TaAnim, got: &[u8]) {
    match want {
        TaAnim::Empty => assert!(
            got.is_empty(),
            "the {what} animation is {} bytes, the pin's off mode stored none",
            got.len()
        ),
        TaAnim::Bytes(bytes) => assert_eq!(
            got,
            bytes.as_slice(),
            "the {what} animation: Ferroan holds {:02x?}, the pin recorded {:02x?}",
            got,
            bytes
        ),
    }
}

/// Every said line against the recording, byte for byte, each one named by
/// its case: the marker, the channel and the order are all the pin's.
fn assert_says(what: &str, cases: &[(String, String)], got: &[HostSay], recorded: &[Vec<u8>]) {
    assert_eq!(
        got.len(),
        recorded.len(),
        "the {what} section said {} lines, the pin recorded {}",
        got.len(),
        recorded.len()
    );
    assert_eq!(
        got.len(),
        cases.len(),
        "the {what} section's says do not line up with the case list"
    );
    for (((name, _expr), say), want) in cases.iter().zip(got).zip(recorded) {
        assert_eq!(say.channel, 0, "the case {name} did not say on channel 0");
        assert_eq!(
            &say.message,
            want,
            "case {name}: Ferroan says {:?}, the pin recorded {:?}",
            String::from_utf8_lossy(&say.message),
            String::from_utf8_lossy(want)
        );
    }
}

/// The root section: the solo prim's full write — the flag word, the
/// ALL_SIDES face and the three timing floats — as the part's 16 bytes. A
/// face the write took as anything but 255, a size it did not store, a float
/// in the wrong order or endianness, all fail the compare.
#[test]
fn the_root_section_matches_the_phlox_recording() {
    let recording = ta_recording();
    let section = recording.section("root");
    let script = recording.script("root");
    let uuid = Uuid::from_u128(TA_ROOT_UUID);
    let frame = ta_frame(vec![ta_part(uuid, 1, Some(TA_ITEM_ROOT))]);
    let (says, notes) = start_ta_script(&frame, uuid, TA_ITEM_ROOT, script.source);
    assert_says("root", &script.cases, &says, &section.says);
    assert_says("root sink", &script.cases, &notes, &section.says);
    let want = section
        .root_anim
        .as_ref()
        .expect("the parse checked the root animation line");
    assert_anim("root", want, &read_anim(&frame, uuid));
}

/// The linkset section: the script in the root, the child's truncating
/// write, the root's own and the past-the-end no-op. Both parts' recorded
/// bytes are the compare: a write that hit the wrong prim, a link selection
/// that took 9 of 2 prims, or a truncating cast taken to a different bound
/// all fail here.
#[test]
fn the_linkset_section_matches_the_phlox_recording() {
    let recording = ta_recording();
    let section = recording.section("linkset");
    let script = recording.script("linkset");
    let root_uuid = Uuid::from_u128(TA_ROOT_UUID);
    let child_uuid = Uuid::from_u128(TA_CHILD_UUID);
    let frame = ta_frame(vec![
        ta_part(root_uuid, 1, Some(TA_ITEM_LINKSET)),
        ta_part(child_uuid, 2, None),
    ]);
    let (says, notes) = start_ta_script(&frame, root_uuid, TA_ITEM_LINKSET, script.source);
    assert_says("linkset", &script.cases, &says, &section.says);
    assert_says("linkset sink", &script.cases, &notes, &section.says);
    let want_root = section
        .root_anim
        .as_ref()
        .expect("the parse checked the root animation line");
    assert_anim("linkset root", want_root, &read_anim(&frame, root_uuid));
    let want_child = section
        .child_anim
        .as_ref()
        .expect("the parse checked the child animation line");
    assert_anim("linkset child", want_child, &read_anim(&frame, child_uuid));
}

/// The set section: the LINK_SET fan-out over both parts of the linkset. The
/// two recorded blobs are the same bytes; a selection that took the root
/// only, or wrote the child's blob onto the root, fails the compare.
#[test]
fn the_set_section_matches_the_phlox_recording() {
    let recording = ta_recording();
    let section = recording.section("set");
    let script = recording.script("set");
    let root_uuid = Uuid::from_u128(TA_ROOT_UUID);
    let child_uuid = Uuid::from_u128(TA_CHILD_UUID);
    let frame = ta_frame(vec![
        ta_part(root_uuid, 1, Some(TA_ITEM_SET)),
        ta_part(child_uuid, 2, None),
    ]);
    let (says, notes) = start_ta_script(&frame, root_uuid, TA_ITEM_SET, script.source);
    assert_says("set", &script.cases, &says, &section.says);
    assert_says("set sink", &script.cases, &notes, &section.says);
    let want_root = section
        .root_anim
        .as_ref()
        .expect("the parse checked the root animation line");
    assert_anim("set root", want_root, &read_anim(&frame, root_uuid));
    let want_child = section
        .child_anim
        .as_ref()
        .expect("the parse checked the child animation line");
    assert_anim("set child", want_child, &read_anim(&frame, child_uuid));
}

/// The clear section: an animation on, then the off mode. The recorded root
/// bytes are the empty blob the pin's `AddTextureAnimation` stores for the
/// off mode — a Ferroan write that kept the first animation, or stored a
/// zeroed 16 bytes instead of the empty blob, fails the compare.
#[test]
fn the_clear_section_matches_the_phlox_recording() {
    let recording = ta_recording();
    let section = recording.section("clear");
    let script = recording.script("clear");
    let uuid = Uuid::from_u128(TA_ROOT_UUID);
    let frame = ta_frame(vec![ta_part(uuid, 1, Some(TA_ITEM_CLEAR))]);
    let (says, notes) = start_ta_script(&frame, uuid, TA_ITEM_CLEAR, script.source);
    assert_says("clear", &script.cases, &says, &section.says);
    assert_says("clear sink", &script.cases, &notes, &section.says);
    let want = section
        .root_anim
        .as_ref()
        .expect("the parse checked the root animation line");
    assert_anim("clear", want, &read_anim(&frame, uuid));
}

/// The binding's float-range edge, which no recording holds: the root
/// section's own call with its `start` past the float range. The three
/// timing floats ride `scene_float` (`executor.cpp`), which narrows through
/// `narrow_to_float` — a double past `FLT_MAX` reaches the binding as the
/// pin's `Convert.ToSingle` infinity instead of the platform cast's result —
/// and every scene float binding marshals through it, so the scene path's
/// edge is this test's and not the recording's: the pen-colour probe holds
/// the pure twin's, and no recording drives an out-of-range value.
///
/// The expected bytes are the pin's. The pin's builtin takes `float start`
/// (`LSLSystemAPI.cs` 9647 at Pin10), the engine's double reaching it
/// through `ConvToFloat`'s fall-through arm, `Convert.ToSingle`
/// (`InWorldz.Phlox/Glue/SyscallShim.cs` 66-73 and
/// `InWorldz.Phlox/VM/Interpreter.Actions.cs` 51-58), which answers
/// `Infinity` for `1e300` — measured on .NET 10.0.15 and recorded in
/// [docs/found/Q432d.md](../../../docs/found/Q432d.md) beside the pure
/// twin's probe — and `AddTextureAnimation` (`SceneObjectPart.cs`
/// 2186-2207) stores it little-endian at offset 4, the infinity's
/// IEEE-754 encoding `00 00 80 7f`. The other twelve bytes are the
/// recording's own root section's: its `root-anim` line
/// `1bff08080000003f000000400000803f` holds the same mode, face, sizes,
/// length and rate, and this call changes nothing but the start.
///
/// What the test kills: a scene reader that refuses the out-of-range value
/// (the call would fail and the part keep no bytes), floats swapped or
/// stored big-endian, and a write that never lands. What it cannot kill on
/// the CI hosts: a reverted bare `static_cast<float>` — `cvtsd2ss` and
/// `fcvt` answer infinity for the overflow too — which is why the two edges
/// are taken by hand, for the portability the found note records and not
/// for a test.
#[test]
fn an_out_of_range_start_stores_the_pins_infinity_bytes() {
    let uuid = Uuid::from_u128(TA_ROOT_UUID);
    let frame = ta_frame(vec![ta_part(uuid, 1, Some(TA_ITEM_RANGE))]);
    let source = "default\n{\n    state_entry()\n    {\n        llSetLinkTextureAnim(LINK_THIS, ANIM_ON | SMOOTH | LOOP | PING_PONG, ALL_SIDES, 8, 8, 1e300, 2.0, 1.0);\n        llSay(0, \"done\");\n    }\n}\n";
    let (says, notes) = start_ta_script(&frame, uuid, TA_ITEM_RANGE, source);
    assert_eq!(
        says.len(),
        1,
        "the run did not say exactly one line: {notes:?}"
    );
    assert_eq!(&says[0].message, b"done", "the run's own say is not there");
    let got = read_anim(&frame, uuid);
    let want: [u8; 16] = [
        0x1b, // mode: ANIM_ON|SMOOTH|LOOP|PING_PONG
        0xff, // face: ALL_SIDES as the pin's 255
        8,    // sizex
        8,    // sizey
        0x00, 0x00, 0x80, 0x7f, // start: the pin's Convert.ToSingle infinity
        0x00, 0x00, 0x00, 0x40, // length: 2.0
        0x00, 0x00, 0x80, 0x3f, // rate: 1.0
    ];
    assert_eq!(
        got, want,
        "the stored animation is not the pin's bytes for an out-of-range start"
    );
}
