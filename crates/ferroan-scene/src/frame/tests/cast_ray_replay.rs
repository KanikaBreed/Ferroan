// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT

//! Q471's cast-ray recording against the pin:
//! `fixtures/script-oracle/cast-ray.txt`, written by `tools/script-oracle`
//! from a real Phlox engine on the Tranquillity pin over the pin's own test
//! seam (the `BasicScene` subclass the pin's cast-ray filtering test uses),
//! replayed here on the Ferroan frame through the region-start path — the
//! entry the production region start runs and the entry the bridge's part
//! owner serves (D39).
//!
//! The recording holds five sections. Two replay: the boxes section over
//! the full scene — the script's own static host prim, two further static
//! boxes, a physical box, a volume-detect box and a physical+phantom box,
//! all on one downward ray over the flat terrain — with the whole option
//! walk, the data flags, the count and its clamp, the three reproducible
//! rejects, the phantom ask, the self-only and miss and short rays and the
//! zero count; and the linkset section with a two-prim host over a two-prim
//! target. Every case's answer is the pin's exact text — the script's own F
//! and V functions over Dump's typed elements, each key and string element
//! written as the `llGetListEntryType` number the engine answered for it, the
//! pin answering TYPE_KEY (4) for the answer's item ids — said with `llSay` on
//! channel 0, so a hit in the wrong place, a key or link number read from the
//! wrong part, an element in the wrong type, a normal or a position one ulp
//! off, an asked count without the own-prims term, or a skip that dropped the
//! wrong part all fail the compare byte for byte.
//!
//! The scene the replay places is the recording's: the same UUIDs, the same
//! centres on the (128, 128) vertical, 2 m cubes as the analytic box the
//! uncut-shape recipe cooks (the Ferroan-side probe showed Jolt's box hits
//! are exactly the stand-in's slab arithmetic for these shapes), and the
//! same flat 20 m terrain whose hit bits the committed test re-measures
//! exactly (`crates/ferroan-physics/tests/cast_terrain_bits.rs`) and the
//! Pin9 jolt-record fixtures corroborate in the normal. The physical and the
//! physical+phantom prims are dynamics at zero gravity modifier, so a
//! stepped frame holds them at the placed pose; the volume-detect prim is
//! the sensor the phantom ask alone answers; the rest are statics.
//!
//! The three sections the recording carries that Ferroan cannot answer here
//! are parsed, not replayed: the agents section (Ferroan casts no avatar
//! body — the character plan has not landed); the exception section (the
//! pin's engine throws; Ferroan's worker refusal is not throwable from a
//! test); and the refused section — no legitimate ini refuses a single cast
//! deterministically, `RayCastSimulatorBudgetMs` answering values under its
//! 0.1 ms floor with the 5 ms default and the counters resetting each
//! heartbeat, so exhaustion would ride on host speed. That mapping rides
//! pinned paths instead: the boxes section's miss ray answers the same
//! `[0]` through the same handler arm — the refused cast's cleared hit list
//! and the miss's empty one are the same input to the answer loop — and
//! `ferroan-physics`' ray-budget recording replay pins the worker's refused
//! status to zero hits kept (docs/found/Q471.md).
//!
//! The rules beside the replay are the ones no recording can carry: the
//! gone owner's exception answer, the count refusal's empty list, the
//! nothing-to-hit filter and the short ray — all answering before the host
//! is dereferenced, as the pin's is.

use super::*;
use ferroan_scripting::{ListValue, RegionNote, SceneArgs, SessionId};

/// The pin the recording is of (REFERENCES.md, `OpenSim-Tranquillity`).
const CAST_RAY_PIN: &str = "7dbaf74dd6d4c520d31875b7e37a31fade29323a";

/// The longest the replay waits for the frame's say note.
const CAST_RAY_WAIT: Duration = Duration::from_secs(30);

