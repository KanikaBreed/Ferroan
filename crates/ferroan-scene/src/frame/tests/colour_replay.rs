// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT

//! Q499's colour, alpha and side-count recording against the pin:
//! `fixtures/script-oracle/colour.txt`, written by `tools/script-oracle` from
//! a real Phlox engine on the Tranquillity pin, replayed here on the Ferroan
//! frame through the region-start path — the entry the production region
//! start runs and the entry the bridge's part owner serves (D39: the frame
//! owns the scene state, and the script thread blocks for the answer while
//! this frame thread answers its own request loop).
//!
//! The recording holds three sections over one script: the lone prim, the
//! two-prim linkset with the script in its root, and the same linkset with the
//! script in its child. Every case's answer is the pin's exact text — the
//! script's own `F` and `V` functions, sign, 24-bit significand, power of two —
//! said with `llSay` on channel 0, so an answer one ulp off, a clamp taken to a
//! different bound, an average summed in the wrong order, a sum cast at the
//! wrong place, a write that landed on the wrong part or nowhere, and a face
//! past the side count that was written all fail the compare byte for byte.
//!
//! Every said line reads the *host*, so the two linkset sections alone tell
//! LINK_ROOT, LINK_THIS and LINK_ALL_CHILDREN apart (each changes the host in
//! one section and leaves it in the other) but not the three that need a part
//! the script cannot read. Each linkset section therefore also records the
//! root's and the child's faces 0, 1 and 2 and their side counts after the
//! run, read from the parts the scene holds; the link writes are aimed at one
//! face each — face 0 belongs to LINK_SET, face 1 to LINK_ALL_OTHERS and face
//! 2 to LINK_THIS — so no later case overwrites an earlier selector's proof.
//! The replay reads those faces back through the stored scene's own entry and
//! compares them the same way.
//!
//! The rules the recording cannot carry are tested beside it: the pin's
//! null-host answers for all eight functions, which no recording can drive
//! because a part derezzed before its script rezzes never runs the script at
//! all.
//!
//! `colour.lsl` is the script the recording is of and `colour-cases.txt` the
//! name and expression of every case, from the tool's one case list; the
//! recording's own `script` line ties the two to the said lines, and
//! `colour.sha256` covers the recording. The recording carries no `queue`
//! line: a colour or alpha write raises the pin's changed event
//! (`SceneObjectPart.cs` 4751-4756 at Pin10), which is the engine's event
//! posting and not this row's subject, so the parse refuses a queue line
//! rather than compare one.

use super::*;
use crate::terse::{ViewerFeed, ViewerUpdate};
use ferroan_scripting::{RanEvent, RegionNote, SceneArgs, SessionId};
use ferroan_types::TextureEntry;

/// The pin the recording is of (REFERENCES.md, `OpenSim-Tranquillity`).
const COLOUR_PIN: &str = "7dbaf74dd6d4c520d31875b7e37a31fade29323a";

/// The longest the replay waits for the frame's say note. The start answer
/// itself is the region start's own wait; the note rides the same channel.
const COLOUR_WAIT: Duration = Duration::from_secs(30);

/// The recorded part ids and item ids of the replay, distinct per section.
const COLOUR_ROOT_UUID: u128 = 0x4990_0001;
const COLOUR_CHILD_UUID: u128 = 0x4990_0002;
const COLOUR_ITEM_BOX: u128 = 0x4990_0011;
const COLOUR_ITEM_ROOT: u128 = 0x4990_0012;
const COLOUR_ITEM_CHILD: u128 = 0x4990_0013;

/// The faces the two linkset sections record, in the tool's order
/// (Colour.cs `ColourReadFaces`).
const COLOUR_READ_FACES: [usize; 3] = [0, 1, 2];

/// The section the parse is filling: every line but `pin` belongs to the
/// section above it, and a line before any section fails the test.
fn current_section(sections: &mut [ColourSection]) -> &mut ColourSection {
    sections
        .last_mut()
        .expect("a colour.txt line before any section")
}

/// One part's recorded state after a section's run: the RGBA of each read
/// face and the part's side count.
#[derive(Default)]
struct ColourPartRead {
    faces: [Option<[f32; 4]>; 3],
    sides: Option<i32>,
}

impl ColourPartRead {
    /// One face's recorded RGBA, by the index in [`COLOUR_READ_FACES`].
    fn face(&self, index: usize) -> Option<[f32; 4]> {
        self.faces[index]
    }

    fn complete(&self) -> bool {
        self.faces.iter().all(Option::is_some) && self.sides.is_some()
    }
}

/// One recorded section: its name, its said bytes in case order, and the two
/// parts' reads the linkset sections carry.
struct ColourSection {
    name: String,
    says: Vec<Vec<u8>>,
    root: ColourPartRead,
    child: ColourPartRead,
}

/// The recording and its two input files, every tie checked: the digest over
/// the recording, the pin, the engine, the script hash per section, and the
/// shape — three sections in the order the oracle runs them, one said line
/// per case per section, no queue line, and the linkset sections' part reads
/// with the box section's absent.
struct ColourRecording {
    script: &'static str,
    cases: Vec<(String, String)>,
    sections: Vec<ColourSection>,
}

impl ColourRecording {
    fn section(&self, name: &str) -> &ColourSection {
        self.sections
            .iter()
            .find(|section| section.name == name)
            .unwrap_or_else(|| panic!("the recording holds no {name} section"))
    }
}

