// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT

//! Q457's ground and water recording against the pin:
//! `fixtures/script-oracle/ground.txt`, written by `tools/script-oracle` from
//! a real Phlox engine on the Tranquillity pin, replayed here on the Ferroan
//! frame through the region-start path — the entry the production region
//! start runs and the entry the bridge's part owner serves (D39: the frame
//! owns the scene state, and the script thread blocks for the answer while
//! this frame thread answers its own request loop).
//!
//! The recording holds two sections, one per terrain state: the filled
//! heightmap with the non-default water and the prim on the slope, and the
//! flat heightmap with the other water and the other prim. Every case's
//! answer is the pin's exact text (the script's own F and V functions:
//! sign, 24-bit significand, power of two, and the signed zeros the pin's
//! division and the contour's negation make), said with `llSay` on channel
//! 0, so an answer one ulp off, a clamp taken to a different bound, a
//! triangle chosen on the wrong side of the diagonal, a water height that
//! read the default or the ground, or a position that read the wrong part
//! all fail the compare byte for byte.
//!
//! The rules the recording cannot carry are tested beside the replay: the
//! gone part's null-host answers, the frame without terrain's null-world
//! answers, and the linkset child — whose own position the handlers must
//! read — replayed against the terrain section's recorded text with the
//! root placed where the root's own answers would differ. The child test
//! that splits the pin's two positions (`AbsolutePosition` for `llGround`,
//! `GetWorldPosition` for the slope family) anchors both halves to the
//! recording's own text: the ground answer must be the recorded center
//! value, and the slope answer must not be.
//!
//! `ground.lsl` is the script the recording is of and `ground-cases.txt`
//! the name and expression of every case, from the tool's one case list;
//! the recording's own `script` line ties the two to the said lines, and
//! `ground.sha256` covers the recording.

use super::*;
use ferroan_scripting::{RegionNote, SceneArgs};

/// The pin the recording is of (REFERENCES.md, `OpenSim-Tranquillity`).
const GROUND_PIN: &str = "7dbaf74dd6d4c520d31875b7e37a31fade29323a";

/// The longest the replay waits for the frame's say note. The start answer
/// itself is the region start's own wait; the note rides the same channel.
const GROUND_WAIT: Duration = Duration::from_secs(30);

/// The recorded part ids and item ids of the replay, distinct per section
/// and role.
const GROUND_TERRAIN_UUID: u128 = 0x4570_0001;
const GROUND_FLAT_UUID: u128 = 0x4570_0002;
const GROUND_CHILD_UUID: u128 = 0x4570_0003;
const GROUND_SPLIT_UUID: u128 = 0x4570_0004;
const GROUND_GONE_UUID: u128 = 0x4570_0009;
const GROUND_ITEM_TERRAIN: u128 = 0x4570_0011;
const GROUND_ITEM_FLAT: u128 = 0x4570_0012;
const GROUND_ITEM_CHILD: u128 = 0x4570_0013;
const GROUND_ITEM_SPLIT: u128 = 0x4570_0014;

/// The terrain section's prim position and water height, as the oracle sets
/// them (Ground.cs). The compare against the recording fails if the two
/// drift.
const GROUND_PRIM_AT: [f32; 3] = [100.25, 100.75, 20.0];
const GROUND_WATER: f32 = 30.0;

/// The flat section's prim position and water height.
const GROUND_FLAT_PRIM_AT: [f32; 3] = [200.5, 30.25, 20.0];
const GROUND_FLAT_WATER: f32 = 45.5;

/// The linkset tests' root position: where the root's own answers differ
/// from the child's, so a handler that read the root fails.
const GROUND_ROOT_AT: [f32; 3] = [50.0, 50.0, 0.0];