/// The recorded part keys (CastRay.cs places every one; the replay places
/// the same UUIDs so a hit resolves to the same key text).
const CAST_HOST: u128 = 0x4710_0000_0001;
const CAST_TARGET_A: u128 = 0x4710_0000_0002;
const CAST_TARGET_B: u128 = 0x4710_0000_0003;
const CAST_PHYSICAL: u128 = 0x4710_0000_0004;
const CAST_SENSOR: u128 = 0x4710_0000_0005;
const CAST_PHANTOM: u128 = 0x4710_0000_0006;
const CAST_LINK_CHILD: u128 = 0x4710_0000_0012;
const CAST_TARGET_ROOT: u128 = 0x4710_0000_0021;
const CAST_TARGET_CHILD: u128 = 0x4710_0000_0022;
/// A UUID no part carries: the gone owner's shape.
const CAST_GONE: u128 = 0x4710_0000_0099;

/// The replay's script items, one per replayed section.
const CAST_ITEM_BOXES: u128 = 0x4710_0000_0101;
const CAST_ITEM_LINKSET: u128 = 0x4710_0000_0102;

/// The calling script's session for the replay's synthetic calls. The
/// production bridge resolves `SceneCall.session` from the drive's installed
/// context (Q510), and the value being distinct from the nil default is the
/// point: the throttle's wiring test asserts its entry under this session, so
/// a handler that keyed the log on a constant rather than on `call.session`
/// fails the test instead of matching it by coincidence.
const CAST_SCRIPT_SESSION: u128 = 0x4710_0000_0103;

/// The part centres and the linkset offsets, as CastRay.cs's stand-in
/// scripts its boxes: the ray runs down through (128, 128) from z 52 to
/// z 20, and every box is a 2 m cube centred on that line. The host root
/// and the linkset's children ride the root's group position plus the
/// offset, the pin's `GroupPosition` read.
const CAST_HOST_AT: [f32; 3] = [128.0, 128.0, 45.0];
const CAST_A_AT: [f32; 3] = [128.0, 128.0, 40.0];
const CAST_B_AT: [f32; 3] = [128.0, 128.0, 35.0];
const CAST_P_AT: [f32; 3] = [128.0, 128.0, 30.0];
const CAST_V_AT: [f32; 3] = [128.0, 128.0, 48.0];
const CAST_W_AT: [f32; 3] = [128.0, 128.0, 42.5];
const CAST_TARGET_ROOT_AT: [f32; 3] = [128.0, 128.0, 40.0];
const CAST_CHILD_OFFSET: [f32; 3] = [0.0, 0.0, 2.5];
const CAST_TARGET_CHILD_OFFSET: [f32; 3] = [0.0, 0.0, -3.0];

/// `PrimFlags`' Physics, Phantom and the volume-detect column's JointLP2P
/// bit, as `stored_scene` reads them (the layer map the probe confirmed:
/// physical answers the physical bit, phantom and volume-detect the LSLPhantom
/// ask alone, the rest the nonphysical bit).
const FLAG_PHYSICS: u32 = 0x1;
const FLAG_PHANTOM: u32 = 0x400;
const FLAG_VOLUME_DETECT: u32 = 0x4000;

/// The ray the frames answer on: the recording's main ray, down 32 m.
const CAST_RAY_START: [f32; 3] = [128.0, 128.0, 52.0];
const CAST_RAY_END: [f32; 3] = [128.0, 128.0, 20.0];

/// The flat 20 m heightmap the committed test re-measures its terrain bits
/// on, and the one every section of the recording runs over.
fn cast_terrain() -> Heightmap {
    Heightmap::from_cells(256, 256, vec![20.0; 256 * 256])
}

/// The region's ini: Jolt, one physics step per frame tick — the pose the
/// recording's engine answered is the pose a stepped frame holds, with the
/// dynamics at zero gravity modifier.
fn cast_config() -> ferroan_config::Config {
    ferroan_config::Config::parse("[Startup]\nphysics = Jolt\n[Jolt]\nPhysicsStepRate = 0\n")
        .expect("the cast-ray config parses")
}

