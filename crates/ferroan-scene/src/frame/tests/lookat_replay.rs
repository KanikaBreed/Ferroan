// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT

//! Q467's llLookAt, llStopLookAt, llRotLookAt and llTargetOmega recording
//! against the pin: `fixtures/script-oracle/lookat.txt`, written by
//! `tools/script-oracle` from a real Phlox engine on the Tranquillity pin,
//! replayed here on the Ferroan frame through the region-start path — the
//! entry the production region start runs and the entry the bridge's part
//! owner serves (D39: the frame owns the scene state, and the script thread
//! blocks for the answer while this frame thread answers its own request
//! loop).
//!
//! The recording holds four sections, one per part state the calls read:
//! the non-physical root (the levelling cases — north and the up/down pair,
//! all tilted from the origin the section's inert actor reports, so the
//! kept-left branch belongs to the phantom section's straight levellings and
//! not to these; the two near-position cases the origin-based levellings
//! wrote; a 2^60-out target; the direct rotation write — with the omega cases
//! beside them: the basic spin, the unnormalized axis, the gain-0 stop, the
//! negative rate, and the NaN and infinite axes through the setter's guard),
//! the physical-flag root (the APID arm: the fields as written, the re-arm at
//! a strength of 0 leaving the flag on, the spin the inert actor still takes
//! through the else branch, and the one stop that zeroes), the phantom root
//! (the only roots whose stored rotation reads back clean — the pin's
//! RotationOffset getter refreshes a root's offset from the actor it holds,
//! and the null actor answers the identity, so the chained levellings live
//! here: the second call's kept-left branch turns on the first call's stored
//! result), and the linkset (the script in the child at link 2: the rotation
//! write lands on the child with the root's untouched, the spin stores on the
//! child, and the levelling runs from the origin the root's null actor
//! reports and the group rotation the identity-built root answers).
//!
//! The levellings' `from` is the root's `GroupPosition` getter, which on an
//! actor-holding root reports the actor's position and clobbers the stored
//! one with it (`SceneObjectPart.cs` 873-884): the harness's inert actor
//! answers `Vector3.Zero`, so the actor-holding sections ran from the origin
//! and the replay builds those parts there, and the actor-less phantom roots
//! keep the stored prim and level from it. The pin's zero-distance refusal
//! (`LSLSystemAPI.cs` 11276-11277) never fired in the recording — no target
//! the scripts named fell within 0.01 of the origin they levelled from — so
//! the refusal is proved at the frame level below instead.
//!
//! Every state line is the pin's exact bits — the rotation and the omega as
//! little-endian float bits, the look-at fields through the pin's own public
//! read — so an answer one ulp off a wrong normalize shape, a write that
//! landed on the wrong part, a guard that did not fire, or an arm that
//! cleared what it should keep all fail the compare bit for bit. The rules
//! the recording cannot carry are tested beside the replay: the gone part's
//! null-host answer, which no section can drive (a part derezzed before its
//! script rezzes never runs the script at all).
//!
//! Each part's script is one of the tool's `lookat-<key>.lsl` inputs; the
//! recording's `script` line ties each part block to its source, and
//! `lookat.sha256` covers the recording. The replay reads the part states
//! back through the frame's own test request — the stored rotation, the
//! stored angular velocity and the addressed part's look-at arm — after each
//! part's script has settled, the way the oracle reads them.

use super::*;
use crate::entity_queue::FULL_UPDATE;
use crate::terse::ViewerUpdate;
use ferroan_scripting::{RegionNote, SceneArgs, SessionId};

/// The pin the recording is of (REFERENCES.md, `OpenSim-Tranquillity`).
const LOOKAT_PIN: &str = "7dbaf74dd6d4c520d31875b7e37a31fade29323a";

/// The longest the replay waits for the frame's say note. The start answer
/// itself is the region start's own wait; the note rides the same channel.
const LOOKAT_WAIT: Duration = Duration::from_secs(30);

/// `PrimFlags.Physics` and `PrimFlags.Phantom` — the bits the stored scene
/// carries (stored_scene's own constants), the flags the recording's flags
/// lines name and the replay builds its parts with.
const LOOKAT_PHYSICS: u32 = 1;
const LOOKAT_PHANTOM: u32 = 0x400;

/// The rotation the phantom section's roots and the physical section's
/// `ph-rot` are stored at: LookAt.cs builds them at the quarter turn about z
/// whose components are the nearest float to the square root of one half
/// (`0x3F3504F3`), but the pin's part constructor stores the rotation through
/// the `RotationOffset` setter, which normalizes (`SceneObjectPart.cs` 495,
/// 1014-1015), and the pin's normalize rounds both components one ulp above
/// the literal - the recording carries the normalized bits, `ph-rot`'s built
/// quarter turn standing through the physical branch's no-rotation write
/// (`f404353f` on z and w). Ferroan's own setter normalize makes the same
/// round on the write path: `rl-rot` and the linkset's child write record the
/// same pair and match it.
const Z90_BUILT: [f32; 4] = [
    0.0,
    0.0,
    f32::from_bits(0x3F3504F4),
    f32::from_bits(0x3F3504F4),
];

/// The identity the other parts are built at.
const IDENTITY: [f32; 4] = [0.0, 0.0, 0.0, 1.0];

/// The position the writer stands the parts at (Program.cs `PrimAt`). Only
/// the phantom section's replay reads it: the pin's `llLookAt` levels from
/// `ParentGroup.AbsolutePosition`, which is the root part's `GroupPosition`
/// getter (`SceneObjectPart.cs` 873-884), and on a root that holds an actor
/// that getter reports the actor's position and clobbers the stored one with
/// it - the harness's inert actor answers `Vector3.Zero`
/// (`PhysicsActor.cs`, `NullPhysicsActor.Position`), so every section whose
/// roots hold the null actor levels from the origin. The phantom roots hold
/// no actor, their stored position survives the getter, and their levellings
/// run from the prim the writer stood them at.
const PRIM_AT: [f32; 3] = [12.5, 40.0, 23.0];

/// The position the null actor reports, the `from` the actor-holding
/// sections' levellings actually ran from.
const ACTOR_AT: [f32; 3] = [0.0, 0.0, 0.0];

/// The replay's item ids: the recorded part's uuid plus 0x100 — the parts
/// carry 0001-0026 in the item's 4670 block, the items 0101-0126, so no part
/// and no item shares a uuid. The recording holds no item ids (the oracle's
/// rezzes take random ones); the derivation is the replay's own.
fn item_of(part: Uuid) -> u128 {
    part.as_u128() + 0x0100
}

/// The section the parse is filling: every line but `pin` belongs to the
/// section above it, and a line before any section fails the test.
fn current_section(sections: &mut [LookAtSecRec]) -> &mut LookAtSecRec {
    sections
        .last_mut()
        .expect("a lookat.txt line before any section")
}

fn current_part(section: &mut LookAtSecRec) -> &mut LookAtPartRec {
    section
        .parts
        .last_mut()
        .expect("a lookat.txt part line before any part")
}

/// One recorded part's look-at fields, as the recording's lookat line carries
/// them: the active flag and the three field values in bits.
struct LookAtArmRec {
    active: bool,
    target: [u32; 4],
    strength: u32,
    damping: u32,
}

/// One recorded part block: its key, the part uuids, the flag, actor, script,
/// said, rotation, omega and look-at lines per part, and the queue and run
/// state the harness left.
struct LookAtPartRec {
    key: String,
    root: Uuid,
    child: Option<Uuid>,
    flags: Vec<(String, (u32, u32, u32))>,
    actors: Vec<(String, String)>,
    script: String,
    says: Vec<Vec<u8>>,
    rot: Vec<(String, [u32; 4])>,
    omega: Vec<(String, [u32; 3])>,
    lookat: Vec<(String, LookAtArmRec)>,
    queue: usize,
    run_state: String,
}

/// One recorded section: its name, the engine and physics lines, and its
/// part blocks in the order the oracle ran them.
struct LookAtSecRec {
    name: String,
    engine: String,
    physics: String,
    parts: Vec<LookAtPartRec>,
}

impl LookAtRecording {
    fn section(&self, name: &str) -> &LookAtSecRec {
        self.sections
            .iter()
            .find(|section| section.name == name)
            .unwrap_or_else(|| panic!("the recording holds no {name} section"))
    }
}

/// The parsed recording: the four sections in the order the oracle ran them.
struct LookAtRecording {
    sections: Vec<LookAtSecRec>,
}

/// The part keys of each section, in the order LookAt.cs runs them: the
/// compare fails on any drift, and the replay's built rotations and flag
/// expectations are keyed off the section and the key.
const SECTION_KEYS: [(&str, &[&str]); 4] = [
    (
        "nonphysical-root",
        &[
            "la-north",
            "la-down",
            "la-up",
            "la-eps",
            "la-eps-edge",
            "la-far",
            "rl-rot",
            "stop-noop",
            "om-basic",
            "om-nonunit",
            "om-gain0",
            "om-neg",
            "om-nan",
            "om-inf",
        ],
    ),
    (
        "physical-root",
        &["ph-arm", "ph-weak", "ph-om", "ph-stop", "ph-rot"],
    ),
    ("phantom-root", &["ph-la-chain", "ph-la-down", "pm-om"]),
    ("linkset", &["ls-rot", "ls-omega", "ls-lookat"]),
];

