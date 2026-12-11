// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT

//! Q432c's llGetScale and llSetScale recording against the pin:
//! `fixtures/script-oracle/scale.txt`, written by `tools/script-oracle` from
//! a real Phlox engine on the Tranquillity pin, replayed here on the Ferroan
//! frame through the region-start path — the entry the production region
//! start runs and the entry the bridge's part owner serves (D39: the frame
//! owns the scene state, and the script thread blocks for the answer while
//! this frame thread answers its own request loop).
//!
//! The rules the recording cannot carry are tested beside the replay — the
//! gone part's null-host answer and the one-call-in-flight refusal —
//! together with the rezzed script's own-part owner and the physical-prim
//! no-op's reading of the linkset root's `PrimFlags.Physics` rather than the
//! calling part's, both driven on the frame's rez path where the pin posts
//! the part by local id.
//!
//! The recording holds three sections, one per part state: the root prim's
//! own scale written and read back, the physical prim's no-op, and the
//! linkset child's own scale with the root's untouched. Every case's answer
//! is the pin's exact text (the script's own F and V functions: sign,
//! 24-bit significand, power of two), said with `llSay` on channel 0, so an
//! answer one ulp off, a clamp taken to a different bound, a write that
//! landed on the wrong part or nowhere, all fail the compare byte for byte.
//! The linkset section also records the root's scale before and after the
//! run and the child's after, read from the parts the scene holds; the
//! replay reads them back through the frame and compares them the same way.
//!
//! `scale.lsl` is the script the recording is of and `scale-cases.txt` the
//! name and expression of every case, from the tool's one case list; the
//! recording's own `script` line ties the two to the said lines, and
//! `scale.sha256` covers the recording.

use super::*;
use ferroan_scripting::{RegionNote, SceneArgs};

/// The pin the recording is of (REFERENCES.md, `OpenSim-Tranquillity`).
const SCALE_PIN: &str = "7dbaf74dd6d4c520d31875b7e37a31fade29323a";

/// The longest the replay waits for the frame's say note. The start answer
/// itself is the region start's own wait; the note rides the same channel.
const SCALE_WAIT: Duration = Duration::from_secs(30);

/// The recorded part ids and item ids of the replay, distinct per section.
const SCALE_ROOT_UUID: u128 = 0x432c_0001;
const SCALE_CHILD_UUID: u128 = 0x432c_0002;
const SCALE_ITEM_ROOT: u128 = 0x432c_0011;
const SCALE_ITEM_PHYSICAL: u128 = 0x432c_0012;
const SCALE_ITEM_CHILD: u128 = 0x432c_0013;

/// The root's scale, as the oracle sets it (Scale.cs `ScaleRoot`). The
/// compare against the recording fails if the two drift.
const SCALE_ROOT_SCALE: [f32; 3] = [2.0, 0.5, 1.25];

/// The child's scale, as the oracle sets it (Scale.cs `ScaleChild`).
const SCALE_CHILD_SCALE: [f32; 3] = [1.0, 2.0, 0.5];

/// `PrimFlags.Physics` — the bit `ParentGroup.UsesPhysics` reads and the
/// physical section's part carries (stored_scene's own `PHYSICS`).
const SCALE_PHYSICS: u32 = 1;

/// The section the parse is filling: every line but `pin` belongs to the
/// section above it, and a line before any section fails the test.
fn current_section(sections: &mut [ScaleSection]) -> &mut ScaleSection {
    sections
        .last_mut()
        .expect("a scale.txt line before any section")
}

/// One recorded section: its name, its said bytes in case order, the scales
/// the linkset section records around its run, and the queue the run left.
struct ScaleSection {
    name: String,
    says: Vec<Vec<u8>>,
    root_before: Option<[f32; 3]>,
    root_after: Option<[f32; 3]>,
    child_after: Option<[f32; 3]>,
    queue: Option<usize>,
}