fn cast_frame(groups: Vec<ObjectGroup>) -> TerrainFrame {
    TerrainFrame::with_object_settings(
        Some(cast_terrain()),
        None,
        Arc::new(groups),
        None,
        crate::PhysicsScaleLimits::default(),
        true,
        true,
        String::new(),
        cast_config(),
    )
    .expect("the cast-ray frame opens")
}

/// One stored part: a blank part with the recording's uuid at the group
/// position, the uncut 2 m box's analytic shape (profile Square, path
/// Straight, no cuts, scale 2 — the recipe `analytic_shape` cooks to the
/// half-extent-1 box the stand-in's slab arithmetic answers), the group's
/// flags and gravity modifier, and one running LSL item when it names one.
fn cast_part(uuid: u128, at: [f32; 3], flags: u32, gravity: f32, item: Option<u128>) -> ObjectPart {
    let mut part = crate::xml::blank_part();
    part.uuid = Uuid::from_u128(uuid);
    part.group_position = at;
    part.flags = flags;
    part.gravity_modifier = gravity;
    part.shape.profile_curve = 1;
    part.shape.path_curve = 16;
    part.shape.path_scale_x = 100;
    part.shape.path_scale_y = 100;
    part.shape.scale = [2.0; 3];
    if let Some(item) = item {
        let mut row = crate::xml::blank_item(1);
        row.item_id = Uuid::from_u128(item);
        row.inv_type = INV_TYPE_LSL;
        row.running = true;
        part.items.push(row);
    }
    part
}

fn cast_group(parts: Vec<ObjectPart>) -> ObjectGroup {
    ObjectGroup {
        from_item_id: Uuid::nil(),
        rez_parameter: None,
        parts,
    }
}

/// The boxes section's scene: the host carrying the script, two static
/// boxes, the physical box and the physical+phantom box as dynamics at zero
/// gravity, and the volume-detect box as the sensor.
fn boxes_frame() -> TerrainFrame {
    cast_frame(vec![
        cast_group(vec![cast_part(
            CAST_HOST,
            CAST_HOST_AT,
            0,
            1.0,
            Some(CAST_ITEM_BOXES),
        )]),
        cast_group(vec![cast_part(CAST_TARGET_A, CAST_A_AT, 0, 1.0, None)]),
        cast_group(vec![cast_part(CAST_TARGET_B, CAST_B_AT, 0, 1.0, None)]),
        cast_group(vec![cast_part(
            CAST_PHYSICAL,
            CAST_P_AT,
            FLAG_PHYSICS,
            0.0,
            None,
        )]),
        cast_group(vec![cast_part(
            CAST_SENSOR,
            CAST_V_AT,
            FLAG_VOLUME_DETECT,
            1.0,
            None,
        )]),
        cast_group(vec![cast_part(
            CAST_PHANTOM,
            CAST_W_AT,
            FLAG_PHYSICS | FLAG_PHANTOM,
            0.0,
            None,
        )]),
    ])
}

/// The linkset section's scene: the two-prim host over the two-prim target,
/// the host's child first on the ray's way (z 47.5), its root at z 45, the
/// target's root at z 40 and its child at z 37.
fn linkset_frame() -> TerrainFrame {
    let mut host_root = cast_part(CAST_HOST, CAST_HOST_AT, 0, 1.0, Some(CAST_ITEM_LINKSET));
    host_root.link_num = 1;
    let mut host_child = cast_part(CAST_LINK_CHILD, CAST_HOST_AT, 0, 1.0, None);
    host_child.link_num = 2;
    host_child.group_position = CAST_HOST_AT;
    host_child.offset = CAST_CHILD_OFFSET;
    let mut target_root = cast_part(CAST_TARGET_ROOT, CAST_TARGET_ROOT_AT, 0, 1.0, None);
    target_root.link_num = 1;
    let mut target_child = cast_part(CAST_TARGET_CHILD, CAST_TARGET_ROOT_AT, 0, 1.0, None);
    target_child.link_num = 2;
    target_child.group_position = CAST_TARGET_ROOT_AT;
    target_child.offset = CAST_TARGET_CHILD_OFFSET;
    cast_frame(vec![
        cast_group(vec![host_root, host_child]),
        cast_group(vec![target_root, target_child]),
    ])
}