/// The recording and its 25 script inputs, every tie checked: the digest over
/// the recording, the pin, the engine and physics lines per section, the
/// script hash per part against the tool's own input for that key, the flag
/// and actor lines against the section's part state, and the shape — the four
/// sections in order, one said line per part, an empty queue and a Waiting
/// run state per part.
fn lookat_recording() -> LookAtRecording {
    let text = include_str!("../../../../../fixtures/script-oracle/lookat.txt");
    let digest = include_str!("../../../../../fixtures/script-oracle/lookat.sha256");
    assert_eq!(
        lookat_sha256(text.as_bytes()),
        digest.trim(),
        "the digest does not cover the recording"
    );

    let mut sections: Vec<LookAtSecRec> = Vec::new();
    for line in text.lines() {
        let mut words = line.split(' ');
        match words.next() {
            Some("pin") => {
                assert_eq!(
                    words.next(),
                    Some(LOOKAT_PIN),
                    "lookat.txt is not the recording at the pin"
                );
                assert!(words.next().is_none(), "a pin line has extra words");
            }
            Some("section") => {
                let name = words
                    .next()
                    .unwrap_or_else(|| panic!("a section line has no name"));
                assert!(words.next().is_none(), "a section line has extra words");
                sections.push(LookAtSecRec {
                    name: name.to_owned(),
                    engine: String::new(),
                    physics: String::new(),
                    parts: Vec::new(),
                });
            }
            Some("engine") => {
                let name = words
                    .next()
                    .unwrap_or_else(|| panic!("an engine line has no name"));
                assert!(words.next().is_none(), "an engine line has extra words");
                current_section(&mut sections).engine = name.to_owned();
            }
            Some("physics") => {
                let name = words
                    .next()
                    .unwrap_or_else(|| panic!("a physics line has no name"));
                assert!(words.next().is_none(), "a physics line has extra words");
                current_section(&mut sections).physics = name.to_owned();
            }
            Some("part") => {
                let key = words
                    .next()
                    .unwrap_or_else(|| panic!("a part line has no key"));
                assert_eq!(words.next(), Some("root"), "a part line has no root uuid");
                let root = parse_uuid(words.next().expect("a part line has no root uuid"));
                let child = match words.next() {
                    Some("child") => Some(parse_uuid(
                        words.next().expect("a child line has no child uuid"),
                    )),
                    None => None,
                    Some(other) => panic!("a part line holds {other} after the root uuid"),
                };
                assert!(words.next().is_none(), "a part line has extra words");
                current_section(&mut sections).parts.push(LookAtPartRec {
                    key: key.to_owned(),
                    root,
                    child,
                    flags: Vec::new(),
                    actors: Vec::new(),
                    script: String::new(),
                    says: Vec::new(),
                    rot: Vec::new(),
                    omega: Vec::new(),
                    lookat: Vec::new(),
                    queue: usize::MAX,
                    run_state: String::new(),
                });
            }
            Some("flags") => {
                let who = words.next().expect("a flags line has no part");
                let bits = parse_flags(&mut words, "flags");
                current_part(current_section(&mut sections))
                    .flags
                    .push((who.to_owned(), bits));
            }
            Some("actor") => {
                let who = words.next().expect("an actor line has no part");
                let kind = words.next().expect("an actor line has no type");
                assert!(words.next().is_none(), "an actor line has extra words");
                current_part(current_section(&mut sections))
                    .actors
                    .push((who.to_owned(), kind.to_owned()));
            }
            Some("script") => {
                let hash = words
                    .next()
                    .unwrap_or_else(|| panic!("a script line has no hash"));
                assert!(words.next().is_none(), "a script line has extra words");
                current_part(current_section(&mut sections)).script = hash.to_owned();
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
                current_part(current_section(&mut sections))
                    .says
                    .push(bytes);
            }
            Some("rot") => {
                let who = words.next().expect("a rot line has no part");
                let bits = parse_quat_bits(&mut words, "rot");
                current_part(current_section(&mut sections))
                    .rot
                    .push((who.to_owned(), bits));
            }
            Some("omega") => {
                let who = words.next().expect("an omega line has no part");
                let bits = parse_vec_bits(&mut words, "omega");
                current_part(current_section(&mut sections))
                    .omega
                    .push((who.to_owned(), bits));
            }
            Some("lookat") => {
                let who = words.next().expect("a lookat line has no part");
                let arm = parse_arm(&mut words);
                current_part(current_section(&mut sections))
                    .lookat
                    .push((who.to_owned(), arm));
            }
            Some("queue") => {
                let count: usize = words
                    .next()
                    .expect("a queue line has no count")
                    .parse()
                    .expect("the queue count is a number");
                assert!(words.next().is_none(), "a queue line has extra words");
                current_part(current_section(&mut sections)).queue = count;
            }
            Some("run-state") => {
                let state = words
                    .next()
                    .unwrap_or_else(|| panic!("a run-state line has no state"));
                assert!(words.next().is_none(), "a run-state line has extra words");
                current_part(current_section(&mut sections)).run_state = state.to_owned();
            }
            _ => panic!("unknown line in lookat.txt: {line}"),
        }
    }

    assert_eq!(
        sections.len(),
        SECTION_KEYS.len(),
        "the recording holds {} sections",
        sections.len()
    );
    for (index, (name, keys)) in SECTION_KEYS.iter().enumerate() {
        let section = &sections[index];
        assert_eq!(
            section.name, *name,
            "the recording's sections are not the four part states"
        );
        assert_eq!(
            section.engine, "InWorldz.Phlox",
            "the {} section was not recorded on the pinned Phlox engine",
            section.name
        );
        assert_eq!(
            section.physics, "JoltScene",
            "the {} section did not stand the pin's Jolt module up",
            section.name
        );
        let got: Vec<&str> = section.parts.iter().map(|p| p.key.as_str()).collect();
        assert_eq!(
            got, *keys,
            "the {} section's parts are not the recorded cases",
            section.name
        );
        for part in &section.parts {
            assert_eq!(
                part.says.len(),
                1,
                "the {} part said {} marker lines",
                part.key,
                part.says.len()
            );
            assert_eq!(
                part.queue, 0,
                "the {} part left events in the queue",
                part.key
            );
            assert_eq!(
                part.run_state, "Waiting",
                "the {} part's script did not settle",
                part.key
            );
            assert_eq!(
                part.script,
                lookat_sha256(lookat_source(&part.key).as_bytes()),
                "the {} part is not the recording of its input script",
                part.key
            );
            // The flags and the actor the section's part state carries: the
            // physics flag on the physical section's roots only, the phantom
            // flag on the phantom section's roots only, no volume-detect
            // anywhere, and the actor the module and the flags answer — the
            // null one everywhere except the phantom roots, which hold none.
            let whos: Vec<&str> = if part.child.is_some() {
                vec!["root", "child"]
            } else {
                vec!["root"]
            };
            for who in &whos {
                let flags = part
                    .flags
                    .iter()
                    .find(|(w, _)| w == who)
                    .unwrap_or_else(|| panic!("the {} part holds no {} flags line", part.key, who))
                    .1;
                // The recording's flags lines carry the writer's counts -
                // physics=1 or 0, phantom=1 or 0, volume=1 or 0 - not the
                // stored bits; the section builder below maps the counts to
                // the bits the parts are built with.
                let (want_physics, want_phantom) = match section.name.as_str() {
                    "physical-root" => (1, 0),
                    "phantom-root" => (0, 1),
                    _ => (0, 0),
                };
                assert_eq!(
                    flags,
                    (want_physics, want_phantom, 0),
                    "the {} part's {} flags are not the section's part state",
                    part.key,
                    who
                );
                let want_actor = match section.name.as_str() {
                    "phantom-root" => "none",
                    _ => "NullPhysicsActor",
                };
                let actor = &part
                    .actors
                    .iter()
                    .find(|(w, _)| w == who)
                    .unwrap_or_else(|| panic!("the {} part holds no {} actor line", part.key, who))
                    .1;
                assert_eq!(
                    actor, want_actor,
                    "the {} part's {} actor is not the section's part state",
                    part.key, who
                );
            }
            // The state lines cover every part the section holds, exactly once.
            let rot_whos: Vec<&str> = part.rot.iter().map(|(w, _)| w.as_str()).collect();
            assert_eq!(
                rot_whos, whos,
                "the {} part's rot lines are not its parts",
                part.key
            );
            let omega_whos: Vec<&str> = part.omega.iter().map(|(w, _)| w.as_str()).collect();
            assert_eq!(
                omega_whos, whos,
                "the {} part's omega lines are not its parts",
                part.key
            );
            let arm_whos: Vec<&str> = part.lookat.iter().map(|(w, _)| w.as_str()).collect();
            assert_eq!(
                arm_whos, whos,
                "the {} part's lookat lines are not its parts",
                part.key
            );
        }
    }
    LookAtRecording { sections }
}

/// The rotation the replay builds the part at: the quarter turn on the
/// phantom section's roots and the physical section's `ph-rot`, the identity
/// everywhere else (LookAt.cs's `Built`).
fn built_rotation(section: &str, key: &str) -> [f32; 4] {
    match section {
        "phantom-root" => Z90_BUILT,
        "physical-root" if key == "ph-rot" => Z90_BUILT,
        _ => IDENTITY,
    }
}