/// The replay child's placement: its own group position with the root's,
/// and the offset that lands its absolute position — and, for a root
/// turned by the identity, its world position — on the recorded prim's
/// (100.25, 100.75), so every recorded answer is the child's answer.
const GROUND_CHILD_AT: [f32; 3] = [50.0, 50.0, 0.0];
const GROUND_CHILD_OFFSET: [f32; 3] = [50.25, 50.75, 0.0];

/// The split child's placement: the pin's two positions apart. Its own
/// group position (52, 52) with the offset (48.25, 48.75) puts its
/// `AbsolutePosition` — which `llGround` reads — on the recorded prim's
/// (100.25, 100.75), and its `GetWorldPosition` — which `GroundPoint`
/// reads for the slope family — on (98.25, 98.75), a different cell.
const GROUND_SPLIT_CHILD_AT: [f32; 3] = [52.0, 52.0, 0.0];
const GROUND_SPLIT_OFFSET: [f32; 3] = [48.25, 48.75, 0.0];

/// The filled terrain's cell height, as the oracle fills it (Ground.cs
/// `TerrainHeight`): every term an exact multiple of 1/16 below 2^8, so
/// every cell is the same float on both sides, and the modulo term keeps
/// no two neighbouring corners equal.
fn terrain_cell(x: i32, y: i32) -> f32 {
    0.5 * x as f32 + 0.25 * y as f32 + 0.0625 * ((x * x + y * y) % 16) as f32
}

/// The 256×256 filled heightmap the terrain section and the linkset tests
/// run over, Y outer as the stored scene holds it.
fn terrain_map() -> Heightmap {
    let mut cells = Vec::with_capacity(256 * 256);
    for y in 0..256i32 {
        for x in 0..256i32 {
            cells.push(terrain_cell(x, y));
        }
    }
    Heightmap::from_cells(256, 256, cells)
}

/// The flat heightmap: the pin's `FlatGroundHasNoSlopeAnUpNormalAndNoContour`
/// state, 21.0 everywhere — the default height, so a handler that answered
/// the default for every case would say the right ground lines and the
/// wrong slope lines.
fn flat_map() -> Heightmap {
    Heightmap::from_cells(256, 256, vec![21.0; 256 * 256])
}

/// The section the parse is filling: every line but `pin` belongs to the
/// section above it, and a line before any section fails the test.
fn current_section(sections: &mut [GroundSection]) -> &mut GroundSection {
    sections
        .last_mut()
        .expect("a ground.txt line before any section")
}

/// One recorded section: its name, its said bytes in case order, and the
/// queue the run left.
struct GroundSection {
    name: String,
    says: Vec<Vec<u8>>,
    queue: Option<usize>,
}

/// The recording and its input files, every tie checked: the digest over
/// the recording, the pin, the engine, the script hash per section, and the
/// shape — two sections in the order the oracle runs them, one said line
/// per case per section, and an empty queue.
struct GroundRecording {
    script: &'static str,
    cases: Vec<(String, String)>,
    sections: Vec<GroundSection>,
}

impl GroundRecording {
    fn section(&self, name: &str) -> &GroundSection {
        self.sections
            .iter()
            .find(|section| section.name == name)
            .unwrap_or_else(|| panic!("the recording holds no {name} section"))
    }
}