// ── The recording ────────────────────────────────────────────────────────────

/// One recorded section: its name, the engine's own cast account, its said
/// bytes in case order, the boxes section's zero-count shout, and the queue
/// the run left.
struct CastSection {
    name: String,
    casts: Vec<String>,
    says: Vec<Vec<u8>>,
    shouts: Vec<Vec<u8>>,
    queue: Option<usize>,
}

/// The recording and its input files, every tie checked: the digest over the
/// recording, the pin, the engine, the script hash per section against that
/// section's own LSL, the shape — five sections in the order the oracle runs
/// them, one said line per case, the boxes section's single shout, the cast
/// account's shape, and an empty queue.
struct CastRecording {
    sections: Vec<CastSection>,
}

impl CastRecording {
    fn section(&self, name: &str) -> &CastSection {
        self.sections
            .iter()
            .find(|section| section.name == name)
            .unwrap_or_else(|| panic!("the recording holds no {name} section"))
    }
}

/// The section's own script and case list, as the tool writes them.
fn cast_section_inputs(name: &str) -> (&'static str, &'static str) {
    match name {
        "boxes" => (
            include_str!("../../../../../fixtures/script-oracle/cast-ray-boxes.lsl"),
            include_str!("../../../../../fixtures/script-oracle/cast-ray-boxes-cases.txt"),
        ),
        "linkset" => (
            include_str!("../../../../../fixtures/script-oracle/cast-ray-linkset.lsl"),
            include_str!("../../../../../fixtures/script-oracle/cast-ray-linkset-cases.txt"),
        ),
        "refused" => (
            include_str!("../../../../../fixtures/script-oracle/cast-ray-refused.lsl"),
            include_str!("../../../../../fixtures/script-oracle/cast-ray-refused-cases.txt"),
        ),
        "agents" => (
            include_str!("../../../../../fixtures/script-oracle/cast-ray-agents.lsl"),
            include_str!("../../../../../fixtures/script-oracle/cast-ray-agents-cases.txt"),
        ),
        "exception" => (
            include_str!("../../../../../fixtures/script-oracle/cast-ray-exception.lsl"),
            include_str!("../../../../../fixtures/script-oracle/cast-ray-exception-cases.txt"),
        ),
        other => panic!("the recording holds an unknown section {other}"),
    }
}

fn cast_cases(text: &str) -> Vec<(String, String)> {
    text.lines()
        .map(|line| {
            let (name, expr) = line
                .split_once('\t')
                .unwrap_or_else(|| panic!("a case line has no tab: {line}"));
            (name.to_owned(), expr.to_owned())
        })
        .collect()
}