/// The recording and its two input files, every tie checked: the digest over
/// the recording, the pin, the engine, the script hash per section, and the
/// shape — three sections in the order the oracle runs them, one said line
/// per case per section, an empty queue, and the linkset's scale reads.
struct ScaleRecording {
    script: &'static str,
    cases: Vec<(String, String)>,
    sections: Vec<ScaleSection>,
}

impl ScaleRecording {
    fn section(&self, name: &str) -> &ScaleSection {
        self.sections
            .iter()
            .find(|section| section.name == name)
            .unwrap_or_else(|| panic!("the recording holds no {name} section"))
    }
}

fn scale_recording() -> ScaleRecording {
    let text = include_str!("../../../../../fixtures/script-oracle/scale.txt");
    let digest = include_str!("../../../../../fixtures/script-oracle/scale.sha256");
    assert_eq!(
        scale_sha256(text.as_bytes()),
        digest.trim(),
        "the digest does not cover the recording"
    );
    let script = include_str!("../../../../../fixtures/script-oracle/scale.lsl");
    let script_hash = scale_sha256(script.as_bytes());
    let cases_text = include_str!("../../../../../fixtures/script-oracle/scale-cases.txt");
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

    let mut sections: Vec<ScaleSection> = Vec::new();
    for line in text.lines() {
        let mut words = line.split(' ');
        match words.next() {
            Some("pin") => {
                assert_eq!(
                    words.next(),
                    Some(SCALE_PIN),
                    "scale.txt is not the recording at the pin"
                );
                assert!(words.next().is_none(), "a pin line has extra words");
            }
            Some("section") => {
                let name = words
                    .next()
                    .unwrap_or_else(|| panic!("a section line has no name"));
                assert!(words.next().is_none(), "a section line has extra words");
                sections.push(ScaleSection {
                    name: name.to_owned(),
                    says: Vec::new(),
                    root_before: None,
                    root_after: None,
                    child_after: None,
                    queue: None,
                });
            }
            Some("engine") => {
                assert_eq!(
                    words.next(),
                    Some("InWorldz.Phlox"),
                    "scale.txt was not recorded on the pinned Phlox engine"
                );
                assert!(words.next().is_none(), "an engine line has extra words");
            }
            Some("script") => {
                let hash = words
                    .next()
                    .unwrap_or_else(|| panic!("a script line has no hash"));
                assert_eq!(
                    hash, script_hash,
                    "a scale.txt section is not the recording of scale.lsl"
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
            Some("root-scale") => {
                let when = words
                    .next()
                    .expect("a root-scale line has no before or after");
                let value = scale_triple(&mut words, "root-scale");
                let section = current_section(&mut sections);
                match when {
                    "before" => section.root_before = Some(value),
                    "after" => section.root_after = Some(value),
                    other => panic!("unknown root-scale {other} in scale.txt"),
                }
            }
            Some("child-scale") => {
                let when = words
                    .next()
                    .expect("a child-scale line has no before or after");
                assert_eq!(when, "after", "the child's scale is recorded once, after");
                let value = scale_triple(&mut words, "child-scale");
                current_section(&mut sections).child_after = Some(value);
            }
            Some("queue") => {
                let count: usize = words
                    .next()
                    .expect("a queue line has no count")
                    .parse()
                    .expect("the queue count is a number");
                assert!(words.next().is_none(), "a queue line has extra words");
                current_section(&mut sections).queue = Some(count);
            }
            _ => panic!("unknown line in scale.txt: {line}"),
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
        ["root", "physical", "linkset"],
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
        assert_eq!(
            section.queue,
            Some(0),
            "the {} section left events in the queue",
            section.name
        );
    }
    let linkset = &sections[2];
    assert!(
        linkset.root_before.is_some()
            && linkset.root_after.is_some()
            && linkset.child_after.is_some(),
        "the linkset section does not record the parts' scales around its run"
    );
    assert!(
        sections[0].root_before.is_none()
            && sections[0].root_after.is_none()
            && sections[0].child_after.is_none()
            && sections[1].root_before.is_none()
            && sections[1].root_after.is_none()
            && sections[1].child_after.is_none(),
        "a scale read is recorded outside the linkset section"
    );
    ScaleRecording {
        script,
        cases,
        sections,
    }
}

/// One stored part for the replay: a blank part with the given uuid, scale
/// and flags, holding one running LSL item when it names one.
fn scale_part(uuid: Uuid, scale: [f32; 3], flags: u32, item: Option<u128>) -> ObjectPart {
    let mut part = crate::xml::blank_part();
    part.uuid = uuid;
    part.shape.scale = scale;
    part.flags = flags;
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
fn scale_frame(parts: Vec<ObjectPart>) -> TerrainFrame {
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
/// and the sink's notes. The start is the production path's — the frame's
/// `StartRegionScript` handler, the script thread's region-start command with
/// the part's owner as the scene context, and the scene calls answered here,
/// on the frame thread, in frame order (D39).
fn start_scale_script(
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
    let says = match outcome {
        RegionScriptOutcome::Started {
            says,
            ran_state_entry,
            finished,
            ..
        } => {
            assert!(ran_state_entry, "state_entry did not run");
            assert!(finished, "the region start did not finish");
            says
        }
        other => panic!("the section did not start: {other:?}"),
    };
    let notes = match rx.recv_timeout(SCALE_WAIT) {
        Ok(RegionNote::Says(says)) => says,
        Ok(other) => panic!("the sink got {other:?}"),
        Err(error) => panic!("no say note arrived: {error}"),
    };
    (says, notes)
}

/// The replay's read of one part's scale, through the frame: the stored
/// scene's own read, on the frame thread, after the run's writes landed.
fn read_scale(frame: &TerrainFrame, uuid: Uuid) -> [f32; 3] {
    let local = frame
        .objects
        .local_id_of_uuid(uuid)
        .unwrap_or_else(|| panic!("no live part carries {uuid}"));
    frame
        .part_scale(local)
        .unwrap()
        .blocking_wait()
        .unwrap()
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

/// The root section: the prim's own scale, read, written and read back. The
/// section's answers carry the pin's clamp chain — the [0.01, 64] the
/// function applies per axis and the scene's 0.001/256 resize limits, with a
/// NaN axis riding both to 256 — in the script's exact text.
#[test]
fn the_root_section_matches_the_phlox_recording() {
    let recording = scale_recording();
    let section = recording.section("root");
    let uuid = Uuid::from_u128(SCALE_ROOT_UUID);
    let frame = scale_frame(vec![scale_part(
        uuid,
        SCALE_ROOT_SCALE,
        0,
        Some(SCALE_ITEM_ROOT),
    )]);
    let (says, notes) = start_scale_script(&frame, uuid, SCALE_ITEM_ROOT, recording.script);
    assert_says("root", &recording.cases, &says, &section.says);
    assert_says("root sink", &recording.cases, &notes, &section.says);
}

/// The physical section: the pin's no-op. Every write answers the untouched
/// initial scale, so a Ferroan handler that resizes a physical prim — or
/// that takes the root section's answers as the physical ones — fails here
/// and in the root section, by name.
#[test]
fn the_physical_section_matches_the_phlox_recording() {
    let recording = scale_recording();
    let section = recording.section("physical");
    let uuid = Uuid::from_u128(SCALE_ROOT_UUID);
    let frame = scale_frame(vec![scale_part(
        uuid,
        SCALE_ROOT_SCALE,
        SCALE_PHYSICS,
        Some(SCALE_ITEM_PHYSICAL),
    )]);
    let (says, notes) = start_scale_script(&frame, uuid, SCALE_ITEM_PHYSICAL, recording.script);
    assert_says("physical", &recording.cases, &says, &section.says);
    assert_says("physical sink", &recording.cases, &notes, &section.says);
}

/// The linkset section: the script's part is the child, and the pin's
/// `m_host` is the part itself — the child answers its own scale and the
/// write resizes the child, leaving the root's scale where it was. The
/// recording's root reads before and after and the child's after are the
/// replay's three part-scale compares; an owner that resolved to the root,
/// or a write that hit the group instead of the part, fails here.
#[test]
fn the_linkset_section_matches_the_phlox_recording() {
    let recording = scale_recording();
    let section = recording.section("linkset");
    let root_uuid = Uuid::from_u128(SCALE_ROOT_UUID);
    let child_uuid = Uuid::from_u128(SCALE_CHILD_UUID);
    let mut root = scale_part(root_uuid, SCALE_ROOT_SCALE, 0, None);
    root.link_num = 1;
    let mut child = scale_part(child_uuid, SCALE_CHILD_SCALE, 0, Some(SCALE_ITEM_CHILD));
    child.link_num = 2;
    let frame = scale_frame(vec![root, child]);

    let want_before = section
        .root_before
        .expect("the linkset section records the root's scale before the run");
    let before = read_scale(&frame, root_uuid);
    assert!(
        same_scale(before, want_before),
        "the root's scale before the run is {}, the recording's is {}",
        scale_v_text(before),
        scale_v_text(want_before)
    );

    let (says, notes) = start_scale_script(&frame, child_uuid, SCALE_ITEM_CHILD, recording.script);
    assert_says("linkset", &recording.cases, &says, &section.says);
    assert_says("linkset sink", &recording.cases, &notes, &section.says);

    let want_after = section
        .root_after
        .expect("the linkset section records the root's scale after the run");
    let after = read_scale(&frame, root_uuid);
    assert!(
        same_scale(after, want_after),
        "the root's scale after the run is {}, the recording's is {}",
        scale_v_text(after),
        scale_v_text(want_after)
    );
    let want_child = section
        .child_after
        .expect("the linkset section records the child's scale after the run");
    let child_after = read_scale(&frame, child_uuid);
    assert!(
        same_scale(child_after, want_child),
        "the child's scale after the run is {}, the recording's is {}",
        scale_v_text(child_after),
        scale_v_text(want_child)
    );
}

/// The pin's null-host rule (D181) that no recording can carry: a scene
/// call whose part is gone — the owner names no live part, in either owner
/// shape — answers what the pin's null host answers: the read `<1, 1, 1>`
/// (`m_host?.Scale ?? Vector3.One`, `LSLSystemAPI.cs` 2033) and the write
/// nothing (2041). The harness cannot drive it from a recording: a part
/// derezzed before its script rezzes never runs the script at all, and one
/// derezzed mid-start stops the session instead of answering the call. The
/// frame-level proof is the call itself, on the frame's request channel —
/// the bridge's own shape — with owners no stored part carries, beside a
/// live part whose own scale the write must leave untouched.
#[test]
fn a_gone_part_answers_the_pins_null_host() {
    let live = Uuid::from_u128(SCALE_ROOT_UUID);
    let gone = Uuid::from_u128(SCALE_CHILD_UUID);
    let frame = scale_frame(vec![scale_part(live, SCALE_ROOT_SCALE, 0, None)]);

    // The read on a UUID no part carries: the null host's vector.
    let answer = scene_call_answer(
        &frame,
        SceneCall {
            func: SCENE_GET_SCALE,
            owner: SceneOwner::Part(gone),
            args: SceneArgs::default(),
        },
    );
    assert_eq!(
        answer,
        SceneAnswer::Value(SceneValue::Vector([1.0, 1.0, 1.0])),
        "the gone part's read is not the pin's null host"
    );

    // The read on a local id no live part carries: the same answer, through
    // the other owner shape's resolution.
    let answer = scene_call_answer(
        &frame,
        SceneCall {
            func: SCENE_GET_SCALE,
            owner: SceneOwner::Local(4242),
            args: SceneArgs::default(),
        },
    );
    assert_eq!(
        answer,
        SceneAnswer::Value(SceneValue::Vector([1.0, 1.0, 1.0])),
        "the gone local id's read is not the pin's null host"
    );

    // The write on the gone UUID: the null host's no-answer, and the live
    // part's own scale untouched — nothing was applied anywhere.
    let answer = scene_call_answer(
        &frame,
        SceneCall {
            func: SCENE_SET_SCALE,
            owner: SceneOwner::Part(gone),
            args: SceneArgs {
                vectors: vec![[9.0, 9.0, 9.0]],
                ..SceneArgs::default()
            },
        },
    );
    assert_eq!(
        answer,
        SceneAnswer::Value(SceneValue::Void),
        "the gone part's write is not the pin's null host"
    );
    assert_eq!(
        read_scale(&frame, live),
        SCALE_ROOT_SCALE,
        "the gone part's write touched the live part"
    );
}

/// The one-call-in-flight rule (D181): the script thread is one, so a second
/// concurrent caller is misuse the bridge refuses rather than queues — the
/// object-say one-in-flight rule's own — and the refusal's text stops the
/// script the way the pin's kill stops it. A bridge whose flag is already
/// set refuses before the channel is touched: the receiver here is dropped
/// at once, so a bridge that lost the check answers the stopped frame's own
/// text instead — a red with its own signature, and no hang on either side.
#[test]
fn a_second_concurrent_call_is_refused() {
    let tx = mpsc::channel().0;
    let bridge = FrameBridge {
        tx,
        in_flight: AtomicBool::new(true),
    };
    let answer = bridge.call(SceneCall {
        func: SCENE_GET_SCALE,
        owner: SceneOwner::Part(Uuid::nil()),
        args: SceneArgs::default(),
    });
    assert_eq!(
        answer,
        SceneAnswer::Failed("a scene call is already in flight".into()),
        "the second concurrent caller was not refused by the bridge's rule"
    );
}

/// One scene call on the frame's request channel — the bridge's own shape
/// (`FrameBridge::deliver`) — and the answer the frame's loop gave.
fn scene_call_answer(frame: &TerrainFrame, call: SceneCall) -> SceneAnswer {
    let (tx, rx) = mpsc::channel();
    frame
        .request(Request::ScriptScene { call, reply: tx })
        .expect("the frame is running");
    rx.recv_timeout(SCALE_WAIT)
        .expect("the frame did not answer")
}

/// The rezzed script's scene context (D181): the thread's `Command::Rez`
/// runs the script's drive under `SceneOwner::Local(routing.object)` — the
/// part's local id, the `LocalId` the pin's `TriggerRezScript` posts
/// (`SceneObjectPartInventory.cs` 557-558). The recording cannot carry this
/// path — the oracle rezzes through the region's own entry — and the
/// null-host test's local id resolves to no part, so this drives the frame's
/// rez path on a linkset child whose scale is distinctive from the root's.
///
/// Each run drives one scene call, because the rez path keeps only the
/// first chat as the run's say (`ChatSink::FirstSay`, executor.cpp 321, and
/// the frame's `RezScript` answer carries that one say): the read run's
/// single say is then unambiguously the read's answer. A run that said
/// something else before its scene call would put the scale line past the
/// first say and the compare below would fail on that other line instead of
/// on the owner. The write run says only a marker — the runner refuses a run
/// whose `state_entry` says nothing (`state_entry did not say`, executor.cpp
/// 2995) — and its write is proven by the frame's own read, not by that say.
/// An owner that resolved to the linkset root, to no part, or to nothing at
/// all says a different line, and the frame's own reads after the runs show
/// the write landing on the child with the root untouched. The script says
/// truncated integers — exact for these values — because this path proves
/// the owner, not the recording's hex format.
#[test]
fn a_rezzed_script_answers_its_own_part() {
    let live = Uuid::from_u128(SCALE_ROOT_UUID);
    let child = Uuid::from_u128(SCALE_CHILD_UUID);
    let frame = scale_frame(vec![
        scale_part(live, SCALE_ROOT_SCALE, 0, None),
        scale_part(child, SCALE_CHILD_SCALE, 0, None),
    ]);
    let child_local = frame
        .objects
        .local_id_of_uuid(child)
        .expect("the frame holds the child");
    // LSL reads no meaning in the layout, so the continuation's own
    // whitespace-skip is the script's shape. The cast style is the
    // recording script's own: a cast wraps a parenthesized expression.
    let read_source = b"default\n\
        {\n\
            state_entry()\n\
            {\n\
                vector s = llGetScale();\n\
                integer ix = (integer)(s.x);\n\
                integer iy = (integer)(s.y);\n\
                integer iz = (integer)(s.z);\n\
                llSay(0, \"read \" + (string)(ix) + \" \" + (string)(iy) + \" \" + (string)(iz));\n\
            }\n\
        }\n";
    // The write run still has to say: the rez path's default-script runner
    // refuses a run whose `state_entry` says nothing (`state_entry did not
    // say`, executor.cpp 2995), so the marker keeps the run admissible. Its
    // write is not proven by that say — the frame's own read after the run
    // is — so the marker's content carries nothing to compare.
    let write_source = b"default\n\
        {\n\
            state_entry()\n\
            {\n\
                llSetScale(<9.0, 8.0, 7.0>);\n\
                llSay(0, \"wrote\");\n\
            }\n\
        }\n";
    let routing = RezRouting {
        object: u64::from(child_local),
        flags: 0,
        layout: shipped_layout(),
    };
    // The read run: one scene call, and its only say is the read's answer.
    let answer = frame
        .rez_script(7, read_source, true, routing.clone())
        .unwrap()
        .blocking_wait()
        .unwrap();
    let say = match answer {
        Ok(say) => say,
        Err(error) => panic!("the read rez did not run: {error:?}"),
    };
    assert_eq!(say.channel, 0, "the script did not say on channel 0");
    assert_eq!(
        &say.message, b"read 1 2 0",
        "the rezzed script did not read the child's own scale (the root would say <2,0,1> and a gone host <1,1,1>)"
    );
    // The write run: one scene call, and its say is only the marker above.
    match frame
        .rez_script(8, write_source, true, routing)
        .unwrap()
        .blocking_wait()
        .unwrap()
    {
        Ok(_) => {}
        Err(error) => panic!("the write rez did not run: {error:?}"),
    }
    assert!(
        same_scale(read_scale(&frame, child), [9.0, 8.0, 7.0]),
        "the child's write did not land on the child"
    );
    assert!(
        same_scale(read_scale(&frame, live), SCALE_ROOT_SCALE),
        "the root moved"
    );
}

/// The physical-prim rule's root resolution (D181, Q432c): the pin's
/// `ParentGroup.UsesPhysics` reads the ROOT's `PrimFlags.Physics`, not the
/// calling part's (`SceneObjectGroup.cs` 510-514, the bit `llSetScale`'s
/// no-op reads at `LSLSystemAPI.cs` 2043). The recording cannot carry it —
/// its physical section is a solo root, so every recorded case puts the
/// script in its own root, and a handler that read the calling part's own
/// flag instead of the root's (or dropped the root resolution entirely)
/// would pass every recorded section. This drives the frame's rez path into
/// the child of a physical root: the pin answers the write nothing, so the
/// child's scale must be untouched. A member-flag handler resizes the child
/// and fails here, with the root's own scale as the second compare.
#[test]
fn a_physical_root_leaves_its_non_physical_child_alone() {
    let root = Uuid::from_u128(SCALE_ROOT_UUID);
    let child = Uuid::from_u128(SCALE_CHILD_UUID);
    let frame = scale_frame(vec![
        scale_part(root, SCALE_ROOT_SCALE, SCALE_PHYSICS, None),
        scale_part(child, SCALE_CHILD_SCALE, 0, None),
    ]);
    let child_local = frame
        .objects
        .local_id_of_uuid(child)
        .expect("the frame holds the child");
    // The write run says only a marker: the rez path's default-script runner
    // refuses a run whose `state_entry` says nothing (`state_entry did not
    // say`, executor.cpp 2995), and the write is proven by the frame's own
    // read, not by that say — so the marker's content carries nothing.
    let source = b"default\n\
        {\n\
            state_entry()\n\
            {\n\
                llSetScale(<9.0, 8.0, 7.0>);\n\
                llSay(0, \"wrote\");\n\
            }\n\
        }\n";
    let routing = RezRouting {
        object: u64::from(child_local),
        flags: 0,
        layout: shipped_layout(),
    };
    match frame
        .rez_script(9, source, true, routing)
        .unwrap()
        .blocking_wait()
        .unwrap()
    {
        Ok(_) => {}
        Err(error) => panic!("the write rez did not run: {error:?}"),
    }
    assert!(
        same_scale(read_scale(&frame, child), SCALE_CHILD_SCALE),
        "the physical root's child was resized: the handler read the member's flag, not the root's"
    );
    assert!(
        same_scale(read_scale(&frame, root), SCALE_ROOT_SCALE),
        "the root moved"
    );
}

/// The mirror of the physical-root test, and the half that turns the
/// root-vs-member mutation red from the other side: the calling part is
/// physical but the root is not, so the pin's `ParentGroup.UsesPhysics`
/// rule reads the non-physical root and the write resizes the child
/// (`LSLSystemAPI.cs` 2043, `SceneObjectGroup.cs` 510-514). A handler that
/// read the calling part's own flag would answer the no-op and leave the
/// child where it was — failing here.
#[test]
fn a_non_physical_root_resizes_its_physical_child() {
    let root = Uuid::from_u128(SCALE_ROOT_UUID);
    let child = Uuid::from_u128(SCALE_CHILD_UUID);
    let frame = scale_frame(vec![
        scale_part(root, SCALE_ROOT_SCALE, 0, None),
        scale_part(child, SCALE_CHILD_SCALE, SCALE_PHYSICS, None),
    ]);
    let child_local = frame
        .objects
        .local_id_of_uuid(child)
        .expect("the frame holds the child");
    let source = b"default\n\
        {\n\
            state_entry()\n\
            {\n\
                llSetScale(<9.0, 8.0, 7.0>);\n\
                llSay(0, \"wrote\");\n\
            }\n\
        }\n";
    let routing = RezRouting {
        object: u64::from(child_local),
        flags: 0,
        layout: shipped_layout(),
    };
    match frame
        .rez_script(10, source, true, routing)
        .unwrap()
        .blocking_wait()
        .unwrap()
    {
        Ok(_) => {}
        Err(error) => panic!("the write rez did not run: {error:?}"),
    }
    assert!(
        same_scale(read_scale(&frame, child), [9.0, 8.0, 7.0]),
        "the non-physical root's physical child was not resized: the handler read the member's flag, not the root's"
    );
    assert!(
        same_scale(read_scale(&frame, root), SCALE_ROOT_SCALE),
        "the root moved"
    );
}

/// A scale as the recording's V text names it, for a failure message.
fn scale_v_text(scale: [f32; 3]) -> String {
    format!("<{}, {}, {}>", scale[0], scale[1], scale[2])
}

/// Bit equality of two scales, every NaN equal to every NaN: the recording's
/// text cannot tell one NaN from another.
fn same_scale(got: [f32; 3], want: [f32; 3]) -> bool {
    got.into_iter().zip(want).all(|(g, w)| same_float(g, w))
}

fn same_float(left: f32, right: f32) -> bool {
    (left.is_nan() && right.is_nan()) || left.to_bits() == right.to_bits()
}

/// The three values of one `root-scale` or `child-scale` line. The tool
/// writes them with its own `V` — the harness's .NET round-trip text, as the
/// position lines of the other recordings carry — and every one of those
/// texts parses back to the exact float it names: .NET's `R` format is
/// round-trippable and Rust's parser is correctly rounded.
fn scale_triple<'a>(words: &mut impl Iterator<Item = &'a str>, what: &str) -> [f32; 3] {
    let mut scale = [0f32; 3];
    for (index, slot) in scale.iter_mut().enumerate() {
        let word = words
            .next()
            .unwrap_or_else(|| panic!("a {what} line has no value {index}"));
        *slot = word
            .parse()
            .unwrap_or_else(|error| panic!("a {what} value is not a number: {word}: {error}"));
    }
    assert!(words.next().is_none(), "a {what} line has extra words");
    scale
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

fn scale_sha256(bytes: &[u8]) -> String {
    use sha2::{Digest, Sha256};
    Sha256::digest(bytes)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}