fn colour_recording() -> ColourRecording {
    let text = include_str!("../../../../../fixtures/script-oracle/colour.txt");
    let digest = include_str!("../../../../../fixtures/script-oracle/colour.sha256");
    assert_eq!(
        colour_sha256(text.as_bytes()),
        digest.trim(),
        "the digest does not cover the recording"
    );
    let script = include_str!("../../../../../fixtures/script-oracle/colour.lsl");
    let script_hash = colour_sha256(script.as_bytes());
    let cases_text = include_str!("../../../../../fixtures/script-oracle/colour-cases.txt");
    let cases: Vec<(String, String)> = cases_text
        .lines()
        .map(|line| {
            let (name, expr) = line
                .split_once('\t')
                .unwrap_or_else(|| panic!("a case line has no tab: {line}"));
            (name.to_owned(), expr.to_owned())
        })
        .collect();
    assert!(!cases.is_empty(), "the case list is empty");

    let mut sections: Vec<ColourSection> = Vec::new();
    for line in text.lines() {
        let mut words = line.split(' ');
        match words.next() {
            Some("pin") => {
                assert_eq!(
                    words.next(),
                    Some(COLOUR_PIN),
                    "colour.txt is not the recording at the pin"
                );
                assert!(words.next().is_none(), "a pin line has extra words");
            }
            Some("section") => {
                let name = words
                    .next()
                    .unwrap_or_else(|| panic!("a section line has no name"));
                assert!(words.next().is_none(), "a section line has extra words");
                sections.push(ColourSection {
                    name: name.to_owned(),
                    says: Vec::new(),
                    root: ColourPartRead::default(),
                    child: ColourPartRead::default(),
                });
            }
            Some("engine") => {
                assert_eq!(
                    words.next(),
                    Some("InWorldz.Phlox"),
                    "colour.txt was not recorded on the pinned Phlox engine"
                );
                assert!(words.next().is_none(), "an engine line has extra words");
            }
            Some("script") => {
                let hash = words
                    .next()
                    .unwrap_or_else(|| panic!("a script line has no hash"));
                assert_eq!(
                    hash, script_hash,
                    "a colour.txt section is not the recording of colour.lsl"
                );
                assert!(words.next().is_none(), "a script line has extra words");
            }
            Some("said") => {
                let channel: i32 = words
                    .next()
                    .expect("a said line has no channel")
                    .parse()
                    .expect("the said channel is a number");
                let bytes = hex_decode(words.next().expect("a said line has no hex"));
                assert!(words.next().is_none(), "a said line has extra words");
                assert_eq!(channel, 0, "the recording holds a say on channel {channel}");
                current_section(&mut sections).says.push(bytes);
            }
            Some(what)
                if what.ends_with("-face0")
                    || what.ends_with("-face1")
                    || what.ends_with("-face2") =>
            {
                let part = colour_part_of(what);
                let face: usize = COLOUR_READ_FACES
                    .iter()
                    .position(|&index| what.ends_with(&format!("-face{index}")))
                    .unwrap_or_else(|| panic!("a face line names no read face: {line}"));
                assert_eq!(
                    words.next(),
                    Some("after"),
                    "a face line is recorded once, after the run"
                );
                let value = colour_quad(&mut words, what);
                let section = current_section(&mut sections);
                let read = if part == "root" {
                    &mut section.root
                } else {
                    &mut section.child
                };
                read.faces[face] = Some(value);
            }
            Some(what) if what.ends_with("-sides") => {
                let part = colour_part_of(what);
                assert_eq!(
                    words.next(),
                    Some("after"),
                    "a side count is recorded once, after the run"
                );
                let count = words
                    .next()
                    .expect("a side line has no count")
                    .parse()
                    .expect("the side count is a number");
                assert!(words.next().is_none(), "a side line has extra words");
                let section = current_section(&mut sections);
                let read = if part == "root" {
                    &mut section.root
                } else {
                    &mut section.child
                };
                read.sides = Some(count);
            }
            // The recording carries no queue line (Colour.cs's header gives
            // the reason), so one here is a recording this test does not know.
            Some("queue") => panic!("colour.txt carries a queue line: {line}"),
            _ => panic!("unknown line in colour.txt: {line}"),
        }
    }

    assert_eq!(
        sections.len(),
        3,
        "the recording holds {} sections",
        sections.len()
    );
    let names: Vec<&str> = sections.iter().map(|s| s.name.as_str()).collect();
    assert_eq!(
        names,
        ["box", "linkset-root", "linkset-child"],
        "the recording's sections are not the three part states"
    );
    for section in &sections {
        assert_eq!(
            section.says.len(),
            cases.len(),
            "the {} section recorded {} says for {} cases",
            section.name,
            section.says.len(),
            cases.len()
        );
    }
    for (index, section) in sections.iter().enumerate() {
        // The two linkset sections carry the parts' reads; the box section,
        // whose one part is the host every said line reads, carries none.
        let (want, spelled) = if index == 1 || index == 2 {
            (true, "recorded for")
        } else {
            (false, "not recorded for")
        };
        assert_eq!(
            section.root.complete(),
            want,
            "the {} section's root reads are {} the run",
            section.name,
            spelled
        );
        assert_eq!(
            section.child.complete(),
            want,
            "the {} section's child reads are {} the run",
            section.name,
            spelled
        );
    }
    ColourRecording {
        script,
        cases,
        sections,
    }
}

/// Which part a `-face` or `-sides` line names: the tool writes `root-…` and
/// `child-…`, and anything else is a line this test does not know.
fn colour_part_of(what: &str) -> &'static str {
    if what.starts_with("root-") {
        "root"
    } else if what.starts_with("child-") {
        "child"
    } else {
        panic!("a colour.txt part line names no part: {what}")
    }
}