fn cast_recording() -> CastRecording {
    let text = include_str!("../../../../../fixtures/script-oracle/cast-ray.txt");
    let digest = include_str!("../../../../../fixtures/script-oracle/cast-ray.sha256");
    assert_eq!(
        cast_sha256(text.as_bytes()),
        digest.trim(),
        "the digest does not cover the recording"
    );

    let mut sections: Vec<CastSection> = Vec::new();
    for line in text.lines() {
        let mut words = line.split(' ');
        match words.next() {
            Some("pin") => {
                assert_eq!(
                    words.next(),
                    Some(CAST_RAY_PIN),
                    "cast-ray.txt is not the recording at the pin"
                );
                assert!(words.next().is_none(), "a pin line has extra words");
            }
            Some("section") => {
                let name = words
                    .next()
                    .unwrap_or_else(|| panic!("a section line has no name"));
                assert!(words.next().is_none(), "a section line has extra words");
                sections.push(CastSection {
                    name: name.to_owned(),
                    casts: Vec::new(),
                    says: Vec::new(),
                    shouts: Vec::new(),
                    queue: None,
                });
            }
            Some("engine") => {
                assert_eq!(
                    words.next(),
                    Some("InWorldz.Phlox"),
                    "cast-ray.txt was not recorded on the pinned Phlox engine"
                );
                assert!(words.next().is_none(), "an engine line has extra words");
            }
            Some("script") => {
                let hash = words
                    .next()
                    .unwrap_or_else(|| panic!("a script line has no hash"));
                let section = sections.last().expect("a script line before any section");
                let (script, _) = cast_section_inputs(&section.name);
                assert_eq!(
                    hash,
                    cast_sha256(script.as_bytes()),
                    "the {} section is not the recording of its own script",
                    section.name
                );
                assert!(words.next().is_none(), "a script line has extra words");
            }
            Some("cast") => {
                let account: Vec<&str> = words.collect();
                assert_eq!(
                    account.first().copied(),
                    Some("asked"),
                    "a cast line: {line}"
                );
                let asked: i32 = account
                    .get(1)
                    .expect("a cast line has no asked count")
                    .parse()
                    .expect("the asked count is a number");
                assert!(asked > 0, "the engine was asked for {asked} hits");
                match account.get(2).copied() {
                    Some("answered") => {
                        let answered: usize = account
                            .get(3)
                            .expect("an answered cast line has no count")
                            .parse()
                            .expect("the answered count is a number");
                        assert!(answered as i32 <= asked, "more hits than asked: {line}");
                        assert!(account.get(4).is_none(), "a cast line has extra words");
                    }
                    Some("threw") => {
                        assert!(account.get(3).is_none(), "a cast line has extra words")
                    }
                    _ => panic!("a cast line ends neither answered nor threw: {line}"),
                }
                sections
                    .last_mut()
                    .expect("a cast line before any section")
                    .casts
                    .push(account.join(" "));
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
                sections
                    .last_mut()
                    .expect("a said line before any section")
                    .says
                    .push(bytes);
            }
            Some("shout") => {
                let bytes = hex_decode(words.next().expect("a shout line has no hex"));
                assert!(words.next().is_none(), "a shout line has extra words");
                sections
                    .last_mut()
                    .expect("a shout line before any section")
                    .shouts
                    .push(bytes);
            }
            Some("queue") => {
                let count: usize = words
                    .next()
                    .expect("a queue line has no count")
                    .parse()
                    .expect("the queue count is a number");
                assert!(words.next().is_none(), "a queue line has extra words");
                sections
                    .last_mut()
                    .expect("a queue line before any section")
                    .queue = Some(count);
            }
            _ => panic!("unknown line in cast-ray.txt: {line}"),
        }
    }

    let names: Vec<&str> = sections.iter().map(|s| s.name.as_str()).collect();
    assert_eq!(
        names,
        ["boxes", "linkset", "refused", "agents", "exception"],
        "the recording's sections are not the five the oracle runs"
    );
    for section in &sections {
        let (_, cases_text) = cast_section_inputs(&section.name);
        let cases = cast_cases(cases_text);
        assert!(!cases.is_empty(), "the {} case list is empty", section.name);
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
        // The cast account's shape per section: the boxes section's 22 cases
        // less the short ray and the zero count, which answer before the
        // engine is asked; the refused section's every cast answered nothing;
        // the exception section's every cast threw.
        let expected_casts = match section.name.as_str() {
            "boxes" => cases.len() - 2,
            "refused" => cases.len(),
            _ => cases.len(),
        };
        assert_eq!(
            section.casts.len(),
            expected_casts,
            "the {} section's engine saw {} casts, expected {expected_casts}",
            section.name,
            section.casts.len()
        );
        match section.name.as_str() {
            "refused" => assert!(
                section
                    .casts
                    .iter()
                    .all(|cast| cast.ends_with("answered 0")),
                "the refused section's engine answered hits: {:?}",
                section.casts
            ),
            "exception" => assert!(
                section.casts.iter().all(|cast| cast.ends_with("threw")),
                "the exception section's engine did not throw: {:?}",
                section.casts
            ),
            _ => {}
        }
    }
    // The boxes section's zero count also shouts on DEBUG_CHANNEL, and no
    // other section does.
    assert_eq!(
        sections[0].shouts.len(),
        1,
        "the boxes section's refusal shout is missing"
    );
    for section in &sections[1..] {
        assert!(
            section.shouts.is_empty(),
            "the {} section shouted {} lines",
            section.name,
            section.shouts.len()
        );
    }
    CastRecording { sections }
}