/// One stored part for the replay: a blank part with the given uuid,
/// rotation, flags and placement, holding one running LSL item when it names
/// one.
fn lookat_part(
    uuid: Uuid,
    rotation: [f32; 4],
    flags: u32,
    group_position: [f32; 3],
    offset: [f32; 3],
    link_num: i32,
    item: Option<u128>,
) -> ObjectPart {
    let mut part = crate::xml::blank_part();
    part.uuid = uuid;
    part.rotation = rotation;
    part.flags = flags;
    part.group_position = group_position;
    part.offset = offset;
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

/// A frame holding one group per recorded part (a linkset's group holds its
/// two parts).
fn lookat_frame(groups: Vec<Vec<ObjectPart>>) -> TerrainFrame {
    TerrainFrame::with_objects(
        None,
        Arc::new(
            groups
                .into_iter()
                .map(|parts| ObjectGroup {
                    from_item_id: Uuid::nil(),
                    rez_parameter: None,
                    parts,
                })
                .collect(),
        ),
        None,
    )
    .unwrap()
}

/// The viewer the offer-escalation tests attach: the animation test's rooted
/// shape — attach, handshake, login and reuse — so the presence is a
/// logged-in viewer and the frame's viewer order carries it. The feed is how
/// the offered words are observed: an attachment's writes ride the full word
/// (`ScheduleTerseUpdate` 3457-3463), every other part's the terse one, and
/// the blocks the dequeues build are the wire's.
fn lookat_viewer(frame: &TerrainFrame, agent: Uuid) -> Arc<ViewerFeed> {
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

/// The region start of one stored item through the frame: the answer's says
/// and the sink's notes. The start is the production path's — the frame's
/// `StartRegionScript` handler, the script thread's region-start command with
/// the part's owner as the scene context, and the scene calls answered here,
/// on the frame thread, in frame order (D39).
fn start_lookat_script(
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
        other => panic!("the part did not start: {other:?}"),
    };
    let notes = match rx.recv_timeout(LOOKAT_WAIT) {
        Ok(RegionNote::Says(says)) => says,
        Ok(other) => panic!("the sink got {other:?}"),
        Err(error) => panic!("no say note arrived: {error}"),
    };
    (says, notes)
}

/// The replay's read of one part's rotation, spin and look-at, through the
/// frame: the stored scene's own read, on the frame thread, after the run's
/// writes landed.
fn read_lookat_state(frame: &TerrainFrame, uuid: Uuid) -> crate::stored_scene::PartLookAtState {
    let local = frame
        .objects
        .local_id_of_uuid(uuid)
        .unwrap_or_else(|| panic!("no live part carries {uuid}"));
    frame
        .part_look_at_state(local)
        .unwrap()
        .blocking_wait()
        .unwrap()
        .unwrap_or_else(|| panic!("the part {uuid} is not live"))
}

/// Every said line against the recording, byte for byte: the marker, the
/// channel and the order are all the pin's.
fn assert_says(what: &str, got: &[HostSay], recorded: &[Vec<u8>]) {
    assert_eq!(
        got.len(),
        recorded.len(),
        "the {what} run said {} lines, the pin recorded {}",
        got.len(),
        recorded.len()
    );
    for (say, want) in got.iter().zip(recorded) {
        assert_eq!(say.channel, 0, "the {what} run did not say on channel 0");
        assert_eq!(
            &say.message,
            want,
            "the {what} run: Ferroan says {:?}, the pin recorded {:?}",
            String::from_utf8_lossy(&say.message),
            String::from_utf8_lossy(want)
        );
    }
}

/// One part's recorded state against the replay's read of it, bit for bit:
/// the rotation, the angular velocity and the look-at arm of the part the
/// line names.
fn assert_part_state(what: &str, frame: &TerrainFrame, uuid: Uuid, rec: &LookAtPartRec, who: &str) {
    let state = read_lookat_state(frame, uuid);
    let want_rot = rec
        .rot
        .iter()
        .find(|(w, _)| w == who)
        .unwrap_or_else(|| panic!("the {what} part holds no {who} rot line"))
        .1;
    assert_eq!(
        state.rotation.map(f32::to_bits),
        want_rot,
        "the {what} part's {who} rotation bits: Ferroan {}, the pin recorded {}",
        hexes(&state.rotation.map(f32::to_bits)),
        hexes(&want_rot)
    );
    let want_omega = rec
        .omega
        .iter()
        .find(|(w, _)| w == who)
        .unwrap_or_else(|| panic!("the {what} part holds no {who} omega line"))
        .1;
    assert_eq!(
        state.angular_velocity.map(f32::to_bits),
        want_omega,
        "the {what} part's {who} omega bits: Ferroan {}, the pin recorded {}",
        hexes(&state.angular_velocity.map(f32::to_bits)),
        hexes(&want_omega)
    );
    let want_arm = &rec
        .lookat
        .iter()
        .find(|(w, _)| w == who)
        .unwrap_or_else(|| panic!("the {what} part holds no {who} lookat line"))
        .1;
    assert_eq!(
        state.look_at.active, want_arm.active,
        "the {what} part's {who} look-at active flag"
    );
    assert_eq!(
        state.look_at.target.map(f32::to_bits),
        want_arm.target,
        "the {what} part's {who} look-at target bits: Ferroan {}, the pin recorded {}",
        hexes(&state.look_at.target.map(f32::to_bits)),
        hexes(&want_arm.target)
    );
    assert_eq!(
        state.look_at.strength.to_bits(),
        want_arm.strength,
        "the {what} part's {who} look-at strength bits"
    );
    assert_eq!(
        state.look_at.damping.to_bits(),
        want_arm.damping,
        "the {what} part's {who} look-at damping bits"
    );
}

/// One solo section's replay: every part built at the section's rotation and
/// flags, its script started through the region-start path in the recorded
/// order, and the part's state read back after each start — the way the
/// oracle reads it, after the script settled.
fn run_solo_section(recording: &LookAtRecording, name: &str) {
    let section = recording.section(name);
    // The from the pin's levellings in this section ran from: the origin on
    // the actor-holding roots (the null actor's position the GroupPosition
    // getter reports and clobbers with), the stored prim on the actor-less
    // phantom roots.
    let from = if name == "phantom-root" {
        PRIM_AT
    } else {
        ACTOR_AT
    };
    let mut groups = Vec::new();
    for part in &section.parts {
        let flags = part
            .flags
            .iter()
            .find(|(w, _)| w == "root")
            .map(|(_, bits)| {
                // The recording's flag counts to the stored bits: physics=1
                // carries the Physics bit, phantom=1 the Phantom bit.
                (if bits.0 != 0 { LOOKAT_PHYSICS } else { 0 })
                    | (if bits.1 != 0 { LOOKAT_PHANTOM } else { 0 })
            })
            .unwrap_or(0);
        groups.push(vec![lookat_part(
            part.root,
            built_rotation(name, &part.key),
            flags,
            from,
            [0.0; 3],
            0,
            Some(item_of(part.root)),
        )]);
    }
    let frame = lookat_frame(groups);
    for part in &section.parts {
        let item = item_of(part.root);
        let (says, notes) = start_lookat_script(&frame, part.root, item, lookat_source(&part.key));
        assert_says(&part.key, &says, &part.says);
        assert_says(&format!("{} sink", part.key), &notes, &part.says);
        assert_part_state(&part.key, &frame, part.root, part, "root");
    }
}

/// The nonphysical-root section: the levelling cases and the omega cases on
/// plain solo prims. The levellings answer the pin's levelling rotation bit
/// for bit — the north and up/down pair each level from the origin the
/// section's inert actor reports, tilted targets on the normal path, the two
/// near-position cases written instead of refused, the far target — and the
/// omega cases answer the else branch: the unmultiplied axis times the spin
/// rate, the gain-0 stop, and the guarded NaN and infinite axes. A handler
/// that normalized the axis, multiplied by the gain, missed a guard, levelled
/// from the wrong position or wrote the rotation
/// where the pin refuses fails here by name.
#[test]
fn the_nonphysical_root_section_matches_the_phlox_recording() {
    run_solo_section(&lookat_recording(), "nonphysical-root");
}

/// The physical-root section: the APID arm on flagged prims whose actor is
/// the null one. The fields answer as written, the re-arm at a strength of 0
/// leaves the flag on and takes the new fields, the spin still takes the else
/// branch (the inert actor is not physical), the physical branch writes no
/// rotation — `ph-rot`'s built quarter turn stands — and the stop that finds
/// the arm active zeroes the spin and leaves the fields standing.
#[test]
fn the_physical_root_section_matches_the_phlox_recording() {
    run_solo_section(&lookat_recording(), "physical-root");
}

/// The phantom-root section: the actor-less roots, the only ones whose stored
/// rotation reads back clean on the pin (its RotationOffset getter refreshes
/// a root's offset from the actor it holds, and the null actor answers the
/// identity). The chain levels north and then down — the second call's
/// kept-left branch turns on the first call's stored result — and the single
/// down levelling turns on the built quarter turn. A handler that ignored the
/// stored rotation as the levelling's current, or that did not persist the
/// write, answers different bits here.
#[test]
fn the_phantom_root_section_matches_the_phlox_recording() {
    run_solo_section(&lookat_recording(), "phantom-root");
}

/// The linkset section: the script in the child at link 2. The rotation write
/// lands on the child with the root's identity untouched, the spin stores on
/// the child and the root's stands at zero, and the levelling runs from the
/// group position and the group rotation the identity-built root answers —
/// the child's rotation carrying the levelling result. An owner that resolved
/// to the root, or a write that hit the group instead of the part, fails
/// here: the child's line would stand at the identity or the root's at the
/// written rotation.
#[test]
fn the_linkset_section_matches_the_phlox_recording() {
    let recording = lookat_recording();
    let section = recording.section("linkset");
    let mut groups = Vec::new();
    for part in &section.parts {
        groups.push(vec![
            // The root holds the null actor in the pin's run, so the section's
            // llLookAt levelling ran from the origin the actor reports; the
            // child's own position is read by none of the three calls.
            lookat_part(part.root, IDENTITY, 0, ACTOR_AT, [0.0; 3], 1, None),
            lookat_part(
                part.child.expect("the linkset section records a child"),
                IDENTITY,
                0,
                PRIM_AT,
                [0.0, 0.5, 0.0],
                2,
                Some(item_of(
                    part.child.expect("the linkset section records a child"),
                )),
            ),
        ]);
    }
    let frame = lookat_frame(groups);
    for part in &section.parts {
        let child = part.child.expect("the linkset section records a child");
        let (says, notes) =
            start_lookat_script(&frame, child, item_of(child), lookat_source(&part.key));
        assert_says(&part.key, &says, &part.says);
        assert_says(&format!("{} sink", part.key), &notes, &part.says);
        assert_part_state(&part.key, &frame, part.root, part, "root");
        assert_part_state(&part.key, &frame, child, part, "child");
    }
}

/// The pin's null-host rule (D181) that no recording can carry: a scene call
/// whose part is gone — the owner names no live part, in either owner shape —
/// answers what the pin's null host answers: the four look-at calls return on
/// `m_host?.ParentGroup == null` (LSLSystemAPI.cs 11206, 11304, 11310, 11268)
/// and write nothing. The harness cannot drive it from a recording: a part
/// derezzed before its script rezzes never runs the script at all. The
/// frame-level proof is the calls themselves, on the frame's request channel —
/// the bridge's own shape — with owners no stored part carries, beside a live
/// part whose rotation, spin and look-at the writes must leave untouched.
#[test]
fn a_gone_part_answers_the_pins_null_host() {
    // The f0 block, past the recording's parts (0001-0026): the live part
    // stands at one of them, the gone owner at the other, and neither is a
    // uuid the recording carries.
    let live = Uuid::from_u128(0x4670_00f1);
    let gone = Uuid::from_u128(0x4670_00f2);
    let frame = lookat_frame(vec![vec![lookat_part(
        live, IDENTITY, 0, PRIM_AT, [0.0; 3], 0, None,
    )]]);

    let calls: [(&str, SceneCall); 4] = [
        (
            "llLookAt",
            SceneCall {
                func: SCENE_LOOK_AT,
                session: SessionId::Item(Uuid::nil()),
                owner: SceneOwner::Part(gone),
                item: None,
                args: SceneArgs {
                    vectors: vec![[12.5, 50.0, 23.0]],
                    floats: vec![1.0, 0.1],
                    ..SceneArgs::default()
                },
            },
        ),
        (
            "llStopLookAt",
            SceneCall {
                func: SCENE_STOP_LOOK_AT,
                session: SessionId::Item(Uuid::nil()),
                owner: SceneOwner::Part(gone),
                item: None,
                args: SceneArgs::default(),
            },
        ),
        (
            "llRotLookAt",
            SceneCall {
                func: SCENE_ROT_LOOK_AT,
                session: SessionId::Item(Uuid::nil()),
                owner: SceneOwner::Local(4242),
                item: None,
                args: SceneArgs {
                    rotations: vec![[0.0, 0.0, 0.70710677f32, 0.70710677]],
                    floats: vec![1.0, 0.1],
                    ..SceneArgs::default()
                },
            },
        ),
        (
            "llTargetOmega",
            SceneCall {
                func: SCENE_TARGET_OMEGA,
                session: SessionId::Item(Uuid::nil()),
                owner: SceneOwner::Part(gone),
                item: None,
                args: SceneArgs {
                    vectors: vec![[0.0, 0.0, 1.0]],
                    floats: vec![2.0, 1.0],
                    ..SceneArgs::default()
                },
            },
        ),
    ];
    for (name, call) in calls {
        let answer = scene_call_answer(&frame, call);
        assert_eq!(
            answer,
            SceneAnswer::Value(SceneValue::Void),
            "the gone part's {name} is not the pin's null host"
        );
    }

    let state = read_lookat_state(&frame, live);
    assert_eq!(
        state.rotation.map(f32::to_bits),
        IDENTITY.map(f32::to_bits),
        "the gone part's calls turned the live part"
    );
    assert_eq!(
        state.angular_velocity, [0.0; 3],
        "the gone part's calls spun the live part"
    );
    assert!(
        !state.look_at.active,
        "the gone part's calls armed the live part"
    );
}

/// The pin's zero-distance refusal (`LSLSystemAPI.cs` 11276-11277): a target
/// within 0.01 of the position the levelling reads from writes nothing at
/// all. The recording cannot exercise the branch — the `from` its levellings
/// read is the origin the null actor reports, and none of its scripts'
/// targets fell within 0.01 of it — so the proof is at the frame level: the
/// inside-bound call answers the null-host shape and leaves the part's stored
/// rotation untouched, and the call just over the bound proceeds and writes.
#[test]
fn the_zero_distance_refusal_writes_nothing() {
    // The f0 block, past the recording's parts and the gone test's two.
    let part = Uuid::from_u128(0x4670_00f3);
    let at = [7.5f32, 42.0, 11.0];
    let frame = lookat_frame(vec![vec![lookat_part(
        part, IDENTITY, 0, at, [0.0; 3], 0, None,
    )]]);
    let call = |target: [f32; 3]| SceneCall {
        func: SCENE_LOOK_AT,
        session: SessionId::Item(Uuid::nil()),
        owner: SceneOwner::Part(part),
        item: None,
        args: SceneArgs {
            vectors: vec![target],
            floats: vec![1.0, 0.1],
            ..SceneArgs::default()
        },
    };

    // Inside the bound: 0.005 on x, LengthSquared 0.000025 under the 0.0001.
    let answer = scene_call_answer(&frame, call([7.505, 42.0, 11.0]));
    assert_eq!(
        answer,
        SceneAnswer::Value(SceneValue::Void),
        "a target inside the bound did not answer the pin's shape"
    );
    let state = read_lookat_state(&frame, part);
    assert_eq!(
        state.rotation.map(f32::to_bits),
        IDENTITY.map(f32::to_bits),
        "the refused levelling turned the part"
    );

    // Just over the bound: 0.02 on x, LengthSquared 0.0004, the levelling
    // proceeds and the stored rotation leaves the identity.
    let answer = scene_call_answer(&frame, call([7.52, 42.0, 11.0]));
    assert_eq!(
        answer,
        SceneAnswer::Value(SceneValue::Void),
        "the levelling over the bound did not answer the pin's shape"
    );
    let state = read_lookat_state(&frame, part);
    assert_ne!(
        state.rotation, IDENTITY,
        "the levelling over the bound left the rotation standing"
    );
}

/// The pin's NaN strength fall-through (`SceneObjectPart.cs` 3349-3353): the
/// refusal compares `APIDStrength <= 0`, which is false for a NaN, so the arm
/// activates with the NaN standing in its field. No recorded case carries a
/// NaN strength on a physical root - the scripts' strengths are all literal
/// positives, 0.0 and 1.5 - so the proof is at the frame level: the NaN call
/// arms and keeps the NaN, and the zero-strength call beside it leaves the
/// flag off with the fields standing, the pair the recording's `ph-weak`
/// shows for 0.0.
#[test]
fn a_nan_strength_arms_through_the_pins_comparison() {
    // The f0 block, past the recording's parts and the two frame tests' ids.
    let part = Uuid::from_u128(0x4670_00f4);
    let frame = lookat_frame(vec![vec![lookat_part(
        part,
        IDENTITY,
        LOOKAT_PHYSICS,
        ACTOR_AT,
        [0.0; 3],
        0,
        None,
    )]]);
    let call = |strength: f32| SceneCall {
        func: SCENE_ROT_LOOK_AT,
        session: SessionId::Item(Uuid::nil()),
        owner: SceneOwner::Part(part),
        item: None,
        args: SceneArgs {
            rotations: vec![[0.0, 0.0, 0.70710677f32, 0.70710677]],
            floats: vec![strength, 0.1],
            ..SceneArgs::default()
        },
    };

    // The NaN strength: the comparison is false, the arm activates, the NaN
    // stands in its field.
    let answer = scene_call_answer(&frame, call(f32::NAN));
    assert_eq!(
        answer,
        SceneAnswer::Value(SceneValue::Void),
        "the physical arm did not answer the pin's shape"
    );
    let state = read_lookat_state(&frame, part);
    assert!(
        state.look_at.active,
        "a NaN strength did not arm through the pin's `<= 0` comparison"
    );
    assert!(
        state.look_at.strength.is_nan(),
        "the NaN strength did not stand in the field"
    );

    // The zero strength after the NaN arm: the pin's refusal returns after
    // the fields are written, so the armed part keeps its active flag and
    // the fields take the second call - the pair `ph-weak` records for a
    // re-arm at 0.0 from an armed part.
    let answer = scene_call_answer(&frame, call(0.0));
    assert_eq!(
        answer,
        SceneAnswer::Value(SceneValue::Void),
        "the zero-strength arm did not answer the pin's shape"
    );
    let state = read_lookat_state(&frame, part);
    assert!(
        state.look_at.active,
        "the re-arm at zero lowered the active flag the pin keeps"
    );
    assert_eq!(
        state.look_at.strength.to_bits(),
        0.0f32.to_bits(),
        "the re-arm's zero strength did not stand in the field"
    );
}

/// The pin's non-physical branch clears any running look-at before writing the
/// rotation (`LSLSystemAPI.cs` 11317-11326 — "Clear any active lookat first,
/// then set the rotation"): the group's `StopLookAt` (`SceneObjectGroup.cs`
/// 3846-3859) switches the root off, and the part-level body
/// (`SceneObjectPart.cs` 3377-3394) lowers the flag and zeroes the root's
/// angular velocity only while the look-at was active, the fields standing as
/// written. No recorded part enters the branch armed — the harness stands the
/// physics flag at add time and nothing flips a live part mid-run — so the
/// combination is carried here at frame level: the complexity refusal's stored
/// clear (`apply_complexity_refusals`'s `clear_physics_refusal`, the path that
/// makes a refused object stay non-physical, the pin's
/// `ScriptSetPhysicsStatus`'s `UpdateFlags` over `SceneObjectGroup.cs`
/// 3528-3544 and the same stored path a viewer's flag edit takes) flips the
/// armed root off physics, and the next `llRotLookAt` takes the non-physical
/// branch against the standing arm. The flag lowers, the spin zeroes, the
/// fields stand and the rotation writes: the written bits are the recording's
/// `rl-rot` — the pin's own run of the direct write on a non-physical root,
/// which the replay compares bit for bit, and `Z90_BUILT` is the input the
/// replay builds for that literal.
#[test]
fn the_non_physical_branch_clears_an_arm_a_refusal_left() {
    // The f0 block, past the recording's parts and the frame tests' ids.
    let part = Uuid::from_u128(0x4670_00fb);
    let frame = lookat_frame(vec![vec![lookat_part(
        part,
        IDENTITY,
        LOOKAT_PHYSICS,
        PRIM_AT,
        [0.0; 3],
        0,
        None,
    )]]);

    // The spin and the arm, both on the physics branch: the else branch's
    // product stores, and the arm stands active with the written fields.
    let answer = scene_call_answer(&frame, omega_call(part, [0.0, 0.0, 1.0], 2.0, 1.0));
    assert_eq!(
        answer,
        SceneAnswer::Value(SceneValue::Void),
        "the omega write did not answer the pin's shape"
    );
    let rot_call = |target: [f32; 4]| SceneCall {
        func: SCENE_ROT_LOOK_AT,
        session: SessionId::Item(Uuid::nil()),
        owner: SceneOwner::Part(part),
        item: None,
        args: SceneArgs {
            rotations: vec![target],
            floats: vec![1.5, 0.1],
            ..SceneArgs::default()
        },
    };
    let answer = scene_call_answer(&frame, rot_call(Z90_BUILT));
    assert_eq!(
        answer,
        SceneAnswer::Value(SceneValue::Void),
        "the physical look-at did not answer the pin's shape"
    );
    let state = read_lookat_state(&frame, part);
    assert!(
        state.look_at.active,
        "the physical look-at did not arm the standing state"
    );
    assert_eq!(
        state.angular_velocity.map(f32::to_bits),
        [0.0f32, 0.0, 2.0].map(f32::to_bits),
        "the spin did not store the else branch's product"
    );

    // The refusal's clear flips the root off physics — the production stored
    // path, `Some` on the flip and the root's only clear.
    let local = frame
        .objects
        .local_id_of_uuid(part)
        .expect("no live part carries the fixture");
    assert!(
        frame.objects.clear_physics_refusal(local).is_some(),
        "the refusal clear did not flip the armed root off physics"
    );

    // The next llRotLookAt takes the non-physical branch against the armed
    // root: the flag lowers, the spin zeroes, the fields stand and the
    // rotation writes the recording's rl-rot bits.
    let answer = scene_call_answer(&frame, rot_call(Z90_BUILT));
    assert_eq!(
        answer,
        SceneAnswer::Value(SceneValue::Void),
        "the non-physical look-at did not answer the pin's shape"
    );
    let state = read_lookat_state(&frame, part);
    assert!(
        !state.look_at.active,
        "the non-physical branch did not lower the arm's flag"
    );
    assert_eq!(
        state.angular_velocity.map(f32::to_bits),
        [0.0f32; 3].map(f32::to_bits),
        "the branch did not zero the armed root's spin"
    );
    assert_eq!(
        state.look_at.strength.to_bits(),
        1.5f32.to_bits(),
        "the stopped arm's strength did not stand as written"
    );
    assert_eq!(
        state.look_at.damping.to_bits(),
        0.1f32.to_bits(),
        "the stopped arm's damping did not stand as written"
    );
    assert_eq!(
        state.rotation.map(f32::to_bits),
        Z90_BUILT.map(f32::to_bits),
        "the branch did not write the recording's rl-rot rotation"
    );
}

/// The attachment refusal on the physical branch: the group the pin treats as
/// an attachment arms nothing (`SceneObjectGroup.cs` 3814-3815, the same
/// guard `SceneObjectPart.cs` 3335-3336 draws), and the call answers the
/// pin's shape with the arm standing at its default. No recorded part is an
/// attachment - the harness's parts are all scene prims - so the proof is at
/// the frame level: set the attachment, call `llRotLookAt` at a strength that
/// would arm, and the state stands. The offer escalation an attachment's
/// writes ride (`ScheduleTerseUpdate`'s full word, 3457-3463, and
/// `scene_target_omega`'s) is the next test's: the viewer feed observes it.
#[test]
fn an_attachment_refuses_the_physical_arm() {
    // The f0 block, past the recording's parts and the two frame tests' ids.
    let part = Uuid::from_u128(0x4670_00f5);
    let frame = lookat_frame(vec![vec![lookat_part(
        part,
        IDENTITY,
        LOOKAT_PHYSICS,
        ACTOR_AT,
        [0.0; 3],
        0,
        None,
    )]]);
    let local = frame
        .objects
        .local_id_of_uuid(part)
        .expect("the frame holds the part");
    frame.objects.set_attachment(local, 1);

    let answer = scene_call_answer(
        &frame,
        SceneCall {
            func: SCENE_ROT_LOOK_AT,
            session: SessionId::Item(Uuid::nil()),
            owner: SceneOwner::Part(part),
            item: None,
            args: SceneArgs {
                rotations: vec![[0.0, 0.0, 0.70710677f32, 0.70710677]],
                floats: vec![1.5, 0.25],
                ..SceneArgs::default()
            },
        },
    );
    assert_eq!(
        answer,
        SceneAnswer::Value(SceneValue::Void),
        "the attachment's arm did not answer the pin's shape"
    );
    let state = read_lookat_state(&frame, part);
    assert!(
        !state.look_at.active,
        "the attachment armed the arm the pin refuses"
    );
    assert_eq!(
        state.look_at.target,
        [0.0, 0.0, 0.0, 1.0],
        "the attachment wrote a target the pin's refusal leaves standing"
    );
    assert_eq!(
        state.look_at.strength.to_bits(),
        0.0f32.to_bits(),
        "the attachment wrote a strength the pin's refusal leaves standing"
    );
    assert_eq!(
        state.look_at.damping.to_bits(),
        0.0f32.to_bits(),
        "the attachment wrote a damping the pin's refusal leaves standing"
    );
}

/// The offer escalation an attachment's writes ride: `ScheduleTerseUpdate`'s
/// attachment branch (`SceneObjectPart.cs` 3457-3463) answers
/// `PrimUpdateFlags.FullUpdate` where every other part's write rides the
/// terse word, and the frame's handlers offer the full one —
/// `apply_rot_look_at`'s non-physical branch and `scene_target_omega`. The
/// recording cannot carry it: the harness holds no viewer and captures no
/// update. The proof is at the frame level through the viewer feed, mirroring
/// the animation replay's attachment case (`object_animation_replay.rs`'s
/// `an_attachment_escalates_the_word_to_the_full_anim_word`): the
/// non-physical `llRotLookAt` rotation write and the `llTargetOmega` spin
/// write each offer exactly one full word, for the addressed part. A handler
/// that offered the terse word, the with-anim word, another part's id, or two
/// words fails here.
#[test]
fn an_attachment_rides_the_writes_as_the_full_word() {
    // The f0 block, past the recording's parts and the frame tests' ids.
    let part = Uuid::from_u128(0x4670_00f6);
    let frame = lookat_frame(vec![vec![lookat_part(
        part, IDENTITY, 0, ACTOR_AT, [0.0; 3], 0, None,
    )]]);
    let local = frame
        .objects
        .local_id_of_uuid(part)
        .expect("the frame holds the part");
    frame.objects.set_attachment(local, 1);
    let feed = lookat_viewer(&frame, Uuid::from_u128(0x4670_00e1));
    // Whatever the arrival queued drains first, so the write's word is the
    // only update the feed holds afterwards.
    while feed.take_update().is_some() {}

    // The non-physical `llRotLookAt` write (11317-11326): the rotation lands
    // on the part and the offer rides the attachment's full word.
    let answer = scene_call_answer(
        &frame,
        SceneCall {
            func: SCENE_ROT_LOOK_AT,
            session: SessionId::Item(Uuid::nil()),
            owner: SceneOwner::Part(part),
            item: None,
            args: SceneArgs {
                rotations: vec![[0.0, 0.0, 0.70710677f32, 0.70710677]],
                floats: vec![1.5, 0.25],
                ..SceneArgs::default()
            },
        },
    );
    assert_eq!(
        answer,
        SceneAnswer::Value(SceneValue::Void),
        "the attachment's rotation write did not answer the pin's shape"
    );
    let Some(ViewerUpdate::Full {
        queued,
        part: offered,
        ..
    }) = feed.take_update()
    else {
        panic!("the attachment's rotation write offered no update to the viewer");
    };
    assert_eq!(queued.local_id, local, "the word named another part");
    assert_eq!(
        offered.uuid, part,
        "the rotation write offered another part"
    );
    assert_eq!(
        queued.flags, FULL_UPDATE,
        "the attachment's rotation write is not the full word"
    );
    assert!(
        !feed.has_updates(),
        "the rotation write offered more than the one word"
    );

    // The `llTargetOmega` write: the spin lands and the offer rides the same
    // full word (`scene_target_omega`'s escalation).
    let answer = scene_call_answer(&frame, omega_call(part, [0.0, 0.0, 1.0], 2.0, 1.0));
    assert_eq!(
        answer,
        SceneAnswer::Value(SceneValue::Void),
        "the attachment's spin write did not answer the pin's shape"
    );
    let Some(ViewerUpdate::Full {
        queued,
        part: offered,
        ..
    }) = feed.take_update()
    else {
        panic!("the attachment's spin write offered no update to the viewer");
    };
    assert_eq!(queued.local_id, local, "the spin's word named another part");
    assert_eq!(offered.uuid, part, "the spin write offered another part");
    assert_eq!(
        queued.flags, FULL_UPDATE,
        "the attachment's spin write is not the full word"
    );
    assert!(
        !feed.has_updates(),
        "the spin write offered more than the one word"
    );
}

/// `llLookAt` on a physics-flagged prim — the row's oracle clause's "each
/// call on a physical and a non-physical prim" combination the recording does
/// not carry: the physical section's five parts run `llRotLookAt`,
/// `llTargetOmega` and `llStopLookAt`, and no `llLookAt`. The combination's
/// shape is the handler's: the levelling rotation computed from the stored
/// group position and rotation reaches the physical branch's arm
/// (`apply_rot_look_at` → `arm_look_at`), and no rotation write happens at
/// all — the recording's `ph-rot` carries the same fact for `llRotLookAt`,
/// its built quarter turn standing through a levelling target. The
/// self-review round's finding names this frame-level proof as the fix when
/// the fixture cannot be re-run in the turn: a recording case would need a
/// `cargo xtask script-oracle generate` re-run over every set, larger than
/// this round, and [docs/found/Q467.md] records the half that stays pending.
/// The target bits are the probe's `identity-east` answer — the levelling
/// quaternion the library answers for the east target from the prim's
/// position — not the raw target and not the identity the part is built at.
#[test]
fn a_lookat_on_a_physical_part_arms_the_levelled_rotation() {
    // The f0 block, past the recording's parts and the frame tests' ids.
    let part = Uuid::from_u128(0x4670_00f9);
    let frame = lookat_frame(vec![vec![lookat_part(
        part,
        IDENTITY,
        LOOKAT_PHYSICS,
        PRIM_AT,
        [0.0; 3],
        0,
        None,
    )]]);

    let answer = scene_call_answer(
        &frame,
        SceneCall {
            func: SCENE_LOOK_AT,
            session: SessionId::Item(Uuid::nil()),
            owner: SceneOwner::Part(part),
            item: None,
            args: SceneArgs {
                vectors: vec![[17.5, 40.0, 23.0]],
                floats: vec![1.5, 0.25],
                ..SceneArgs::default()
            },
        },
    );
    assert_eq!(
        answer,
        SceneAnswer::Value(SceneValue::Void),
        "the physical look-at did not answer the pin's shape"
    );

    let state = read_lookat_state(&frame, part);
    assert!(
        state.look_at.active,
        "the physical look-at did not arm the APID fields"
    );
    assert_eq!(
        state.look_at.target.map(f32::to_bits),
        [0u32, 0x3F35_04F4, 0u32, 0x3F35_04F4],
        "the arm did not hold the levelling quaternion's bits"
    );
    assert_eq!(
        state.look_at.strength.to_bits(),
        1.5f32.to_bits(),
        "the arm's strength is not the call's"
    );
    assert_eq!(
        state.look_at.damping.to_bits(),
        0.25f32.to_bits(),
        "the arm's damping is not the call's"
    );
    assert_eq!(
        state.rotation.map(f32::to_bits),
        IDENTITY.map(f32::to_bits),
        "the physical look-at wrote a rotation the pin's branch never writes"
    );
}

/// One `llTargetOmega` call on the frame's request channel: the axis, the
/// spin rate and the gain, the shape the generated arm sends.
fn omega_call(owner: Uuid, axis: [f32; 3], spinrate: f32, gain: f32) -> SceneCall {
    SceneCall {
        func: SCENE_TARGET_OMEGA,
        session: SessionId::Item(Uuid::nil()),
        owner: SceneOwner::Part(owner),
        item: None,
        args: SceneArgs {
            vectors: vec![axis],
            floats: vec![spinrate, gain],
            ..SceneArgs::default()
        },
    }
}

/// The row's own wire clause — "a non-physical spin is the object update's
/// angular velocity" (TASKS P4.G8.4): the replay reads the stored omega
/// through the test request; this test reads what the viewer's dequeue builds
/// from it, on both words. The plain part's write offers the terse word, and
/// the prim terse block's angular-velocity field — the slice 38..44 — carries
/// the stored spin: 2 on z packs to 33791 where the unwritten zero packs to
/// 32767, and the stored state reads back the exact bits beside it. The field
/// sits where the pin puts it: `CreatePartImprovedTerseBlock`
/// (`LLClientView.cs` 7169 at Pin10) walks the size byte, the local id, the
/// attach point, the state byte, the 12-byte position, the 6-byte velocity,
/// the 6-byte acceleration and the 8-byte rotation before it writes the
/// angular velocity at 7203 — so 39 with the size byte and 38 in Ferroan's
/// 44-byte block, which carries none (`terse::prim_block`, `PRIM_TERSE_LEN`).
/// The packed six bytes are the probe's `pack-omega-stored` case
/// (`tools/lookat-oracle`, which runs the library's own
/// `Vector3.ClampedToShortsBytes`), not a computation over `terse.rs`'s port.
/// The attachment's write offers the full word, and the revised block's
/// motion carries the spin's float bits exactly at 12..15. The order is
/// `CreatePrimUpdateBlock`'s objectdata block's (`LLClientView.cs`
/// 7724-7729: position, velocity, acceleration, the normalized quaternion,
/// then the angular velocity) across the 60 bytes it declares, and the
/// quaternion in it is three floats and not four: `AddNormQuat` writes 12
/// bytes (`LLUDPZeroEncoder.cs` 745-750, a `stackalloc byte[12]` around
/// `Quaternion.ToBytes`), 60 bytes are fifteen floats, so four three-float
/// words precede the omega and it starts at index 12. The spin lands in the
/// offered block because `ApplyAngularVelocity`'s schedule revises the held
/// block, and the dequeue builds from the revision. A write that landed
/// nowhere, a block built from the pre-write part, or an offer on the wrong
/// word fails here.
#[test]
fn the_offered_update_blocks_carry_the_stored_spin() {
    // The f0 block, past the recording's parts and the frame tests' ids: the
    // plain part and the attachment, each in its own group.
    let plain = Uuid::from_u128(0x4670_00f7);
    let worn = Uuid::from_u128(0x4670_00f8);
    let frame = lookat_frame(vec![
        vec![lookat_part(plain, IDENTITY, 0, ACTOR_AT, [0.0; 3], 0, None)],
        vec![lookat_part(worn, IDENTITY, 0, ACTOR_AT, [0.0; 3], 0, None)],
    ]);
    let worn_local = frame
        .objects
        .local_id_of_uuid(worn)
        .expect("the frame holds the attachment");
    frame.objects.set_attachment(worn_local, 1);
    let feed = lookat_viewer(&frame, Uuid::from_u128(0x4670_00e2));
    while feed.take_update().is_some() {}

    // The plain part's spin: 2 on z at a rate of 2 and a gain of 1 — the
    // else branch's axis times the spin rate, the gain out of the product.
    let answer = scene_call_answer(&frame, omega_call(plain, [0.0, 0.0, 1.0], 2.0, 1.0));
    assert_eq!(
        answer,
        SceneAnswer::Value(SceneValue::Void),
        "the plain part's spin did not answer the pin's shape"
    );
    let state = read_lookat_state(&frame, plain);
    assert_eq!(
        state.angular_velocity.map(f32::to_bits),
        [0.0, 0.0, 2.0].map(f32::to_bits),
        "the spin did not store the bits the block must carry"
    );
    let Some(ViewerUpdate::PrimTerse(block)) = feed.take_update() else {
        panic!("the plain part's spin offered no terse block to the viewer");
    };
    let packed = [
        u16::from_le_bytes(block[38..40].try_into().expect("two bytes")),
        u16::from_le_bytes(block[40..42].try_into().expect("two bytes")),
        u16::from_le_bytes(block[42..44].try_into().expect("two bytes")),
    ];
    // The probe's `pack-omega-stored` case: the library's own
    // `ClampedToShortsBytes` at the 64.0 range answers `32767 32767 33791`
    // for (0, 0, 2), and `pack-omega-zero` answers 32767 three times over for
    // the unwritten vector. `terse.rs`'s
    // `clamped_shorts_takes_the_pins_packing_at_its_branches` carries all
    // five of the probe's packing cases. Neither number is computed here.
    assert_eq!(
        packed,
        [32767, 32767, 33791],
        "the terse block's angular-velocity field does not carry the stored spin"
    );

    // The attachment's spin: 3 on z. The full word's block is the revised
    // one, and its motion's angular-velocity triple — the thirteenth to
    // fifteenth floats after position, velocity, acceleration and rotation —
    // carries the stored bits exactly.
    let answer = scene_call_answer(&frame, omega_call(worn, [0.0, 0.0, 1.0], 3.0, 1.0));
    assert_eq!(
        answer,
        SceneAnswer::Value(SceneValue::Void),
        "the attachment's spin did not answer the pin's shape"
    );
    let state = read_lookat_state(&frame, worn);
    assert_eq!(
        state.angular_velocity.map(f32::to_bits),
        [0.0, 0.0, 3.0].map(f32::to_bits),
        "the attachment's spin did not store the bits the block must carry"
    );
    let Some(ViewerUpdate::Full { update, .. }) = feed.take_update() else {
        panic!("the attachment's spin offered no full update to the viewer");
    };
    let block = update
        .as_ref()
        .as_ref()
        .expect("the attachment's full update did not build")
        .block_for(Uuid::nil());
    let floats: Vec<f32> = block
        .object_data
        .as_chunks::<4>()
        .0
        .iter()
        .map(|chunk| f32::from_le_bytes(*chunk))
        .collect();
    assert_eq!(
        floats[12..15]
            .iter()
            .map(|value| value.to_bits())
            .collect::<Vec<u32>>(),
        vec![0.0f32, 0.0, 3.0]
            .into_iter()
            .map(f32::to_bits)
            .collect::<Vec<u32>>(),
        "the full block's motion does not carry the stored spin's bits"
    );
}

/// The pin's no-change gates hold a repeated identical write. Both of this
/// row's two write paths skip the store and the offer when the value the call
/// computes equals the part's stored one: `UpdateAngularVelocity`
/// (`SceneObjectPart.cs` 1076-1084) guards `ApplyAngularVelocity` (1089-1094)
/// — the store plus `ScheduleTerseUpdate` plus the group-changed mark — with
/// `m_angularVelocity.NotEqual(avel)` at 1081, and the non-physical
/// `llRotLookAt` branch (`LSLSystemAPI.cs` 11317-11326) reaches the part's
/// `UpdateRotation` (5188-5199), root through `UpdateGroupRotationR`
/// (`SceneObjectGroup.cs` 5973-5976) and child directly, whose
/// `rot.NotEqual(RotationOffset)` guard at 5190 skips the same pair. Ferroan
/// models both gates: the omega comparison in `scene_target_omega` and the
/// early return in `stored_scene::script_update_rotation`. The recording
/// cannot carry the skip — the harness holds no viewer, so it captures no
/// update, and every recorded part is called once, so a re-store of an
/// identical value is indistinguishable in the stored state; the feed's
/// silence is the only observable. This test drives each write twice and
/// asserts the second call answers the pin's void, leaves the stored bits
/// standing and puts nothing on the viewer feed, after the first call's word
/// has been taken — the first call's offer keeps the feed's silence from
/// passing for a dead feed. Deleting either gate reddens the half's
/// `has_updates` assertion.
#[test]
fn a_repeated_identical_write_offers_nothing() {
    // The fa block, past the recording's parts and the frame tests' ids.
    let part = Uuid::from_u128(0x4670_00fa);
    let frame = lookat_frame(vec![vec![lookat_part(
        part, Z90_BUILT, 0, ACTOR_AT, [0.0; 3], 0, None,
    )]]);
    let feed = lookat_viewer(&frame, Uuid::from_u128(0x4670_00e3));
    while feed.take_update().is_some() {}

    // The rotation half: the identity write, twice. The target is exactly
    // normalized — the dot sums to one and the divide is by one — so the
    // second call's raw argument equals the stored bits the first call wrote,
    // the comparison the pin's gate at 5190 makes.
    let rot_call = || SceneCall {
        func: SCENE_ROT_LOOK_AT,
        session: SessionId::Item(Uuid::nil()),
        owner: SceneOwner::Part(part),
        item: None,
        args: SceneArgs {
            rotations: vec![IDENTITY],
            floats: vec![1.5, 0.25],
            ..SceneArgs::default()
        },
    };
    let answer = scene_call_answer(&frame, rot_call());
    assert_eq!(
        answer,
        SceneAnswer::Value(SceneValue::Void),
        "the first rotation write did not answer the pin's shape"
    );
    let state = read_lookat_state(&frame, part);
    assert_eq!(
        state.rotation.map(f32::to_bits),
        IDENTITY.map(f32::to_bits),
        "the first rotation write did not store the target"
    );
    assert!(
        matches!(feed.take_update(), Some(ViewerUpdate::PrimTerse(_))),
        "the first rotation write offered no terse word"
    );
    let answer = scene_call_answer(&frame, rot_call());
    assert_eq!(
        answer,
        SceneAnswer::Value(SceneValue::Void),
        "the repeated rotation write did not answer the pin's shape"
    );
    let state = read_lookat_state(&frame, part);
    assert_eq!(
        state.rotation.map(f32::to_bits),
        IDENTITY.map(f32::to_bits),
        "the repeated rotation write moved the stored bits"
    );
    assert!(
        !feed.has_updates(),
        "the repeated identical rotation offered a word the pin's NotEqual gate never schedules"
    );

    // The omega half: the same spin twice. The else branch's axis times the
    // spin rate at gain 1 is (0, 0, 2) exactly, so the second call's computed
    // omega equals the stored one component for component — the comparison
    // the pin's gate at 1081 makes.
    let answer = scene_call_answer(&frame, omega_call(part, [0.0, 0.0, 1.0], 2.0, 1.0));
    assert_eq!(
        answer,
        SceneAnswer::Value(SceneValue::Void),
        "the first spin did not answer the pin's shape"
    );
    let state = read_lookat_state(&frame, part);
    assert_eq!(
        state.angular_velocity.map(f32::to_bits),
        [0.0f32, 0.0, 2.0].map(f32::to_bits),
        "the first spin did not store the else branch's product"
    );
    assert!(
        matches!(feed.take_update(), Some(ViewerUpdate::PrimTerse(_))),
        "the first spin offered no terse word"
    );
    let answer = scene_call_answer(&frame, omega_call(part, [0.0, 0.0, 1.0], 2.0, 1.0));
    assert_eq!(
        answer,
        SceneAnswer::Value(SceneValue::Void),
        "the repeated spin did not answer the pin's shape"
    );
    let state = read_lookat_state(&frame, part);
    assert_eq!(
        state.angular_velocity.map(f32::to_bits),
        [0.0f32, 0.0, 2.0].map(f32::to_bits),
        "the repeated spin moved the stored bits"
    );
    assert!(
        !feed.has_updates(),
        "the repeated identical spin offered a word the pin's NotEqual gate never schedules"
    );
}

/// One scene call on the frame's request channel — the bridge's own shape
/// (`FrameBridge::deliver`) — and the answer the frame's loop gave.
fn scene_call_answer(frame: &TerrainFrame, call: SceneCall) -> SceneAnswer {
    let (tx, rx) = mpsc::channel();
    frame
        .request(Request::ScriptScene { call, reply: tx })
        .expect("the frame is running");
    rx.recv_timeout(LOOKAT_WAIT)
        .expect("the frame did not answer")
}

// ── The scripts ───────────────────────────────────────────────────────────────

const LA_NORTH: &str = include_str!("../../../../../fixtures/script-oracle/lookat-la-north.lsl");
const LA_DOWN: &str = include_str!("../../../../../fixtures/script-oracle/lookat-la-down.lsl");
const LA_UP: &str = include_str!("../../../../../fixtures/script-oracle/lookat-la-up.lsl");
const LA_EPS: &str = include_str!("../../../../../fixtures/script-oracle/lookat-la-eps.lsl");
const LA_EPS_EDGE: &str =
    include_str!("../../../../../fixtures/script-oracle/lookat-la-eps-edge.lsl");
const LA_FAR: &str = include_str!("../../../../../fixtures/script-oracle/lookat-la-far.lsl");
const RL_ROT: &str = include_str!("../../../../../fixtures/script-oracle/lookat-rl-rot.lsl");
const STOP_NOOP: &str = include_str!("../../../../../fixtures/script-oracle/lookat-stop-noop.lsl");
const OM_BASIC: &str = include_str!("../../../../../fixtures/script-oracle/lookat-om-basic.lsl");
const OM_NONUNIT: &str =
    include_str!("../../../../../fixtures/script-oracle/lookat-om-nonunit.lsl");
const OM_GAIN0: &str = include_str!("../../../../../fixtures/script-oracle/lookat-om-gain0.lsl");
const OM_NEG: &str = include_str!("../../../../../fixtures/script-oracle/lookat-om-neg.lsl");
const OM_NAN: &str = include_str!("../../../../../fixtures/script-oracle/lookat-om-nan.lsl");
const OM_INF: &str = include_str!("../../../../../fixtures/script-oracle/lookat-om-inf.lsl");
const PH_ARM: &str = include_str!("../../../../../fixtures/script-oracle/lookat-ph-arm.lsl");
const PH_WEAK: &str = include_str!("../../../../../fixtures/script-oracle/lookat-ph-weak.lsl");
const PH_OM: &str = include_str!("../../../../../fixtures/script-oracle/lookat-ph-om.lsl");
const PH_STOP: &str = include_str!("../../../../../fixtures/script-oracle/lookat-ph-stop.lsl");
const PH_ROT: &str = include_str!("../../../../../fixtures/script-oracle/lookat-ph-rot.lsl");
const PH_LA_CHAIN: &str =
    include_str!("../../../../../fixtures/script-oracle/lookat-ph-la-chain.lsl");
const PH_LA_DOWN: &str =
    include_str!("../../../../../fixtures/script-oracle/lookat-ph-la-down.lsl");
const PM_OM: &str = include_str!("../../../../../fixtures/script-oracle/lookat-pm-om.lsl");
const LS_ROT: &str = include_str!("../../../../../fixtures/script-oracle/lookat-ls-rot.lsl");
const LS_OMEGA: &str = include_str!("../../../../../fixtures/script-oracle/lookat-ls-omega.lsl");
const LS_LOOKAT: &str = include_str!("../../../../../fixtures/script-oracle/lookat-ls-lookat.lsl");

/// The tool's input script for one recorded key: the source the recording's
/// script line hashes and the replay drives through the region-start path.
fn lookat_source(key: &str) -> &'static str {
    match key {
        "la-north" => LA_NORTH,
        "la-down" => LA_DOWN,
        "la-up" => LA_UP,
        "la-eps" => LA_EPS,
        "la-eps-edge" => LA_EPS_EDGE,
        "la-far" => LA_FAR,
        "rl-rot" => RL_ROT,
        "stop-noop" => STOP_NOOP,
        "om-basic" => OM_BASIC,
        "om-nonunit" => OM_NONUNIT,
        "om-gain0" => OM_GAIN0,
        "om-neg" => OM_NEG,
        "om-nan" => OM_NAN,
        "om-inf" => OM_INF,
        "ph-arm" => PH_ARM,
        "ph-weak" => PH_WEAK,
        "ph-om" => PH_OM,
        "ph-stop" => PH_STOP,
        "ph-rot" => PH_ROT,
        "ph-la-chain" => PH_LA_CHAIN,
        "ph-la-down" => PH_LA_DOWN,
        "pm-om" => PM_OM,
        "ls-rot" => LS_ROT,
        "ls-omega" => LS_OMEGA,
        "ls-lookat" => LS_LOOKAT,
        other => panic!("the recording holds no script for {other}"),
    }
}