/// One stored part for the replay: a blank box part with the given uuid, link
/// number and flags, holding one running LSL item when it names one. The blank
/// shape is the pin's box: `PrimitiveBaseShape.CreateBox` at the pin and
/// `prim_type`'s fall-through here both answer a box with no profile or path
/// cuts, so both count the same six sides, and the blank shape's empty texture
/// parses to a fresh entry whose default face is white and opaque as
/// `Shape.Textures`' fallback does (`prim_appearance.rs` `parsed_entry`).
fn colour_part(uuid: Uuid, link_num: i32, item: Option<u128>) -> ObjectPart {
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
fn colour_frame(parts: Vec<ObjectPart>) -> TerrainFrame {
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
/// and the whole run's. The start is the production path's — the frame's
/// `StartRegionScript` handler, the script thread's region-start command with
/// the part's owner as the scene context, and the scene calls answered here,
/// on the frame thread, in frame order (D39).
///
/// The answer carries the first drive's says, and a drive is bounded — eight
/// windows of 2.5 ms of script time, `script.region-start-slices`
/// (docs/LIMITS.md) — so on a slow or loaded host the first drive stops with
/// `state_entry` still in flight and the session goes back to the script
/// thread's run queue, which drives it to the end on its own passes. This
/// recording's script is heavy by the family's standards: its `state_entry` is
/// 62 channel-0 says and every read or write behind them is a scene call the
/// frame thread answers, so a drive spends its eight windows on frame round
/// trips. This therefore waits for the run to end rather than reading the first
/// drive as the whole start — the accommodation `start_anim_script` makes for
/// the same window — because the sink carries every drive's says and the run
/// ends with the `state_entry` completion in a [`RegionNote::Ran`]. The
/// script's start is its `state_entry` alone (`colour.lsl`'s `default` state
/// holds no `changed`, no `timer` and no `on_rez`), so the drive that completes
/// the handler is the drive that finishes, and every drive hands its says before
/// its ran list, which leaves the run whole by the time the completion arrives.
/// The frame's held-session readout is not the signal here: asking the frame for
/// it blocks the frame thread on the script thread, which a drive in flight is
/// blocking on the frame for the scene call it makes.
fn start_colour_script(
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
    let answer = match outcome {
        RegionScriptOutcome::Started { says, .. } => says,
        other => panic!("the section did not start: {other:?}"),
    };
    let mut run: Vec<HostSay> = Vec::new();
    let mut finished = false;
    let deadline = Instant::now() + COLOUR_WAIT;
    while !finished {
        let left = deadline.saturating_duration_since(Instant::now());
        match rx.recv_timeout(left) {
            Ok(RegionNote::Says(says)) => run.extend(says),
            Ok(RegionNote::Ran(ran)) => {
                finished = ran
                    .iter()
                    .any(|&(event, ran_ok)| event == RanEvent::StateEntry && ran_ok);
            }
            Ok(other) => panic!("the sink got {other:?}"),
            Err(error) => panic!(
                "the section's start did not finish within {COLOUR_WAIT:?}: {error}, \
                 after {} said lines",
                run.len()
            ),
        }
    }
    (answer, run)
}

/// The answer is the first drive's says and the run is every drive's, so on a
/// host whose first drive finishes the two are the same lines and on a slow or
/// loaded one the answer is the head of the run. The head is asserted here, byte
/// for byte and channel included, so the section compare below runs against the
/// whole run and the wait drops nothing of the answer's own.
fn assert_head_of_run(what: &str, answer: &[HostSay], run: &[HostSay]) {
    assert!(
        run.starts_with(answer),
        "the {what} section's answer is not the head of its run: the answer holds {} lines, the run {}",
        answer.len(),
        run.len()
    );
}

/// One part's stored texture entry after the run, through the stored scene's
/// own read: the entry the part holds, which is what the pin's scene read sees
/// when it re-parses `Shape.Textures` from the part's stored bytes.
fn read_texture(frame: &TerrainFrame, uuid: Uuid) -> (i32, TextureEntry) {
    let local = frame
        .objects
        .local_id_of_uuid(uuid)
        .unwrap_or_else(|| panic!("no live part carries {uuid}"));
    frame
        .objects
        .part_texture(local)
        .unwrap_or_else(|| panic!("the part {uuid} is not live"))
}

/// Every said line against the recording, byte for byte, each one named by
/// its case: the answer, the channel and the order are all the pin's.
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

/// One recorded part's reads against the replay's own: each face's RGBA and
/// the side count, every one named, so a write that landed on the wrong part,
/// on the wrong face or nowhere fails on the face it moved.
fn assert_part_read(what: &str, got: (i32, TextureEntry), want: &ColourPartRead) {
    for (index, &face) in COLOUR_READ_FACES.iter().enumerate() {
        let expected = want
            .face(index)
            .unwrap_or_else(|| panic!("the {what} part records no face {face}"));
        let actual = colour_face_rgba(&got.1, face);
        assert!(
            same_quad(actual, expected),
            "the {what} part's face {face} is {}, the recording's is {}",
            colour_quad_text(actual),
            colour_quad_text(expected)
        );
    }
    let expected = want
        .sides
        .unwrap_or_else(|| panic!("the {what} part records no side count"));
    assert_eq!(
        got.0, expected,
        "the {what} part counts {} sides, the recording's is {expected}",
        got.0
    );
}

/// The box section: the lone prim, every read and write of the row's eight
/// functions on the part itself. The pin's two ALL_SIDES rules are the sharpest
/// thing here — the colour averages its faces and the alpha *sums* them, in a
/// `double` and cast once — so a port that gave both the same rule answers
/// different text on `get_all_mixed` and `get_alpha_all`.
#[test]
fn the_box_section_matches_the_phlox_recording() {
    let recording = colour_recording();
    let section = recording.section("box");
    let uuid = Uuid::from_u128(COLOUR_ROOT_UUID);
    let frame = colour_frame(vec![colour_part(uuid, 0, Some(COLOUR_ITEM_BOX))]);
    let (answer, run) = start_colour_script(&frame, uuid, COLOUR_ITEM_BOX, recording.script);
    assert_head_of_run("box", &answer, &run);
    assert_says("box", &recording.cases, &run, &section.says);
}

/// The linkset-root section: the script in the group's root. Every said line
/// reads the root, so LINK_ROOT, LINK_THIS and LINK_ALL_CHILDREN each prove
/// what they selected against the child section's, and the two parts' reads
/// after the run carry the three selectors the script cannot read.
#[test]
fn the_linkset_root_section_matches_the_phlox_recording() {
    let recording = colour_recording();
    let section = recording.section("linkset-root");
    let root_uuid = Uuid::from_u128(COLOUR_ROOT_UUID);
    let child_uuid = Uuid::from_u128(COLOUR_CHILD_UUID);
    let frame = colour_frame(vec![
        colour_part(root_uuid, 1, Some(COLOUR_ITEM_ROOT)),
        colour_part(child_uuid, 2, None),
    ]);
    let (answer, run) = start_colour_script(&frame, root_uuid, COLOUR_ITEM_ROOT, recording.script);
    assert_head_of_run("linkset-root", &answer, &run);
    assert_says("linkset-root", &recording.cases, &run, &section.says);
    assert_part_read(
        "linkset-root's root",
        read_texture(&frame, root_uuid),
        &section.root,
    );
    assert_part_read(
        "linkset-root's child",
        read_texture(&frame, child_uuid),
        &section.child,
    );
}

/// The linkset-child section: the same two prims with the script in the child,
/// which is the section that tells the selectors apart from the root section's.
/// The child answers its own colour and the writes reach the parts their link
/// number selects, so a handler that resolved the owner to the group's root, or
/// that wrote the group instead of the parts, fails here and in the root
/// section, by name.
#[test]
fn the_linkset_child_section_matches_the_phlox_recording() {
    let recording = colour_recording();
    let section = recording.section("linkset-child");
    let root_uuid = Uuid::from_u128(COLOUR_ROOT_UUID);
    let child_uuid = Uuid::from_u128(COLOUR_CHILD_UUID);
    let frame = colour_frame(vec![
        colour_part(root_uuid, 1, None),
        colour_part(child_uuid, 2, Some(COLOUR_ITEM_CHILD)),
    ]);
    let (answer, run) =
        start_colour_script(&frame, child_uuid, COLOUR_ITEM_CHILD, recording.script);
    assert_head_of_run("linkset-child", &answer, &run);
    assert_says("linkset-child", &recording.cases, &run, &section.says);
    assert_part_read(
        "linkset-child's root",
        read_texture(&frame, root_uuid),
        &section.root,
    );
    assert_part_read(
        "linkset-child's child",
        read_texture(&frame, child_uuid),
        &section.child,
    );
}

/// The pin's null-host rule that no recording can carry (D181): a scene call
/// whose part is gone — the owner names no live part, in either owner shape —
/// answers what the pin's null host answers for all eight functions of the row
/// (`LSLSystemAPI.cs` 1849, 9468-9476, 9480-9485, 9515-9520 at Pin10): a zero
/// colour, a zero alpha, a zero side count, a zero link side count, and nothing
/// at all for the four writes. The harness cannot drive it from a recording: a
/// part derezzed before its script rezzes never runs the script at all. A live
/// part beside the gone ones carries a texture write of its own, so a handler
/// that wrote past the missing part fails on that part's faces.
#[test]
fn a_gone_part_answers_the_pins_null_host() {
    let live = Uuid::from_u128(COLOUR_ROOT_UUID);
    let gone = Uuid::from_u128(COLOUR_CHILD_UUID);
    let frame = colour_frame(vec![colour_part(live, 0, None)]);
    let before = read_texture(&frame, live);

    for owner in [SceneOwner::Part(gone), SceneOwner::Local(4242)] {
        assert_eq!(
            scene_call_answer(
                &frame,
                SceneCall {
                    func: SCENE_GET_COLOUR,
                    owner,
                    session: SessionId::Item(Uuid::nil()),
                    item: None,
                    args: SceneArgs {
                        ints: vec![0],
                        ..SceneArgs::default()
                    },
                },
            ),
            SceneAnswer::Value(SceneValue::Vector([0.0, 0.0, 0.0])),
            "the gone part's colour is not the pin's null host"
        );
        assert_eq!(
            scene_call_answer(
                &frame,
                SceneCall {
                    func: SCENE_GET_ALPHA,
                    owner,
                    session: SessionId::Item(Uuid::nil()),
                    item: None,
                    args: SceneArgs {
                        ints: vec![0],
                        ..SceneArgs::default()
                    },
                },
            ),
            SceneAnswer::Value(SceneValue::Float(0.0)),
            "the gone part's alpha is not the pin's null host"
        );
        assert_eq!(
            scene_call_answer(
                &frame,
                SceneCall {
                    func: SCENE_GET_NUMBER_OF_SIDES,
                    owner,
                    session: SessionId::Item(Uuid::nil()),
                    item: None,
                    args: SceneArgs::default(),
                },
            ),
            SceneAnswer::Value(SceneValue::Int(0)),
            "the gone part's side count is not the pin's null host"
        );
        assert_eq!(
            scene_call_answer(
                &frame,
                SceneCall {
                    func: SCENE_GET_LINK_NUMBER_OF_SIDES,
                    owner,
                    session: SessionId::Item(Uuid::nil()),
                    item: None,
                    args: SceneArgs {
                        ints: vec![-1],
                        ..SceneArgs::default()
                    },
                },
            ),
            SceneAnswer::Value(SceneValue::Int(0)),
            "the gone part's link side count is not the pin's null host"
        );
        for func in [
            SCENE_SET_COLOUR,
            SCENE_SET_ALPHA,
            SCENE_SET_LINK_COLOUR,
            SCENE_SET_LINK_ALPHA,
        ] {
            assert_eq!(
                scene_call_answer(
                    &frame,
                    SceneCall {
                        func,
                        owner,
                        session: SessionId::Item(Uuid::nil()),
                        item: None,
                        args: SceneArgs {
                            ints: vec![-1, 0],
                            floats: vec![0.5],
                            vectors: vec![[1.0, 0.0, 0.0]],
                            ..SceneArgs::default()
                        },
                    },
                ),
                SceneAnswer::Value(SceneValue::Void),
                "the gone part's write {func} is not the pin's null host"
            );
        }
    }

    let after = read_texture(&frame, live);
    assert_eq!(
        after.0, before.0,
        "the gone part's writes changed the live part's side count"
    );
    for face in COLOUR_READ_FACES {
        assert!(
            same_quad(
                colour_face_rgba(&after.1, face),
                colour_face_rgba(&before.1, face)
            ),
            "the gone part's writes moved the live part's face {face}"
        );
    }
}

/// The pin's `GetLinkNumPart` reads `m_parts.GetArray()` for both its position
/// check and its scan (`SceneObjectGroup.cs` 4201-4213), and that array is the
/// group's storage order (`MapAndArray.cs` 168-179 copies `m_dict.Values`),
/// never the `OrderBy(p => p.LinkNum)` order the set-shaped selectors walk
/// (`LSLSystemAPI.cs` 7057-7064). The recording's linkset is numbered 1 then 2,
/// so the replay above cannot tell the two orders apart; these two groups can.
///
/// Each drives `llSetLinkColor` on face 0 and `llSetLinkAlpha` on face 1
/// through the frame's own request channel — the shape `FrameBridge::deliver`
/// uses — and then reads every part back. The answer is the pin's `Void`
/// whichever part is painted, so the assert is on which part moved, not on the
/// reply. In `[2, 3, 2]` the position check reads the part carrying 3, the pin
/// falls to its scan and answers the first 2, which is the script's own prim; a
/// resolver that sorted first puts the later 2 at the index and paints that
/// child instead. In `[2, 2, 1]` the pin's index carries 2 and answers the
/// second part, while the sorted vector moves the trailing 1 in front and puts
/// the script's own prim there. The two cases therefore disagree about the host
/// in opposite directions, so neither a resolver that sorted first nor one that
/// stopped sorting the set-shaped selectors passes both.
#[test]
fn a_repeated_link_number_paints_the_part_the_storage_order_names() {
    // Three parts of one group, in the storage order the pin's `m_parts`
    // array holds. Distinct from every id the recording names.
    const FIRST: u128 = 0x4990_0101;
    const SECOND: u128 = 0x4990_0102;
    const THIRD: u128 = 0x4990_0103;
    const LINK: i32 = 2;
    const COLOUR_FACE: i32 = 0;
    const ALPHA_FACE: i32 = 1;
    const COLOUR: [f32; 3] = [0.25, 0.5, 0.75];
    const ALPHA: f32 = 0.125;
    let uuids = [
        Uuid::from_u128(FIRST),
        Uuid::from_u128(SECOND),
        Uuid::from_u128(THIRD),
    ];

    // `(the stored LinkNums in storage order, the storage index the pin's
    // GetLinkNumPart answers for link 2)`. Worked from the pin's own body:
    // `parts[1].LinkNum == 2` answers `parts[1]` for `[2, 3, 2]`'s neighbour
    // and for `[2, 2, 1]`, and the scan answers `parts[0]` for `[2, 3, 2]`.
    for (link_nums, named) in [([2, 3, 2], 0usize), ([2, 2, 1], 1usize)] {
        let parts: Vec<ObjectPart> = link_nums
            .iter()
            .enumerate()
            .map(|(index, &link_num)| colour_part(uuids[index], link_num, None))
            .collect();
        let frame = colour_frame(parts);

        // The fixture's premise, read before the answer it is asked for: the
        // group holds the three parts in the order given, each a six-sided
        // blank box whose two faces start at the entry's default.
        let before: Vec<([f32; 4], [f32; 4])> = uuids
            .iter()
            .map(|uuid| {
                let (sides, entry) = read_texture(&frame, *uuid);
                assert_eq!(sides, 6, "the blank part is the pin's box: six sides");
                (
                    colour_face_rgba(&entry, COLOUR_FACE as usize),
                    colour_face_rgba(&entry, ALPHA_FACE as usize),
                )
            })
            .collect();

        for (func, ints, floats, vectors) in [
            (
                SCENE_SET_LINK_COLOUR,
                vec![LINK, COLOUR_FACE],
                Vec::new(),
                vec![COLOUR],
            ),
            (
                SCENE_SET_LINK_ALPHA,
                vec![LINK, ALPHA_FACE],
                vec![ALPHA],
                Vec::new(),
            ),
        ] {
            assert_eq!(
                scene_call_answer(
                    &frame,
                    SceneCall {
                        func,
                        owner: SceneOwner::Part(uuids[0]),
                        session: SessionId::Item(Uuid::nil()),
                        item: None,
                        args: SceneArgs {
                            ints,
                            floats,
                            vectors,
                            ..SceneArgs::default()
                        },
                    },
                ),
                SceneAnswer::Value(SceneValue::Void),
                "a link write answers the pin's void whichever part it paints"
            );
        }

        for (index, uuid) in uuids.iter().enumerate() {
            let (_sides, entry) = read_texture(&frame, *uuid);
            let after = (
                colour_face_rgba(&entry, COLOUR_FACE as usize),
                colour_face_rgba(&entry, ALPHA_FACE as usize),
            );
            if index == named {
                assert!(
                    !same_quad(after.0, before[index].0),
                    "the colour write missed the part the pin names ({index} of {link_nums:?})"
                );
                assert!(
                    !same_quad(after.1, before[index].1),
                    "the alpha write missed the part the pin names ({index} of {link_nums:?})"
                );
            } else {
                assert!(
                    same_quad(after.0, before[index].0) && same_quad(after.1, before[index].1),
                    "part {index} of {link_nums:?} was painted, but the pin's \
                     GetLinkNumPart answers part {named}"
                );
            }
        }
    }
}

/// One viewer attached to the frame and its feed returned: the same attach,
/// seeds, handshake, login, reuse and frame wait
/// `frame/tests/lookat_replay.rs`'s `lookat_viewer` runs, which is the pattern
/// `frame/tests/probes.rs` uses too. Every name it needs comes from `frame.rs`
/// through `use super::*`, as it does in those two files.
fn colour_viewer(frame: &TerrainFrame, agent: Uuid) -> Arc<ViewerFeed> {
    let feed = frame.new_feed();
    let seeds = Arc::new(AtomicBool::new(false));
    let link = ViewerLink {
        feed: Arc::clone(&feed),
        seeds_sent: Arc::clone(&seeds),
        circuit_open: Arc::new(AtomicBool::new(true)),
        look: look_of(&agent.as_u128().to_string()),
        teleport_flags: 1 << 7,
        rights: DeleteRights::default(),
        viewer_god: false,
    };
    frame
        .attach(agent, link)
        .expect("the frame is running")
        .blocking_wait()
        .expect("the attach answered");
    seeds.store(true, Ordering::Release);
    frame
        .handshake_reply(agent, 0x7)
        .expect("the handshake answered");
    login(frame, agent, pose_at([128.0, 128.0, 25.0]));
    reuse(frame, agent);
    wait_frames(frame, 2);
    feed
}

/// One write through the frame's request channel and the full updates the
/// viewer's feed was left holding, as the local ids they name. A write the pin
/// answers with anything but `Void`, or a feed carrying any other kind of
/// update, fails here rather than in the caller.
fn offered_fulls(frame: &TerrainFrame, feed: &ViewerFeed, call: SceneCall) -> Vec<u32> {
    assert_eq!(
        scene_call_answer(frame, call),
        SceneAnswer::Value(SceneValue::Void),
        "a colour or alpha write answers the pin's void"
    );
    let mut ids = Vec::new();
    while let Some(update) = feed.take_update() {
        match update {
            ViewerUpdate::Full { part, .. } => ids.push(part.local_id),
            // `ViewerUpdate` implements no `Debug`, so the kind is named rather
            // than printed.
            ViewerUpdate::Probe { .. } => {
                panic!("a write left the viewer holding a probe, not a full update")
            }
            ViewerUpdate::Kill { .. } => panic!("a write left the viewer holding a kill"),
            ViewerUpdate::Terse(_) | ViewerUpdate::PrimTerse { .. } => {
                panic!("a write left the viewer holding a terse block")
            }
        }
    }
    ids
}

/// The viewer-visible half of the row, which no other test in this file
/// observes: `colour_frame` builds its frame with `TerrainFrame::with_objects`,
/// which takes a heightmap, the groups and the scale limits and no viewer, so
/// `offer_appearance` runs over an empty viewer order everywhere else here and
/// deleting that call would keep every test green. This one logs a viewer in
/// and reads the frame's own feed, so a colour or alpha write is proved to
/// reach the viewer for the part it addressed — and a write that stored nothing
/// is proved to reach it for no part.
///
/// The pin does not make that second half of the claim: `SetColor`
/// (`LSLSystemAPI.cs` 7254-7263 at Pin10) calls `SendFullUpdateToAllClients`
/// unconditionally at 7262, so on the pin a colour the face already holds and a
/// face outside `[0, sides)` both still send, while `SetAlpha` (7266-7299) ends
/// at `UpdateTextureEntry` and sends nothing. The two no-op cases below are
/// therefore the divergence `D-Q499-colour-write-offers-on-change` records,
/// asserted as what Ferroan does, not as a defect claimed to match.
#[test]
fn a_colour_write_offers_the_viewer_and_a_write_that_stores_nothing_does_not() {
    // Three ids past every one the recording names: the two parts of the
    // linkset and the viewer.
    const ROOT: u128 = 0x4990_0111;
    const CHILD: u128 = 0x4990_0112;
    const AGENT: u128 = 0x4990_0113;
    let root = Uuid::from_u128(ROOT);
    let child = Uuid::from_u128(CHILD);
    let frame = colour_frame(vec![
        colour_part(root, 1, None),
        colour_part(child, 2, None),
    ]);
    let root_local = frame
        .objects
        .local_id_of_uuid(root)
        .expect("the frame holds the root");
    let child_local = frame
        .objects
        .local_id_of_uuid(child)
        .expect("the frame holds the child");
    let feed = colour_viewer(&frame, Uuid::from_u128(AGENT));
    // The arrival pass leaves the linkset in the viewer's queue. The test is
    // about what the writes add to it, so that pass is drained first.
    while feed.take_update().is_some() {}
    // Both parts' face 0 before any write, read through the stored scene's own
    // entry: the blank part's default face, which is what the last two asserts
    // measure the move from rather than a literal the wire's own text would
    // have to match.
    let before_root = colour_face_rgba(&read_texture(&frame, root).1, 0);
    let before_child = colour_face_rgba(&read_texture(&frame, child).1, 0);

    let host = SceneOwner::Part(root);
    let colour_call = |colour: [f32; 3], face: i32| SceneCall {
        func: SCENE_SET_COLOUR,
        owner: host,
        session: SessionId::Item(Uuid::nil()),
        item: None,
        args: SceneArgs {
            ints: vec![face],
            floats: Vec::new(),
            vectors: vec![colour],
            ..SceneArgs::default()
        },
    };
    let alpha_call = |alpha: f32, face: i32| SceneCall {
        func: SCENE_SET_ALPHA,
        owner: host,
        session: SessionId::Item(Uuid::nil()),
        item: None,
        args: SceneArgs {
            ints: vec![face],
            floats: vec![alpha],
            vectors: Vec::new(),
            ..SceneArgs::default()
        },
    };
    let link_call = |func, link: i32, face: i32| SceneCall {
        func,
        owner: host,
        session: SessionId::Item(Uuid::nil()),
        item: None,
        args: SceneArgs {
            ints: vec![link, face],
            floats: vec![0.125],
            vectors: vec![[0.25, 0.5, 0.75]],
            ..SceneArgs::default()
        },
    };

    // A colour the entry does not hold, on the host's own face: the offer names
    // the part the write addressed, and only that part.
    assert_eq!(
        offered_fulls(&frame, &feed, colour_call([0.25, 0.5, 0.75], 0)),
        vec![root_local],
        "a colour write that stored something offered no full update for the part it addressed"
    );
    // The same colour again stores nothing, so the pin's unconditional send is
    // the only thing this case separates and Ferroan offers nothing.
    assert_eq!(
        offered_fulls(&frame, &feed, colour_call([0.25, 0.5, 0.75], 0)),
        Vec::<u32>::new(),
        "a colour write that stored nothing offered the viewer a full update"
    );
    // A face outside [0, sides) writes nothing at all (SetColor's two branches
    // and no else), and the entry's bytes do not move.
    assert_eq!(
        offered_fulls(&frame, &feed, colour_call([0.25, 0.5, 0.75], 6)),
        Vec::<u32>::new(),
        "a past-the-sides write offered the viewer a full update"
    );
    // The alpha form on a face whose alpha the entry already holds: 1.0 is the
    // blank part's default, so this stores nothing either.
    assert_eq!(
        offered_fulls(&frame, &feed, alpha_call(1.0, 0)),
        Vec::<u32>::new(),
        "an alpha write that stored nothing offered the viewer a full update"
    );
    // And an alpha the entry does not hold, which does offer.
    assert_eq!(
        offered_fulls(&frame, &feed, alpha_call(0.125, 0)),
        vec![root_local],
        "an alpha write that stored something offered no full update"
    );
    // The link form reaches the part the link number names, which is the child
    // here, and the child's own face moves with it.
    assert_eq!(
        offered_fulls(&frame, &feed, link_call(SCENE_SET_LINK_COLOUR, 2, 0),),
        vec![child_local],
        "llSetLinkColor offered a full update for a part other than the one it addressed"
    );
    // A link number that selects nothing stores nothing and offers nothing.
    assert_eq!(
        offered_fulls(&frame, &feed, link_call(SCENE_SET_LINK_COLOUR, 99, 0),),
        Vec::<u32>::new(),
        "a link write that selected no part offered the viewer a full update"
    );
    // The host's own face 0 was written twice over the run and the child's by
    // the link write, so read both back against the snapshot above: the offers
    // are not the only thing these calls did, and a part that was offered a
    // full update without its entry moving would pass every assert above.
    let root_face = colour_face_rgba(&read_texture(&frame, root).1, 0);
    let child_face = colour_face_rgba(&read_texture(&frame, child).1, 0);
    assert!(
        !same_quad(root_face, before_root),
        "the host's face 0 never moved"
    );
    assert!(
        !same_quad(child_face, before_child),
        "the child's face 0 never moved"
    );
}

/// The two resolvers of `GetLinkParts` name the same part, observed through the
/// handler that reaches the frame's. `Scene::get_link_parts` is private and the
/// frame builds its `Scene` inside request handling, so this cannot call it
/// directly; `llIsLinkGLTFMaterial`'s handler can, and it answers `1` only for
/// the part the resolver selected. A render material is therefore set on the one
/// part the pin names and nowhere else, and the answer says which part the
/// frame's resolver reached: `1` is the part it should, `0` is a resolver that
/// reached another. [`StoredScene::link_parts`]'s own selection is asserted
/// beside it, so the pair is held to naming one part rather than each being
/// checked alone.
///
/// The two orders are the review's: `[2, 3, 2]` in storage order fails the
/// position check on the part carrying 3 and falls to the scan, which answers
/// the root; `[2, 2, 1]` has the position check hit on the second part. A
/// resolver that sorted first reaches neither case's named part: sorting
/// `[2, 3, 2]` stably gives the first, third and second stored parts, so the
/// position check at index 1 lands on the third — the later 2, a child — and
/// sorting `[2, 2, 1]` stably gives the third, first and second, so the
/// position check at index 1 lands on the first, the root. The render material
/// sits on the part the pin names in each case, so the sorting resolver
/// answers `0` in both and never `1` here.
#[test]
fn the_frame_resolver_reaches_the_part_the_stored_one_names() {
    const MATERIAL: u128 = 0x4990_0131;
    let material = Uuid::from_u128(MATERIAL);
    for (link_nums, named) in [([2, 3, 2], 0usize), ([2, 2, 1], 1usize)] {
        let uuids: Vec<Uuid> = link_nums
            .iter()
            .enumerate()
            .map(|(index, _)| Uuid::from_u128(0x4990_0121 + index as u128))
            .collect();
        let mut parts: Vec<ObjectPart> = Vec::new();
        for (index, (&link_num, uuid)) in link_nums.iter().zip(&uuids).enumerate() {
            let mut part = colour_part(*uuid, link_num, None);
            if index == named {
                assert!(
                    crate::gltf::set_render_material(&mut part, 0, material),
                    "the material did not land on the part the pin names"
                );
            }
            parts.push(part);
        }
        let frame = colour_frame(parts);
        let root_local = frame
            .objects
            .local_id_of_uuid(uuids[0])
            .expect("the frame holds the root");
        let named_local = frame
            .objects
            .local_id_of_uuid(uuids[named])
            .expect("the frame holds the part the pin names");

        // The stored resolver, which is what this row's handlers reach.
        assert_eq!(
            frame.objects.link_parts(root_local, 2),
            vec![named_local],
            "the stored resolver does not name the part the pin names for {link_nums:?}"
        );
        // And the frame's, through the handler that reads the selected part.
        assert_eq!(
            scene_call_answer(
                &frame,
                SceneCall {
                    func: SCENE_IS_LINK_GLTF_MATERIAL,
                    owner: SceneOwner::Part(uuids[0]),
                    session: SessionId::Item(Uuid::nil()),
                    item: None,
                    args: SceneArgs {
                        ints: vec![2, 0],
                        ..SceneArgs::default()
                    },
                },
            ),
            SceneAnswer::Value(SceneValue::Int(1)),
            "the frame's resolver reached a part other than the one the pin names \
             for {link_nums:?}, so the two resolvers of GetLinkParts disagree"
        );
    }
}

/// One scene call on the frame's request channel — the bridge's own shape
/// (`FrameBridge::deliver`) — and the answer the frame's loop gave.
fn scene_call_answer(frame: &TerrainFrame, call: SceneCall) -> SceneAnswer {
    let (tx, rx) = mpsc::channel();
    frame
        .request(Request::ScriptScene { call, reply: tx })
        .expect("the frame is running");
    rx.recv_timeout(COLOUR_WAIT)
        .expect("the frame did not answer")
}

/// One face's RGBA as the entry answers it: the face itself when the wire
/// created it, else the default face's, which is what `TextureEntry.GetFace`
/// gives on both sides (`prim_appearance.rs`'s ported note on `GetFace`).
fn colour_face_rgba(entry: &TextureEntry, index: usize) -> [f32; 4] {
    entry
        .face_view(index)
        .or_else(|| entry.default_view())
        .map_or([0.0, 0.0, 0.0, 0.0], |view| {
            [view.rgba.r, view.rgba.g, view.rgba.b, view.rgba.a]
        })
}

/// A quad as the recording's text names it, for a failure message.
fn colour_quad_text(quad: [f32; 4]) -> String {
    format!("{} {} {} {}", quad[0], quad[1], quad[2], quad[3])
}

/// Bit equality of two quads, every NaN equal to every NaN: the recording's
/// text cannot tell one NaN from another.
fn same_quad(got: [f32; 4], want: [f32; 4]) -> bool {
    got.into_iter()
        .zip(want)
        .all(|(g, w)| same_colour_float(g, w))
}

fn same_colour_float(left: f32, right: f32) -> bool {
    (left.is_nan() && right.is_nan()) || left.to_bits() == right.to_bits()
}

/// The four values of one `<part>-face<N> after` line. The tool writes them
/// with its own `F` — the harness's .NET round-trip text — and every one of
/// those texts parses back to the exact float it names: .NET's `R` format is
/// round-trippable and Rust's parser is correctly rounded.
fn colour_quad<'a>(words: &mut impl Iterator<Item = &'a str>, what: &str) -> [f32; 4] {
    let mut quad = [0f32; 4];
    for (index, slot) in quad.iter_mut().enumerate() {
        let word = words
            .next()
            .unwrap_or_else(|| panic!("a {what} line has no value {index}"));
        *slot = word
            .parse()
            .unwrap_or_else(|error| panic!("a {what} value is not a number: {word}: {error}"));
    }
    assert!(words.next().is_none(), "a {what} line has extra words");
    quad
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

fn colour_sha256(bytes: &[u8]) -> String {
    use sha2::{Digest, Sha256};
    Sha256::digest(bytes)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}