// ── The run ──────────────────────────────────────────────────────────────────

/// The region start of one stored item through the frame: the answer's says
/// and the sink's notes, as [`super::ground_replay`]'s runner is — the
/// frame's `StartRegionScript` handler, the script thread's region-start
/// command with the part's owner as the scene context, and the scene calls
/// answered here, on the frame thread, in frame order (D39).
fn start_cast_script(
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
    let notes = match rx.recv_timeout(CAST_RAY_WAIT) {
        Ok(RegionNote::Says(says)) => says,
        Ok(other) => panic!("the sink got {other:?}"),
        Err(error) => panic!("no say note arrived: {error}"),
    };
    (says, notes)
}

/// One scene call on the frame's request channel — the bridge's own shape
/// (`FrameBridge::deliver`) — and the answer the frame's loop gave.
fn scene_call_answer(frame: &TerrainFrame, call: SceneCall) -> SceneAnswer {
    let (tx, rx) = mpsc::channel();
    frame
        .request(Request::ScriptScene { call, reply: tx })
        .expect("the frame is running");
    rx.recv_timeout(CAST_RAY_WAIT)
        .expect("the frame did not answer")
}

/// The main ray with the given options list.
fn cast_call(owner: SceneOwner, options: Vec<ListValue>) -> SceneCall {
    SceneCall {
        func: SCENE_CAST_RAY,
        session: SessionId::Item(Uuid::from_u128(CAST_SCRIPT_SESSION)),
        owner,
        item: None,
        args: SceneArgs {
            vectors: vec![CAST_RAY_START, CAST_RAY_END],
            lists: vec![options],
            ..SceneArgs::default()
        },
    }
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

/// An all-integer answer list against the expected values: the error and
/// empty-count answers carry nothing but integers.
fn assert_int_list(answer: &SceneAnswer, want: &[i32]) {
    let SceneAnswer::Value(SceneValue::List(got)) = answer else {
        panic!("the answer is not a list: {answer:?}");
    };
    let ints: Vec<i32> = got
        .iter()
        .map(|value| match value {
            ListValue::Int(int) => *int,
            other => panic!("the answer list holds a non-integer element: {other:?}"),
        })
        .collect();
    assert_eq!(ints, want, "the answer list differs from the pin's");
}

// ── The replays ──────────────────────────────────────────────────────────────

/// The boxes section: the full scene and the full option walk — 22 cases.
#[test]
fn the_boxes_section_matches_the_phlox_recording() {
    let recording = cast_recording();
    let section = recording.section("boxes");
    let (script, cases_text) = cast_section_inputs("boxes");
    let cases = cast_cases(cases_text);
    let frame = boxes_frame();
    let (says, notes) =
        start_cast_script(&frame, Uuid::from_u128(CAST_HOST), CAST_ITEM_BOXES, script);
    assert_says("boxes", &cases, &says, &section.says);
    assert_says("boxes sink", &cases, &notes, &section.says);
}

/// The linkset section: the two-prim host's own prims take their places in
/// the asked count and both skips leave the linkset out — 6 cases.
#[test]
fn the_linkset_section_matches_the_phlox_recording() {
    let recording = cast_recording();
    let section = recording.section("linkset");
    let (script, cases_text) = cast_section_inputs("linkset");
    let cases = cast_cases(cases_text);
    let frame = linkset_frame();
    let (says, notes) = start_cast_script(
        &frame,
        Uuid::from_u128(CAST_HOST),
        CAST_ITEM_LINKSET,
        script,
    );
    assert_says("linkset", &cases, &says, &section.says);
    assert_says("linkset sink", &cases, &notes, &section.says);
}

// ── The rules beside the replay ──────────────────────────────────────────────

/// The pin's null host: the body reads `m_host.ParentGroup` for `ownPrims`
/// after the pre-engine answers (LSLSystemAPI.cs 17651), the gone part
/// throws there, and the catch answers RCERR_CAST_TIME_EXCEEDED. Both owner
/// shapes resolve to no part when the UUID or the local id names no live
/// part, and both are the null host. No recording can carry it: a part
/// derezzed before its script rezzes never runs the script.
#[test]
fn a_gone_owner_answers_the_pins_exception() {
    let frame = boxes_frame();
    let gone = Uuid::from_u128(CAST_GONE);

    let answer = scene_call_answer(
        &frame,
        cast_call(
            SceneOwner::Part(gone),
            vec![ListValue::Int(3), ListValue::Int(1)],
        ),
    );
    assert_int_list(&answer, &[-3]);

    let answer = scene_call_answer(
        &frame,
        cast_call(
            SceneOwner::Local(4242),
            vec![ListValue::Int(3), ListValue::Int(1)],
        ),
    );
    assert_int_list(&answer, &[-3]);
}

/// The answers that run before the host is dereferenced, in the pin's order:
/// the short ray's [0] (17586-17593), the count refusal's empty list after
/// its DEBUG_CHANNEL shout (17612-17619, the shout having no bridge
/// counterpart — docs/found/Q471.md), and the nothing-to-hit filter's [0]
/// (17639-17645). The last rides the gone owner too: a filter with nothing
/// but BackFaceCull answers [0] without ever reaching the `m_host` read the
/// gone owner would throw at.
#[test]
fn the_answers_before_the_host_need_no_live_part() {
    let frame = boxes_frame();
    let host = Uuid::from_u128(CAST_HOST);
    let gone = Uuid::from_u128(CAST_GONE);

    // The short ray: 0.0005 m squared is under the pin's 1e-6 bound.
    let short = SceneCall {
        func: SCENE_CAST_RAY,
        session: SessionId::Item(Uuid::from_u128(CAST_SCRIPT_SESSION)),
        owner: SceneOwner::Part(host),
        item: None,
        args: SceneArgs {
            vectors: vec![[128.0, 128.0, 52.0], [128.0, 128.0, 52.0005]],
            lists: vec![vec![]],
            ..SceneArgs::default()
        },
    };
    let answer = scene_call_answer(&frame, short);
    assert_int_list(&answer, &[0]);

    // The zero count: the empty list, no shout from the bridge.
    let answer = scene_call_answer(
        &frame,
        cast_call(
            SceneOwner::Part(host),
            vec![ListValue::Int(3), ListValue::Int(0)],
        ),
    );
    assert_int_list(&answer, &[]);

    // Nothing to hit: all four types rejected, the filter holds BackFaceCull
    // alone, and the cast answers [0] without asking the engine.
    let answer = scene_call_answer(
        &frame,
        cast_call(
            SceneOwner::Part(host),
            vec![ListValue::Int(0), ListValue::Int(1 | 2 | 4 | 8)],
        ),
    );
    assert_int_list(&answer, &[0]);

    // The nothing-to-hit answer precedes the host read: the gone owner gets
    // the filter's [0], not the exception's [-3].
    let answer = scene_call_answer(
        &frame,
        cast_call(
            SceneOwner::Part(gone),
            vec![ListValue::Int(0), ListValue::Int(1 | 2 | 4 | 8)],
        ),
    );
    assert_int_list(&answer, &[0]);
}

#[test]
fn the_refused_cast_log_is_throttled_per_script() {
    // The pin's CountRefusedCastRay (17743-17764): one refused-cast line per
    // script per 60 s, the first refusal writing at once and each later line
    // carrying the refusals since the line before, because a script casting
    // in a tight loop can be refused thousands of times a second. The
    // recording cannot show the throttle — the log is not a script-visible
    // answer — so the rule is pinned here on the frame's own counters.
    let scene = object_scene(vec![], crate::culling::settings(true, true, 5000.0, 32.0));
    let session = SessionId::Item(Uuid::from_u128(CAST_HOST));
    let other = SessionId::Item(Uuid::from_u128(CAST_TARGET_CHILD));
    assert_eq!(
        scene.log_cast_refused(session, "first".to_string()),
        Some(1)
    );
    assert_eq!(scene.log_cast_refused(session, "second".to_string()), None);
    assert_eq!(scene.log_cast_refused(session, "third".to_string()), None);
    // Another script's refusal is not this script's window.
    assert_eq!(scene.log_cast_refused(other, "first".to_string()), Some(1));
    // Open this script's window by hand — the pin's window rides its engine
    // clock and no test waits a minute — and the next line carries the
    // refusals since the line before, with the count reset after it.
    {
        let mut logs = scene
            .cast_refused_logs
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let entry = logs.get_mut(&session).expect("the entry exists");
        entry.due_on = Instant::now() - Duration::from_secs(1);
    }
    assert_eq!(
        scene.log_cast_refused(session, "fourth".to_string()),
        Some(3)
    );
    assert_eq!(scene.log_cast_refused(session, "fifth".to_string()), None);
}

#[test]
fn the_throttle_state_map_is_bounded_and_a_clear_is_reported() {
    // The bound the map owes (`script.cast-refused-logs`): the pin's counters
    // die with their script's API object and the frame's map has no such
    // owner, so past the bound the state clears rather than grow with
    // retired sessions — the clear reports the bound once, and no answer
    // changes, the throttle bounding the log and never the cast.
    let scene = object_scene(vec![], crate::culling::settings(true, true, 5000.0, 32.0));
    let limit = u128::try_from(CAST_REFUSED_LOGS).expect("the bound fits a u128");
    let before = refuse_count(&ferroan_diag::metrics(), SCRIPT_CAST_REFUSED_LOGS);
    for id in 1..=limit {
        let session = SessionId::Item(Uuid::from_u128(id));
        assert_eq!(scene.log_cast_refused(session, "fill".to_string()), Some(1));
    }
    // The bound's own session clears the state: the map holds its entry
    // alone, the report counts the hit once, and a cleared script's next
    // refusal writes at once, as the pin's first refusal does.
    let spill = SessionId::Item(Uuid::from_u128(limit + 1));
    assert_eq!(scene.log_cast_refused(spill, "spill".to_string()), Some(1));
    let after = refuse_count(&ferroan_diag::metrics(), SCRIPT_CAST_REFUSED_LOGS);
    assert_eq!(after, before + 1, "the clear reports the bound once");
    let logs = scene
        .cast_refused_logs
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    assert_eq!(logs.len(), 1, "the clear left the spilling session alone");
    drop(logs);
    let first = SessionId::Item(Uuid::from_u128(1));
    assert_eq!(scene.log_cast_refused(first, "again".to_string()), Some(1));
}

#[test]
fn the_handler_routes_its_refusals_through_the_throttle() {
    // The wiring, not just the rule: two refused casts through the real
    // path — the gone owner's -3 twice — leave the throttle's state behind
    // under the call's own session, the second refusal counted into the shut
    // window rather than written. A handler that logged every refusal would
    // leave the map empty, a handler that keyed the log on a constant rather
    // than on `call.session` would leave it under another key, and the
    // recording cannot show a throttle the log never answers to.
    let frame = boxes_frame();
    let gone = Uuid::from_u128(CAST_GONE);
    for _ in 0..2 {
        let answer = scene_call_answer(
            &frame,
            cast_call(
                SceneOwner::Part(gone),
                vec![ListValue::Int(3), ListValue::Int(1)],
            ),
        );
        assert_int_list(&answer, &[-3]);
    }
    let (written, since_line) = frame
        .cast_refused_state(SessionId::Item(Uuid::from_u128(CAST_SCRIPT_SESSION)))
        .expect("the refusals entered the throttle's map under the call's own session");
    assert!(written, "the first refusal wrote its line");
    assert_eq!(since_line, 1, "the second was counted into the shut window");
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

fn cast_sha256(bytes: &[u8]) -> String {
    use sha2::{Digest, Sha256};
    Sha256::digest(bytes)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}