// ── The parse helpers ─────────────────────────────────────────────────────────

fn parse_uuid(word: &str) -> Uuid {
    Uuid::parse_str(word)
        .unwrap_or_else(|error| panic!("a recorded uuid is not one: {word}: {error}"))
}

fn parse_flags<'a>(words: &mut impl Iterator<Item = &'a str>, what: &str) -> (u32, u32, u32) {
    let mut bits = (u32::MAX, u32::MAX, u32::MAX);
    for (index, word) in words.enumerate() {
        let (prefix, slot) = match index {
            0 => ("physics=", &mut bits.0),
            1 => ("phantom=", &mut bits.1),
            2 => ("volume=", &mut bits.2),
            _ => panic!("a {what} line has extra words"),
        };
        *slot = word
            .strip_prefix(prefix)
            .unwrap_or_else(|| panic!("a {what} word is not {prefix}0 or {prefix}1: {word}"))
            .parse()
            .unwrap_or_else(|error| panic!("a {what} flag is not a bit: {word}: {error}"));
    }
    assert!(
        bits.0 != u32::MAX && bits.1 != u32::MAX && bits.2 != u32::MAX,
        "a {what} line holds fewer than three flags"
    );
    bits
}

fn parse_quat_bits<'a>(words: &mut impl Iterator<Item = &'a str>, what: &str) -> [u32; 4] {
    let mut bits = [0u32; 4];
    for (index, slot) in bits.iter_mut().enumerate() {
        let word = words
            .next()
            .unwrap_or_else(|| panic!("a {what} line has no component {index}"));
        *slot = hex_bits(word, what);
    }
    assert!(words.next().is_none(), "a {what} line has extra words");
    bits
}