fn ground_recording() -> GroundRecording {
    let text = include_str!("../../../../../fixtures/script-oracle/ground.txt");
    let digest = include_str!("../../../../../fixtures/script-oracle/ground.sha256");
    assert_eq!(
        ground_sha256(text.as_bytes()),
        digest.trim(),
        "the digest does not cover the recording"
    );
    let script = include_str!("../../../../../fixtures/script-oracle/ground.lsl");
    let script_hash = ground_sha256(script.as_bytes());
    let cases_text = include_str!("../../../../../fixtures/script-oracle/ground-cases.txt");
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

    let mut sections: Vec<GroundSection> = Vec::new();
    for line in text.lines() {
        let mut words = line.split(' ');
        match words.next() {
            Some("pin") => {
                assert_eq!(
                    words.next(),
                    Some(GROUND_PIN),
                    "ground.txt is not the recording at the pin"
                );
                assert!(words.next().is_none(), "a pin line has extra words");
            }
            Some("section") => {
                let name = words
                    .next()
                    .unwrap_or_else(|| panic!("a section line has no name"));
                assert!(words.next().is_none(), "a section line has extra words");
                sections.push(GroundSection {
                    name: name.to_owned(),
                    says: Vec::new(),
                    queue: None,
                });
            }
            Some("engine") => {
                assert_eq!(
                    words.next(),
                    Some("InWorldz.Phlox"),
                    "ground.txt was not recorded on the pinned Phlox engine"
                );
                assert!(words.next().is_none(), "an engine line has extra words");
            }
            Some("script") => {
                let hash = words
                    .next()
                    .unwrap_or_else(|| panic!("a script line has no hash"));
                assert_eq!(
                    hash, script_hash,
                    "a ground.txt section is not the recording of ground.lsl"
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
            Some("queue") => {
                let count: usize = words
                    .next()
                    .expect("a queue line has no count")
                    .parse()
                    .expect("the queue count is a number");
                assert!(words.next().is_none(), "a queue line has extra words");
                current_section(&mut sections).queue = Some(count);
            }
            _ => panic!("unknown line in ground.txt: {line}"),
        }
    }

    assert_eq!(
        sections.len(),
        2,
        "the recording holds {} sections",
        sections.len()
    );
    let names: Vec<&str> = sections.iter().map(|s| s.name.as_str()).collect();
    assert_eq!(
        names,
        ["terrain", "flat"],
        "the recording's sections are not the two terrain states"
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
    GroundRecording {
        script,
        cases,
        sections,
    }
}

/// One stored part for the replay: a blank part with the given uuid at the
/// given group position, holding one running LSL item when it names one.
fn ground_part(uuid: Uuid, at: [f32; 3], item: Option<u128>) -> ObjectPart {
    let mut part = crate::xml::blank_part();
    part.uuid = uuid;
    part.group_position = at;
    if let Some(item) = item {
        let mut row = crate::xml::blank_item(1);
        row.item_id = Uuid::from_u128(item);
        row.inv_type = INV_TYPE_LSL;
        row.running = true;
        part.items.push(row);
    }
    part
}

/// A frame holding one group with the given parts over the given terrain,
/// with the given water height already set: the setting the region loaded,
/// which [`TerrainFrame::set_water_height`] posts and the frame answers
/// before the test starts any script.
fn ground_frame(
    map: Option<Heightmap>,
    parts: Vec<ObjectPart>,
    water: Option<f32>,
) -> TerrainFrame {
    let frame = TerrainFrame::with_objects(
        map,
        Arc::new(vec![ObjectGroup {
            from_item_id: Uuid::nil(),
            rez_parameter: None,
            parts,
        }]),
        None,
    )
    .unwrap();
    if let Some(water) = water {
        frame
            .set_water_height(water)
            .unwrap()
            .blocking_wait()
            .unwrap();
    }
    frame
}

/// The region start of one stored item through the frame: the answer's says
/// and the sink's notes. The start is the production path's — the frame's
/// `StartRegionScript` handler, the script thread's region-start command with
/// the part's owner as the scene context, and the scene calls answered here,
/// on the frame thread, in frame order (D39).
fn start_ground_script(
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
    let notes = match rx.recv_timeout(GROUND_WAIT) {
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
    rx.recv_timeout(GROUND_WAIT)
        .expect("the frame did not answer")
}

/// The one-vector args every ground call carries: the offset shape the
/// bindings send.
fn ground_args(vector: [f32; 3]) -> SceneArgs {
    SceneArgs {
        vectors: vec![vector],
        ..SceneArgs::default()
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

/// The float answer's bits against the expected value: `==` on floats
/// cannot tell a negative zero from a positive one, and the pin's answers
/// carry both.
fn assert_float_bits(answer: &SceneAnswer, want: f32) {
    let SceneAnswer::Value(SceneValue::Float(got)) = answer else {
        panic!("the answer is not a float: {answer:?}");
    };
    assert_eq!(
        got.to_bits(),
        want.to_bits(),
        "the float's bits differ from the pin's"
    );
}

/// The vector answer's bits against the expected components, every one of
/// the three — the contour's negated zero included.
fn assert_vector_bits(answer: &SceneAnswer, want: [f32; 3]) {
    let SceneAnswer::Value(SceneValue::Vector(got)) = answer else {
        panic!("the answer is not a vector: {answer:?}");
    };
    for (index, (component, expected)) in got.iter().zip(want).enumerate() {
        assert_eq!(
            component.to_bits(),
            expected.to_bits(),
            "component {index} differs from the pin's"
        );
    }
}

/// One recorded said line's text past its case name: the F or V text the
/// pin's script said for that case, in the recording's own bytes.
fn recorded_text(recording: &GroundRecording, section: &str, case: &str) -> String {
    let section = recording.section(section);
    let index = recording
        .cases
        .iter()
        .position(|(name, _)| name == case)
        .unwrap_or_else(|| panic!("the case list has no {case}"));
    let message = String::from_utf8(section.says[index].clone())
        .unwrap_or_else(|_| panic!("a recorded say is not UTF-8"));
    message
        .strip_prefix(&format!("{case} "))
        .unwrap_or_else(|| {
            panic!("the recorded {case} line does not start with its name: {message}")
        })
        .to_owned()
}

/// The F text decoded: the pin's spelling of a float is its sign, its
/// 24-bit significand and its power of two (`+9912576p-17` is 75.625), and
/// the value is the significand times two to the exponent — exact in the
/// f64 the decode runs in, and exact in f32 because the significand holds
/// 24 bits.
fn decode_f(text: &str) -> f32 {
    let (significand, exponent) = text
        .split_once('p')
        .unwrap_or_else(|| panic!("an F text has no exponent: {text}"));
    let significand: f64 = significand
        .parse()
        .unwrap_or_else(|error| panic!("the significand is not a number: {text}: {error}"));
    let exponent: i32 = exponent
        .parse()
        .unwrap_or_else(|error| panic!("the exponent is not a number: {text}: {error}"));
    (significand * 2f64.powi(exponent)) as f32
}

/// The V text decoded: `<F,F,F>`, every component an F text.
fn decode_v(text: &str) -> [f32; 3] {
    let inner = text
        .strip_prefix('<')
        .and_then(|rest| rest.strip_suffix('>'))
        .unwrap_or_else(|| panic!("a V text is not bracketed: {text}"));
    let mut parts = inner.split(',');
    let mut vector = [0f32; 3];
    for (slot, part) in vector.iter_mut().zip(parts.by_ref()) {
        *slot = decode_f(part);
    }
    assert!(
        parts.next().is_none(),
        "a V text has extra components: {text}"
    );
    vector
}

/// The terrain section: the prim on the filled heightmap, the non-default
/// water, and all 24 cases — both interpolation branches, both triangle
/// selections and the strict diagonal boundary, the four edges and the two
/// far corners where `llGround`'s unclamped sample meets `GetHeight`'s edge
/// arms and the slope family's `GroundPoint` clamp reads the edge cell, the
/// derived vectors at the center and the zero-delta arm's signed zeros, and
/// the three water offsets that all answer the one height.
#[test]
fn the_terrain_section_matches_the_phlox_recording() {
    let recording = ground_recording();
    let section = recording.section("terrain");
    let uuid = Uuid::from_u128(GROUND_TERRAIN_UUID);
    let frame = ground_frame(
        Some(terrain_map()),
        vec![ground_part(uuid, GROUND_PRIM_AT, Some(GROUND_ITEM_TERRAIN))],
        Some(GROUND_WATER),
    );
    let (says, notes) = start_ground_script(&frame, uuid, GROUND_ITEM_TERRAIN, recording.script);
    assert_says("terrain", &recording.cases, &says, &section.says);
    assert_says("terrain sink", &recording.cases, &notes, &section.says);
}

/// The flat section: the same script on the 21.0 heightmap, the other water
/// and the other prim position. Every ground case answers +21, every slope
/// `<+0,+0,-0>`, every normal `<+0,+0,+1>` and every contour `<-0,+0,+0>` —
/// the signed zeros the pin's division and the contour's negation make,
/// which a distance compare cannot see and the exact text carries.
#[test]
fn the_flat_section_matches_the_phlox_recording() {
    let recording = ground_recording();
    let section = recording.section("flat");
    let uuid = Uuid::from_u128(GROUND_FLAT_UUID);
    let frame = ground_frame(
        Some(flat_map()),
        vec![ground_part(
            uuid,
            GROUND_FLAT_PRIM_AT,
            Some(GROUND_ITEM_FLAT),
        )],
        Some(GROUND_FLAT_WATER),
    );
    let (says, notes) = start_ground_script(&frame, uuid, GROUND_ITEM_FLAT, recording.script);
    assert_says("flat", &recording.cases, &says, &section.says);
    assert_says("flat sink", &recording.cases, &notes, &section.says);
}

/// The linkset child: the pin's `m_host` is the part itself, so the child
/// answers its own `AbsolutePosition` and `GetWorldPosition`, not the root's.
/// The child here carries the root's group position with the offset that
/// lands both on the recorded prim's (100.25, 100.75), so every recorded
/// terrain answer is the child's answer — and the root sits at (50, 50),
/// where the root's own answers differ (its `llGround(<0,0,0>)` is the
/// terrain's 38.0 at (50, 50), not the recorded 75.625), so a handler that
/// resolved the owner to the root, or to no part, fails here by name.
#[test]
fn a_linkset_child_answers_its_own_position() {
    let recording = ground_recording();
    let section = recording.section("terrain");
    let root_uuid = Uuid::from_u128(GROUND_TERRAIN_UUID);
    let child_uuid = Uuid::from_u128(GROUND_CHILD_UUID);
    let mut root = ground_part(root_uuid, GROUND_ROOT_AT, None);
    root.link_num = 1;
    let mut child = ground_part(child_uuid, GROUND_CHILD_AT, Some(GROUND_ITEM_CHILD));
    child.link_num = 2;
    child.offset = GROUND_CHILD_OFFSET;
    let frame = ground_frame(Some(terrain_map()), vec![root, child], Some(GROUND_WATER));
    let (says, notes) =
        start_ground_script(&frame, child_uuid, GROUND_ITEM_CHILD, recording.script);
    assert_says("child", &recording.cases, &says, &section.says);
    assert_says("child sink", &recording.cases, &notes, &section.says);
}

/// The pin's two positions for a child, split apart (Q457's second
/// asymmetry): `llGround` reads the part's `AbsolutePosition` — its own
/// group position plus the turned offset (`LSLSystemAPI.cs` 10130-10135) —
/// while `GroundPoint` reads `GetWorldPosition` — the root's group position
/// plus the same turned offset (10200-10207). The recording cannot carry
/// the split: the oracle places a solo prim, whose two positions are one.
///
/// The split child here has its own group position (52, 52) with the offset
/// (48.25, 48.75): its absolute position lands on the recorded prim's
/// (100.25, 100.75) and its world position on (98.25, 98.75), a different
/// cell. Both halves are anchored to the recording's own text: the ground
/// answer must be the recorded `ground_center` value (the pin's
/// `GetGroundHeight` at that point — which the terrain replay proves
/// Ferroan reproduces), and the slope answer must not be the recorded
/// `slope_center_nw` value (which is what reading the absolute position
/// would answer, cell (100, 100) instead of the world cell (98, 98)).
#[test]
fn a_child_off_from_its_root_keeps_the_pins_two_positions_apart() {
    let recording = ground_recording();
    let root_uuid = Uuid::from_u128(GROUND_TERRAIN_UUID);
    let child_uuid = Uuid::from_u128(GROUND_SPLIT_UUID);
    let mut root = ground_part(root_uuid, GROUND_ROOT_AT, None);
    root.link_num = 1;
    let mut child = ground_part(child_uuid, GROUND_SPLIT_CHILD_AT, Some(GROUND_ITEM_SPLIT));
    child.link_num = 2;
    child.offset = GROUND_SPLIT_OFFSET;
    let frame = ground_frame(Some(terrain_map()), vec![root, child], Some(GROUND_WATER));

    // The ground reads the child's own absolute position: the recorded
    // center value, bit for bit.
    let answer = scene_call_answer(
        &frame,
        SceneCall {
            func: SCENE_GROUND,
            owner: SceneOwner::Part(child_uuid),
            args: ground_args([0.0, 0.0, 0.0]),
        },
    );
    let recorded_ground = decode_f(&recorded_text(&recording, "terrain", "ground_center"));
    assert_float_bits(&answer, recorded_ground);

    // The slope reads the root-relative world position: a different cell,
    // so a different slope than the recorded center's. Reading the absolute
    // position would answer exactly the recorded slope and fail here.
    let answer = scene_call_answer(
        &frame,
        SceneCall {
            func: SCENE_GROUND_SLOPE,
            owner: SceneOwner::Part(child_uuid),
            args: ground_args([0.0, 0.0, 0.0]),
        },
    );
    let recorded_slope = decode_v(&recorded_text(&recording, "terrain", "slope_center_nw"));
    let SceneAnswer::Value(SceneValue::Vector(got)) = &answer else {
        panic!("the slope answer is not a vector: {answer:?}");
    };
    assert_ne!(
        *got, recorded_slope,
        "the slope read the child's absolute position: the pin's GroundPoint reads the world position"
    );
}

/// The pin's null-host rule (D181) that no recording can carry: a scene
/// call whose part is gone — the owner names no live part, in either owner
/// shape — answers what the pin's null host answers for each of the five
/// functions (`LSLSystemAPI.cs` 10130-10135, 10175-10197, 10253-10256):
/// `llGround` the 0, the slope family the zero it delegates over — so the
/// normal `<0, 0, 1>` and the contour `<-0, 0, 0>` — and `llWater` the
/// water height, because its body checks no host at all. The harness cannot
/// drive it from a recording: a part derezzed before its script rezzes
/// never runs the script, and one derezzed mid-start stops the session
/// instead of answering the call.
#[test]
fn a_gone_part_answers_the_pins_null_host() {
    let live = Uuid::from_u128(GROUND_TERRAIN_UUID);
    let gone = Uuid::from_u128(GROUND_GONE_UUID);
    let frame = ground_frame(
        Some(terrain_map()),
        vec![ground_part(live, GROUND_PRIM_AT, None)],
        Some(GROUND_WATER),
    );

    // `llGround` on a UUID no part carries: the null host's 0, the positive
    // zero the pin's literal is.
    let answer = scene_call_answer(
        &frame,
        SceneCall {
            func: SCENE_GROUND,
            owner: SceneOwner::Part(gone),
            args: ground_args([1.0, 2.0, 3.0]),
        },
    );
    assert_float_bits(&answer, 0.0);

    // The same on a local id no live part carries: through the other owner
    // shape's resolution.
    let answer = scene_call_answer(
        &frame,
        SceneCall {
            func: SCENE_GROUND,
            owner: SceneOwner::Local(4242),
            args: ground_args([1.0, 2.0, 3.0]),
        },
    );
    assert_float_bits(&answer, 0.0);

    // The slope family over the zero: `<0, 0, 0>` all positive zeros.
    let answer = scene_call_answer(
        &frame,
        SceneCall {
            func: SCENE_GROUND_SLOPE,
            owner: SceneOwner::Part(gone),
            args: ground_args([1.0, 2.0, 3.0]),
        },
    );
    assert_vector_bits(&answer, [0.0, 0.0, 0.0]);

    // The normal: the delegation's `<0, 0, 1>`.
    let answer = scene_call_answer(
        &frame,
        SceneCall {
            func: SCENE_GROUND_NORMAL,
            owner: SceneOwner::Part(gone),
            args: ground_args([1.0, 2.0, 3.0]),
        },
    );
    assert_vector_bits(&answer, [0.0, 0.0, 1.0]);

    // The contour: the negation's `<-0, 0, 0>` — the bits, because `==` on
    // floats cannot tell the two zeros apart.
    let answer = scene_call_answer(
        &frame,
        SceneCall {
            func: SCENE_GROUND_CONTOUR,
            owner: SceneOwner::Part(gone),
            args: ground_args([1.0, 2.0, 3.0]),
        },
    );
    assert_vector_bits(&answer, [-0.0, 0.0, 0.0]);

    // `llWater` for the gone part: the water height, host or no host — the
    // frame's non-default setting, not the 20.0 default.
    let answer = scene_call_answer(
        &frame,
        SceneCall {
            func: SCENE_WATER,
            owner: SceneOwner::Part(gone),
            args: ground_args([1.0, 2.0, 3.0]),
        },
    );
    assert_float_bits(&answer, GROUND_WATER);
}

/// The pin's null-world rule that no recording can carry: a frame with no
/// heightmap answers what `World == null` answers for each function — the
/// same null-host answers, and the water height, because `llWater` reads
/// the region settings and never the terrain. The live part here keeps the
/// test on the map arm: the handlers must reach the map check with a part
/// they did resolve.
#[test]
fn a_frame_without_terrain_answers_what_a_null_world_answers() {
    let live = Uuid::from_u128(GROUND_FLAT_UUID);
    let frame = ground_frame(
        None,
        vec![ground_part(live, GROUND_PRIM_AT, None)],
        Some(GROUND_WATER),
    );

    let answer = scene_call_answer(
        &frame,
        SceneCall {
            func: SCENE_GROUND,
            owner: SceneOwner::Part(live),
            args: ground_args([0.0, 0.0, 0.0]),
        },
    );
    assert_float_bits(&answer, 0.0);

    let answer = scene_call_answer(
        &frame,
        SceneCall {
            func: SCENE_GROUND_SLOPE,
            owner: SceneOwner::Part(live),
            args: ground_args([0.0, 0.0, 0.0]),
        },
    );
    assert_vector_bits(&answer, [0.0, 0.0, 0.0]);

    let answer = scene_call_answer(
        &frame,
        SceneCall {
            func: SCENE_GROUND_NORMAL,
            owner: SceneOwner::Part(live),
            args: ground_args([0.0, 0.0, 0.0]),
        },
    );
    assert_vector_bits(&answer, [0.0, 0.0, 1.0]);

    let answer = scene_call_answer(
        &frame,
        SceneCall {
            func: SCENE_GROUND_CONTOUR,
            owner: SceneOwner::Part(live),
            args: ground_args([0.0, 0.0, 0.0]),
        },
    );
    assert_vector_bits(&answer, [-0.0, 0.0, 0.0]);

    let answer = scene_call_answer(
        &frame,
        SceneCall {
            func: SCENE_WATER,
            owner: SceneOwner::Part(live),
            args: ground_args([0.0, 0.0, 0.0]),
        },
    );
    assert_float_bits(&answer, GROUND_WATER);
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

fn ground_sha256(bytes: &[u8]) -> String {
    use sha2::{Digest, Sha256};
    Sha256::digest(bytes)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}