fn parse_vec_bits<'a>(words: &mut impl Iterator<Item = &'a str>, what: &str) -> [u32; 3] {
    let mut bits = [0u32; 3];
    for (index, slot) in bits.iter_mut().enumerate() {
        let word = words
            .next()
            .unwrap_or_else(|| panic!("a {what} line has no component {index}"));
        *slot = hex_bits(word, what);
    }
    assert!(words.next().is_none(), "a {what} line has extra words");
    bits
}

/// One lookat line's arm: the active flag, the four target components (the
/// first right after `target=`, the other three bare hex words after it, as
/// the tool's `LookAtQuatHex` writes them) and the two field values.
fn parse_arm<'a>(words: &mut impl Iterator<Item = &'a str>) -> LookAtArmRec {
    let mut active = None;
    let mut target: Option<[u32; 4]> = None;
    let mut target_words: Vec<&str> = Vec::new();
    let mut strength = None;
    let mut damping = None;
    for word in words {
        if let Some(value) = word.strip_prefix("active=") {
            active = Some(match value {
                "true" => true,
                "false" => false,
                other => panic!("a lookat active is not true or false: {other}"),
            });
        } else if let Some(value) = word.strip_prefix("target=") {
            target_words.push(value);
        } else if let Some(value) = word.strip_prefix("strength=") {
            assert!(
                target_words.len() == 4,
                "a lookat strength arrived with {} target components",
                target_words.len()
            );
            strength = Some(hex_bits(value, "lookat strength"));
        } else if let Some(value) = word.strip_prefix("damping=") {
            damping = Some(hex_bits(value, "lookat damping"));
        } else {
            // A bare hex word: a target component after the first.
            assert!(
                target.is_none(),
                "a lookat line holds a word after the arm: {word}"
            );
            target_words.push(word);
            assert!(
                target_words.len() <= 4,
                "a lookat line holds more than four target components"
            );
            if target_words.len() == 4 {
                target = Some([
                    hex_bits(target_words[0], "lookat target"),
                    hex_bits(target_words[1], "lookat target"),
                    hex_bits(target_words[2], "lookat target"),
                    hex_bits(target_words[3], "lookat target"),
                ]);
            }
        }
    }
    LookAtArmRec {
        active: active.expect("a lookat line has no active"),
        target: target.expect("a lookat line has no target"),
        strength: strength.expect("a lookat line has no strength"),
        damping: damping.expect("a lookat line has no damping"),
    }
}

/// One recorded float word as the bits it carries: the tool writes the float's
/// little-endian bytes (`BitConverter.GetBytes`, the stored-arrival reading's
/// spelling), so the word is read back as those four bytes in order, not as a
/// big-endian integer - `1.0` reads as the bits `0x3f800000` from `0000803f`.
fn hex_bits(word: &str, what: &str) -> u32 {
    assert_eq!(
        word.len(),
        8,
        "a {what} component is not 8 hex digits: {word}"
    );
    let mut bytes = [0u8; 4];
    for (index, byte) in bytes.iter_mut().enumerate() {
        *byte = u8::from_str_radix(&word[2 * index..2 * index + 2], 16)
            .unwrap_or_else(|error| panic!("a {what} component is not hex: {word}: {error}"));
    }
    u32::from_le_bytes(bytes)
}

/// Bits as hex words, for a failure message: each word spelled as the
/// recording spells it, the float's little-endian bytes, so the message can be
/// grepped against lookat.txt.
fn hexes(bits: &[u32]) -> String {
    bits.iter()
        .map(|bit| {
            let bytes = bit.to_le_bytes();
            format!(
                "{:02x}{:02x}{:02x}{:02x}",
                bytes[0], bytes[1], bytes[2], bytes[3]
            )
        })
        .collect::<Vec<_>>()
        .join(" ")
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

fn lookat_sha256(bytes: &[u8]) -> String {
    use sha2::{Digest, Sha256};
    Sha256::digest(bytes)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}
