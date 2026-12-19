// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT

//! Q476's animation recording against the pin:
//! `fixtures/script-oracle/animation.txt`, written by `tools/script-oracle`
//! from a real Phlox engine on the Tranquillity pin, replayed here on the
//! Ferroan frame through the region-start path — the entry the production
//! region start runs and the entry the bridge's part owner serves (D39: the
//! frame owns the scene state, and the script thread blocks for the answer
//! while this frame thread answers its own request loop).
//!
//! The recording holds six sections, one per grant state of the script's own
//! inventory item: fresh, mask-no-granter, noted, trigger, override and
//! granted. The same script runs under all six, so the sections' answers
//! tell the six grant states apart by name — the granter-zero check before
//! the mask check (a mask-only implementation plays in mask-no-granter), the
//! trigger bit before the override trio (a bit-confused implementation runs
//! the trio in trigger and refuses it in override), the name resolutions in
//! both orders, and the presence gates. Beside them the recording runs the
//! pin's `UUID.TryParse` acceptance through the four handlers that parse the
//! key text a script's call crossed with — the two reads, the stop form and
//! the override set — over two fixed tables of spellings (the built-in's own
//! text and the granter's id), so a handler port diverging from the pin at
//! any spelling the tables carry fails the compare: the accepted forms'
//! ga/gl/sp/ovrp lines and the refused forms' empty answers. Every
//! channel-0 say is the pin's exact text, so an answer off by a case, a
//! hyphen or a table row fails the compare byte for byte; the DEBUG_CHANNEL
//! shouts the pin makes where Ferroan's bridge carries none are recorded as
//! `error` lines and held here as each section's expected count, as the
//! gltf replay's are.
//!
//! The recording's `anim` lines carry the presence's animator entries — the
//! ids and object ids the script's calls left, the default first — and the
//! `ovr` lines the override map it left; the replay reads both back through
//! the frame's own test-only request and compares. The script's last act is
//! a start of the inventory animation, so the two granted sections hold an
//! entry whose object id is the part's, and the silent four hold the default
//! alone, whose object id is the zero UUID.
//!
//! The recording's head carries the pin loader's own animation table: 135
//! `tbl` lines — every name `AnimsUUIDbyName` holds, in name order, with the
//! id it answers — and the tie test compares Ferroan's copy to them row for
//! row through both public lookups, so a mistranscribed name or id fails
//! even though the sections' runs resolve only a handful of built-ins.
//!
//! The head carries the four inventory-type values beside those rows —
//! `atype animation`, `atype lsltext`, `itype animation` and `itype lsl`,
//! read from the OpenMetaverse assembly the harness links — and the stored
//! rows take every column but their ids from these values, so a gate
//! constant mistranscribed on either side of the port writes a row the
//! recorded answers do not match instead of passing every section.
//!
//! The rules the recording cannot carry are tested beside the replay: the
//! child granter's silence and the root's answer once the flag drops, the
//! gone part, the rezzed drive's null item and an item the part does not
//! hold, the zero granter under the trigger bit, and the end-to-end viewer
//! proof — a script-started animation riding the region's real
//! `AvatarAnimation` pack path with the part as its object id.

use super::*;
use ferroan_scripting::{RanEvent, RegionNote, SceneArgs, SessionId};

/// The pin the recording is of (REFERENCES.md, `OpenSim-Tranquillity`).
const ANIM_PIN: &str = "7dbaf74dd6d4c520d31875b7e37a31fade29323a";

/// The longest the replay waits for the frame's say note or a direct call's
/// answer. The start answer itself is the region start's own wait; the note
/// rides the same channel. It is also the whole bound on a start's drain:
/// every later drive's note has to arrive inside it, since a slow host splits
/// one start over several drives (`script.region-start-slices`).
const ANIM_WAIT: Duration = Duration::from_secs(30);

/// The script item's id in the replay's stored part. The recording carries
/// none: the pin's rez posts a random item id (the tool's `RezScriptInto`),
/// and nothing in the answers depends on it — the grant hangs off it, and
/// the replay writes the section's recorded grant onto the row under this
/// id, so the compare runs under the state the pin ran.
const ANIM_SCRIPT_ITEM: u128 = 0x476_0011;

/// The inventory animation's item id in the stored part — the replay's own,
/// distinct from the asset id the recording carries.
const ANIM_WAVE_ITEM: u128 = 0x476_0021;

/// An owner no stored part carries: the pin's null host.
const ANIM_GONE_OWNER: u128 = 0x476_0099;
/// An item the stored part does not hold: the pin's null item.
const ANIM_UNKNOWN_ITEM: u128 = 0x476_0077;
/// The decoy collision's item and asset ids: an inventory animation named
/// like a built-in, which only the resolution-order test below holds.
const ANIM_DECOY_ITEM: u128 = 0x476_0022;
const ANIM_DECOY_ASSET: u128 = 0x476_0004;

/// The section names, in recording order.
const ANIM_SECTIONS: [&str; 6] = [
    "fresh",
    "mask-no-granter",
    "noted",
    "trigger",
    "override",
    "granted",
];

/// The channel-0 say counts each section's run must hold: the script's
/// eleven fixed says (the two reads, the two key-form reads, the eight
/// override reads and done), seven dump headers — the six list dumps and
/// the entry-type probe dump — and one line per list entry: the probe's
/// ten fixed texts in every section, the silent four's six lists all
/// holding the default alone — thirty-four; the two granted sections' hold
/// the started animations too (list1 two, list2 four) — thirty-eight. The
/// three acceptance loops add theirs beside: the reads' twenty-two in every
/// section (nine ga lines, four accepted gl dumps of two lines and five
/// refused gl dumps of one), the stop loop's twenty in the four sections
/// whose gate refuses it (ten one-entry dumps) and twenty-five in the two
/// it passes (five one-entry and five two-entry dumps), and the override
/// loop's ten ovrp reads — eighty-six in the silent sections, ninety-five
/// in the granted. The recorder asserts the same counts at record time;
/// these pin the recording's own shape here.
const ANIM_SAYS: [usize; 6] = [86, 86, 86, 95, 86, 95];

/// The DEBUG_CHANNEL shout counts each section's run must hold: the override
/// trio's refusals — eight gets, eight sets and two resets — wherever the
/// gate refuses them, the acceptance loops' three calls per spelling refused
/// the same way (thirty more in the noted section's forty-eight and the
/// trigger's fifty), the two starts' "Could not find animation" where the
/// gate passed but the name resolved to nothing (the trigger section's
/// twenty), and the set's not-found refusal where the trio runs but the
/// name resolves to nothing — the trio's one beside the probe loop's five
/// refused spellings in the override and granted sections' six and eight.
/// Ferroan's bridge carries no shout — the found notes record each text —
/// so these are the recording's counts held as the expectation, never a
/// Ferroan output compared against.
const ANIM_ERRORS: [usize; 6] = [0, 0, 48, 50, 6, 8];

/// The loader's table row count: the names `AnimsUUIDbyName` holds at the
/// pin — `data/avataranimations.xml` carries 135 entries, and every one is a
/// row of this row's table. The tie below compares each against Ferroan's
/// copy through the two lookups; the table's own shape (the count again,
/// unique names and ids, name order) is the crate's unit test's.
const ANIM_TABLE_ROWS: usize = 135;

/// One recorded section: the ties the run's answers hang off, the says and
/// shouts in order, the animator entries and overrides the run left, and the
/// queue. The part's owner and position and the section's script hash are
/// checked in the parse and not kept: the hash tie is the line's own compare,
/// and neither the owner nor the position enters an answer.
struct AnimSection {
    name: String,
    part: Uuid,
    granter: Uuid,
    granter_at: [f32; 3],
    grant_granter: Uuid,
    grant_mask: i32,
    wave_asset: Uuid,
    wave_name: String,
    says: Vec<Vec<u8>>,
    errors: Vec<Vec<u8>>,
    anims: Vec<(Uuid, Uuid)>,
    overrides: Vec<(String, Uuid)>,
    queue: Option<usize>,
}

/// The recording and its script input, every tie checked: the digest over
/// the recording, the pin, the engine, the script hash per section, the
/// loader's table rows, the head's four inventory-type values, and the
/// shape — six sections in the order the oracle runs them, each with its
/// say and shout counts, an empty queue, and the animator and override
/// states the script's last acts leave.
struct AnimRecording {
    script: &'static str,
    table: Vec<(String, Uuid)>,
    atype_animation: i32,
    atype_lsl_text: i32,
    itype_animation: i32,
    itype_lsl: i32,
    sections: Vec<AnimSection>,
}

impl AnimRecording {
    fn section(&self, name: &str) -> &AnimSection {
        self.sections
            .iter()
            .find(|section| section.name == name)
            .unwrap_or_else(|| panic!("the recording holds no {name} section"))
    }
}

fn anim_recording() -> AnimRecording {
    let text = include_str!("../../../../../fixtures/script-oracle/animation.txt");
    let digest = include_str!("../../../../../fixtures/script-oracle/animation.sha256");
    assert_eq!(
        anim_sha256(text.as_bytes()),
        digest.trim(),
        "the digest does not cover the recording"
    );
    let script = include_str!("../../../../../fixtures/script-oracle/animation.lsl");
    let script_hash = anim_sha256(script.as_bytes());

    let mut sections: Vec<AnimSection> = Vec::new();
    let mut table: Vec<(String, Uuid)> = Vec::new();
    let mut atype_animation: Option<i32> = None;
    let mut atype_lsl_text: Option<i32> = None;
    let mut itype_animation: Option<i32> = None;
    let mut itype_lsl: Option<i32> = None;
    for line in text.lines() {
        let mut words = line.split(' ');
        match words.next() {
            Some("pin") => {
                assert_eq!(
                    words.next(),
                    Some(ANIM_PIN),
                    "animation.txt is not the recording at the pin"
                );
                assert!(words.next().is_none(), "a pin line has extra words");
            }
            Some("tbl") => {
                let name = words
                    .next()
                    .unwrap_or_else(|| panic!("a tbl line has no name"));
                let animation = anim_uuid(&mut words, "a tbl line");
                assert!(words.next().is_none(), "a tbl line has extra words");
                table.push((name.to_owned(), animation));
            }
            Some(prefix @ ("atype" | "itype")) => {
                let kind = words
                    .next()
                    .unwrap_or_else(|| panic!("an {prefix} line has no enum name"));
                let value = words
                    .next()
                    .unwrap_or_else(|| panic!("an {prefix} line has no value"));
                let value: i32 = value.parse().unwrap_or_else(|error| {
                    panic!("an {prefix} value is not a number: {value}: {error}")
                });
                assert!(words.next().is_none(), "an {prefix} line has extra words");
                match (prefix, kind) {
                    ("atype", "animation") => {
                        assert!(
                            atype_animation.is_none(),
                            "the recording holds two atype animation lines"
                        );
                        atype_animation = Some(value);
                    }
                    ("atype", "lsltext") => {
                        assert!(
                            atype_lsl_text.is_none(),
                            "the recording holds two atype lsltext lines"
                        );
                        atype_lsl_text = Some(value);
                    }
                    ("itype", "animation") => {
                        assert!(
                            itype_animation.is_none(),
                            "the recording holds two itype animation lines"
                        );
                        itype_animation = Some(value);
                    }
                    ("itype", "lsl") => {
                        assert!(
                            itype_lsl.is_none(),
                            "the recording holds two itype lsl lines"
                        );
                        itype_lsl = Some(value);
                    }
                    (_, other) => panic!("the recording holds an unknown {prefix} {other}"),
                }
            }
            Some("section") => {
                let name = words
                    .next()
                    .unwrap_or_else(|| panic!("a section line has no name"));
                assert!(words.next().is_none(), "a section line has extra words");
                sections.push(AnimSection {
                    name: name.to_owned(),
                    part: Uuid::nil(),
                    granter: Uuid::nil(),
                    granter_at: [0.0; 3],
                    grant_granter: Uuid::nil(),
                    grant_mask: 0,
                    wave_asset: Uuid::nil(),
                    wave_name: String::new(),
                    says: Vec::new(),
                    errors: Vec::new(),
                    anims: Vec::new(),
                    overrides: Vec::new(),
                    queue: None,
                });
            }
            Some("engine") => {
                assert_eq!(
                    words.next(),
                    Some("InWorldz.Phlox"),
                    "animation.txt was not recorded on the pinned Phlox engine"
                );
                assert!(words.next().is_none(), "an engine line has extra words");
            }
            Some("script") => {
                let hash = words
                    .next()
                    .unwrap_or_else(|| panic!("a script line has no hash"));
                assert_eq!(
                    hash, script_hash,
                    "an animation.txt section is not the recording of animation.lsl"
                );
                assert!(words.next().is_none(), "a script line has extra words");
            }
            Some("part") => {
                let section = current_anim_section(&mut sections);
                section.part = anim_uuid(&mut words, "a part line");
                assert_eq!(words.next(), Some("owner"), "a part line has no owner");
                anim_uuid(&mut words, "a part line");
                assert_eq!(words.next(), Some("at"), "a part line has no position");
                anim_triple(&mut words, "a part line");
            }
            Some("granter") => {
                let section = current_anim_section(&mut sections);
                section.granter = anim_uuid(&mut words, "a granter line");
                assert_eq!(words.next(), Some("at"), "a granter line has no position");
                section.granter_at = anim_triple(&mut words, "a granter line");
            }
            Some("grant") => {
                let section = current_anim_section(&mut sections);
                section.grant_granter = anim_uuid(&mut words, "a grant line");
                let mask = words
                    .next()
                    .unwrap_or_else(|| panic!("a grant line has no mask"));
                section.grant_mask = mask.parse().unwrap_or_else(|error| {
                    panic!("a grant mask is not a number: {mask}: {error}")
                });
                assert!(words.next().is_none(), "a grant line has extra words");
            }
            Some("anim-item") => {
                let section = current_anim_section(&mut sections);
                section.wave_asset = anim_uuid(&mut words, "an anim-item line");
                let name = words
                    .next()
                    .unwrap_or_else(|| panic!("an anim-item line has no name"));
                section.wave_name = name.to_owned();
                assert!(words.next().is_none(), "an anim-item line has extra words");
            }
            Some("said") => {
                let channel: i32 = words
                    .next()
                    .expect("a said line has no channel")
                    .parse()
                    .expect("the said channel is a number");
                let bytes = anim_hex_decode(words.next().expect("a said line has no hex"));
                assert!(words.next().is_none(), "a said line has extra words");
                assert_eq!(channel, 0, "the recording holds a say on channel {channel}");
                current_anim_section(&mut sections).says.push(bytes);
            }
            Some("error") => {
                let bytes = anim_hex_decode(words.next().expect("an error line has no hex"));
                assert!(words.next().is_none(), "an error line has extra words");
                current_anim_section(&mut sections).errors.push(bytes);
            }
            Some("anim") => {
                let section = current_anim_section(&mut sections);
                let animation = anim_uuid(&mut words, "an anim line");
                let object = anim_uuid(&mut words, "an anim line");
                assert!(words.next().is_none(), "an anim line has extra words");
                section.anims.push((animation, object));
            }
            Some("ovr") => {
                let section = current_anim_section(&mut sections);
                let state = words
                    .next()
                    .unwrap_or_else(|| panic!("an ovr line has no state"));
                let animation = anim_uuid(&mut words, "an ovr line");
                assert!(words.next().is_none(), "an ovr line has extra words");
                section.overrides.push((state.to_owned(), animation));
            }
            Some("queue") => {
                let count: usize = words
                    .next()
                    .expect("a queue line has no count")
                    .parse()
                    .expect("the queue count is a number");
                assert!(words.next().is_none(), "a queue line has extra words");
                current_anim_section(&mut sections).queue = Some(count);
            }
            _ => panic!("unknown line in animation.txt: {line}"),
        }
    }

    assert_eq!(
        sections.len(),
        ANIM_SECTIONS.len(),
        "the recording holds {} sections",
        sections.len()
    );
    let names: Vec<&str> = sections.iter().map(|s| s.name.as_str()).collect();
    assert_eq!(
        names, ANIM_SECTIONS,
        "the recording's sections are not the six grant states"
    );
    for (index, section) in sections.iter().enumerate() {
        assert_eq!(
            section.says.len(),
            ANIM_SAYS[index],
            "the {} section recorded {} says, not {}",
            section.name,
            section.says.len(),
            ANIM_SAYS[index]
        );
        assert_eq!(
            section.errors.len(),
            ANIM_ERRORS[index],
            "the {} section recorded {} shouts, not {}",
            section.name,
            section.errors.len(),
            ANIM_ERRORS[index]
        );
        assert_eq!(
            section.queue,
            Some(0),
            "the {} section left events in the queue",
            section.name
        );
        // The animator entries: the default alone in the silent four, and
        // the default plus the script's animation — the part as its object
        // id, the wave's asset as its id — in the two granted sections. The
        // sequence numbers are time-based on both servers and recorded
        // nowhere, on either side.
        let granted = matches!(section.name.as_str(), "trigger" | "granted");
        if granted {
            assert_eq!(
                section.anims.len(),
                2,
                "the {} section holds {} animator entries, not two",
                section.name,
                section.anims.len()
            );
            assert_eq!(
                section.anims[1],
                (section.wave_asset, section.part),
                "the {} section's scripted entry is not the wave under the part",
                section.name
            );
        } else {
            assert_eq!(
                section.anims.len(),
                1,
                "the {} section holds {} animator entries, not the default alone",
                section.name,
                section.anims.len()
            );
        }
        assert_eq!(
            section.anims[0].1,
            Uuid::nil(),
            "the {} section's default entry carries an object id",
            section.name
        );
        // The override map: nothing in the four sections whose gate refuses
        // the trio, and the two states the script sets after the ALL reset
        // in the two it runs — CROUCH then WALK, the recording's sorted
        // order.
        match section.name.as_str() {
            "override" | "granted" => {
                let states: Vec<&str> = section
                    .overrides
                    .iter()
                    .map(|(state, _)| state.as_str())
                    .collect();
                assert_eq!(
                    states,
                    ["CROUCH", "WALK"],
                    "the {} section's override map is not the two final states",
                    section.name
                );
                assert!(
                    section.overrides.iter().all(|(_, id)| !id.is_nil()),
                    "the {} section holds a nil override",
                    section.name
                );
            }
            _ => assert!(
                section.overrides.is_empty(),
                "the {} section holds overrides its gate refuses",
                section.name
            ),
        }
    }
    assert_eq!(
        table.len(),
        ANIM_TABLE_ROWS,
        "the recording's table is not the loader's whole set"
    );
    AnimRecording {
        script,
        table,
        atype_animation: atype_animation.expect("the recording carries no atype animation line"),
        atype_lsl_text: atype_lsl_text.expect("the recording carries no atype lsltext line"),
        itype_animation: itype_animation.expect("the recording carries no itype animation line"),
        itype_lsl: itype_lsl.expect("the recording carries no itype lsl line"),
        sections,
    }
}

/// The section the parse is filling: every line but `pin` and the head's
/// `tbl` and type rows belongs to the section above it, and any other line
/// before a section fails the test.
fn current_anim_section(sections: &mut [AnimSection]) -> &mut AnimSection {
    sections
        .last_mut()
        .expect("an animation.txt line before any section")
}

/// One stored part for the replay: the recorded part under the recorded
/// uuid, holding the script item under the replay's own id with the
/// section's recorded grant, and the inventory animation under the recorded
/// asset and name. Every type column takes the recording's head value — the
/// two the gates compare and the two the pin's rig writes beside them — and
/// the ids are the replay's own because the recording carries none (the
/// pin's rez posts random item ids); nothing else here restates a pin value.
fn anim_part(section: &AnimSection, recording: &AnimRecording) -> ObjectPart {
    let mut part = crate::xml::blank_part();
    part.uuid = section.part;
    let mut script = crate::xml::blank_item(1);
    script.item_id = Uuid::from_u128(ANIM_SCRIPT_ITEM);
    script.inv_type = recording.itype_lsl;
    script.asset_type = recording.atype_lsl_text;
    script.running = true;
    script.perms_granter = section.grant_granter;
    script.perms_mask = section.grant_mask;
    part.items.push(script);
    let mut wave = crate::xml::blank_item(1);
    wave.item_id = Uuid::from_u128(ANIM_WAVE_ITEM);
    wave.asset_id = section.wave_asset;
    wave.name = section.wave_name.clone();
    wave.inv_type = recording.itype_animation;
    wave.asset_type = recording.atype_animation;
    part.items.push(wave);
    part
}

/// A frame holding one group with the given parts, as the scale replay's.
fn anim_frame(parts: Vec<ObjectPart>) -> TerrainFrame {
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

/// The region start of the section's script through the frame: the answer's
/// says and the whole run's, as the scale replay's start.
///
/// The answer carries the first drive's says, and a drive is bounded — eight
/// windows of interpreter work on the engine's work clock,
/// `script.region-start-slices` (docs/LIMITS.md), work-bounded since Q630a —
/// so a start whose work outruns the drive's budget stops with `state_entry`
/// still in flight on any host, and the session goes back to the script
/// thread's run queue, which drives it to the end on its own passes. The
/// recording's script is the heaviest run in the replays, so this waits for
/// the run to end rather than reading the first drive as the whole start: the
/// sink carries every drive's says, and the run ends with the `state_entry`
/// completion in a [`RegionNote::Ran`]. The script's start is its
/// `state_entry` alone — no `changed` handler, no timer, no posted event — so
/// the drive that completes the handler is the drive that finishes, and every
/// drive hands its says before its ran list, which leaves the run whole by
/// the time the completion arrives. The frame's held-session readout is not
/// the signal here: asking the frame for it blocks the frame thread on the
/// script thread, which a drive in flight is blocking on the frame for the
/// scene call it makes.
fn start_anim_script(
    frame: &TerrainFrame,
    part: Uuid,
    source: &str,
) -> (Vec<HostSay>, Vec<HostSay>) {
    let item = RegionScriptItem {
        item_id: Uuid::from_u128(ANIM_SCRIPT_ITEM),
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
    let deadline = Instant::now() + ANIM_WAIT;
    while !finished {
        let left = deadline.saturating_duration_since(Instant::now());
        match rx.recv_timeout(left) {
            Ok(RegionNote::Says(says)) => run.extend(says),
            Ok(RegionNote::Ran(ran)) => {
                finished = ran
                    .iter()
                    .any(|&(event, ran_ok)| event == RanEvent::StateEntry && ran_ok)
            }
            Ok(other) => panic!("the sink got {other:?}"),
            Err(error) => panic!(
                "the section's start did not finish within {ANIM_WAIT:?}: {error}, \
                 after {} said lines",
                run.len()
            ),
        }
    }
    (answer, run)
}

/// Every said line against the recording, byte for byte, by position: the
/// answer, the channel and the order are all the pin's. The recording's
/// lines are self-describing (the script's own tags), so the index names a
/// failure well enough to read.
fn assert_anim_says(what: &str, got: &[HostSay], recorded: &[Vec<u8>]) {
    assert_eq!(
        got.len(),
        recorded.len(),
        "the {what} section said {} lines, the pin recorded {}",
        got.len(),
        recorded.len()
    );
    for (index, (say, want)) in got.iter().zip(recorded).enumerate() {
        assert_eq!(
            say.channel, 0,
            "line {index} of the {what} section did not say on channel 0"
        );
        assert_eq!(
            &say.message,
            want,
            "line {index} of the {what} section: Ferroan says {:?}, the pin recorded {:?}",
            String::from_utf8_lossy(&say.message),
            String::from_utf8_lossy(want)
        );
    }
}

/// One section's whole replay: the part under the recorded grant, the
/// granter logged in and at rest, the script run through the region-start
/// path, the says and the sink's notes against the recording, and the
/// animator entries and overrides the run left read back through the frame.
fn run_anim_section(recording: &AnimRecording, name: &str) {
    let section = recording.section(name);
    let frame = anim_frame(vec![anim_part(section, recording)]);
    login(&frame, section.granter, pose_at(section.granter_at));
    reuse(&frame, section.granter);
    let (answer, run) = start_anim_script(&frame, section.part, recording.script);
    // The answer is the run's head: the first drive's says, in order. A host
    // whose first drive finishes the start holds the whole recording in both;
    // a slow one holds the recording's prefix in the answer and all of it in
    // the run, which is what the compare below runs against.
    assert!(
        run.starts_with(&answer),
        "the {name} section's answer is not the head of its run: the answer holds {} lines, the run {}",
        answer.len(),
        run.len()
    );
    assert_anim_says(name, &run, &section.says);
    let state = frame
        .agent_animation_state(section.granter)
        .unwrap()
        .blocking_wait()
        .unwrap()
        .unwrap_or_else(|| panic!("the replay holds no presence for {}", section.granter));
    assert_eq!(
        state.animations, section.anims,
        "the {} section left a different animator state",
        name
    );
    assert_eq!(
        state.overrides, section.overrides,
        "the {} section left a different override map",
        name
    );
}

/// The pin loader's own table, every row of it: the recording's `tbl` lines
/// are Ferroan's table tied through the two public lookups the pin's loader
/// feeds — `get_default_animation` for the name leg (the pin upper-cases the
/// script text and answers the table's id, `GetDefaultAnimation`,
/// `DefaultAvatarAnimations.cs` 93-112 at Pin10) and `animation_name` for
/// the id leg (the pin's reverse dictionary, `GetDefaultAnimationName`,
/// 119-124) — so a name or id Ferroan's copy mistranscribes fails here even
/// though the sections' runs resolve only a handful of built-ins. The row
/// count is checked in the parse; both dictionaries' `Add` calls are why
/// the dump holds unique names and unique ids, and the id leg answers the
/// table's first match for a duplicate, so a duplicate id on either side
/// fails the compare.
#[test]
fn the_default_animation_table_matches_the_pins_loader() {
    let recording = anim_recording();
    for (name, animation) in &recording.table {
        assert_eq!(
            crate::animation::get_default_animation(name),
            Some(*animation),
            "Ferroan's table answers {} differently from the pin's loader",
            name
        );
        assert_eq!(
            crate::animation::animation_name(*animation),
            Some(name.as_str()),
            "Ferroan's table names {}'s id differently from the pin's loader",
            animation
        );
    }
}

/// The fresh section: a new item — the zero granter and the empty mask.
/// Every gated call is the pin's silent branch and the two reads answer
/// with no grant at all, so an implementation that checked the mask alone,
/// or that ran the trio's refusal text as a say, fails here.
#[test]
fn the_fresh_section_matches_the_phlox_recording() {
    let recording = anim_recording();
    run_anim_section(&recording, "fresh");
}

/// The mask-no-granter section: the trigger bit under the zero granter. The
/// granter-zero check comes first at the pin (4755, 4787, 4814, 4855), so
/// nothing plays and the override trio stays silent — a mask-only
/// implementation runs the trio here and fails.
#[test]
fn the_mask_no_granter_section_matches_the_phlox_recording() {
    let recording = anim_recording();
    run_anim_section(&recording, "mask-no-granter");
}

/// The noted section: the granter present and the empty mask. The start and
/// stop stay silent on the missing bit; the override trio is the pin's
/// refusal — eighteen shouts the bridge carries none of, and eighteen empty
/// answers it must give — and every list stays the default.
#[test]
fn the_noted_section_matches_the_phlox_recording() {
    let recording = anim_recording();
    run_anim_section(&recording, "noted");
}

/// The trigger section: the trigger bit alone. The start and stop run their
/// whole course — built-ins by name and by UUID text, the two not-found
/// starts, the inventory animation by name, the duplicate start, the stops
/// of the two built-ins, the wave and the default, and the three answers
/// nothing — and the override trio is refused.
#[test]
fn the_trigger_section_matches_the_phlox_recording() {
    let recording = anim_recording();
    run_anim_section(&recording, "trigger");
}

/// The override section: the override bit alone. The start and stop are
/// silent, so every list stays the default; the override trio runs — set by
/// built-in name in both cases (lower case in, the table's name out), by a
/// UUID text the table does not hold, by the inventory animation's name, by
/// the not-found refusal storing nothing, the state reset, and the ALL reset
/// clearing every state.
#[test]
fn the_override_section_matches_the_phlox_recording() {
    let recording = anim_recording();
    run_anim_section(&recording, "override");
}

/// The granted section: both bits. Everything runs, and the final map holds
/// the two states the script sets after the ALL reset.
#[test]
fn the_granted_section_matches_the_phlox_recording() {
    let recording = anim_recording();
    run_anim_section(&recording, "granted");
}

/// One scene call on the frame's request channel — the bridge's own shape —
/// and the answer the frame's loop gave, as the scale replay's.
fn scene_call_answer(frame: &TerrainFrame, call: SceneCall) -> SceneAnswer {
    let (tx, rx) = mpsc::channel();
    frame
        .request(Request::ScriptScene { call, reply: tx })
        .expect("the frame is running");
    rx.recv_timeout(ANIM_WAIT)
        .expect("the frame did not answer")
}

/// A gated call under the section's part and granter, with the given
/// function and text arguments.
fn gated_call(func: i32, part: Uuid, item: Option<Uuid>, texts: Vec<Vec<u8>>) -> SceneCall {
    SceneCall {
        func,
        session: SessionId::Item(Uuid::nil()),
        owner: SceneOwner::Part(part),
        item,
        args: SceneArgs {
            texts,
            ..SceneArgs::default()
        },
    }
}

/// The child granter (D181's presence gate, the pin's `IsChildAgent` checks
/// at 4759, 4775, 4798, 4824 and 4865): every gated call answers the pin's
/// silent branch, the reads answer "" and the empty list, the animator state
/// stands still and the override map keeps exactly what the root saved
/// before the flag rose — while the same start on the same part answers the
/// root once the flag drops. The section is the recording's `granted` one on
/// purpose: its mask carries both bits, so the trio's three calls reach their
/// own child gates instead of dying at the mask gate first, and the read's
/// gate has a saved state to answer for. The write paths' child checks are
/// doubled on purpose, as the pin's stack is: `Motion::add_scripted_animation`
/// and `remove_scripted_animation` refuse a child themselves
/// (`ScenePresenceAnimator.AddAnimation` 81-98 at Pin10 checks `IsChildAgent`
/// before the add), so dropping a write handler's own child check is
/// behaviourally invisible — the state stands still either way — while the
/// reads' and the trio's checks have no second gate, and dropping one fails
/// here.
#[test]
fn a_child_granter_answers_the_pins_silence() {
    let recording = anim_recording();
    let section = recording.section("granted");
    let frame = anim_frame(vec![anim_part(section, &recording)]);
    login(&frame, section.granter, pose_at(section.granter_at));
    reuse(&frame, section.granter);
    let item = Uuid::from_u128(ANIM_SCRIPT_ITEM);
    let wave = section.wave_name.as_bytes().to_vec();
    // The reads' argument is the key's text as the binding renders it — the
    // hyphenated lowercase the engine's compressed form renders to and the
    // script's constant already is.
    let granter_text = section.granter.hyphenated().to_string().into_bytes();

    // The root saves an override before the flag rises: the child phase's
    // read then has a saved state to answer for, and its reset has one to
    // leave standing.
    assert_eq!(
        scene_call_answer(
            &frame,
            gated_call(
                SCENE_SET_ANIMATION_OVERRIDE,
                section.part,
                Some(item),
                vec![b"SIT".to_vec(), wave.clone()],
            ),
        ),
        SceneAnswer::Value(SceneValue::Void),
        "the root granter's set did not answer"
    );

    // The save is visible at the root before the flag rises: the child
    // phase below asserts the map still holds it, and this read tells a
    // refused pre-save from one the trio cleared.
    let state = frame
        .agent_animation_state(section.granter)
        .unwrap()
        .blocking_wait()
        .unwrap()
        .expect("the replay holds the granter");
    assert_eq!(
        state.overrides,
        vec![("SIT".to_owned(), section.wave_asset)],
        "the root granter's pre-save did not land"
    );

    frame.set_child(section.granter, true).unwrap();
    wait_frames(&frame, 2);

    let answers = [
        scene_call_answer(
            &frame,
            gated_call(
                SCENE_START_ANIMATION,
                section.part,
                Some(item),
                vec![wave.clone()],
            ),
        ),
        scene_call_answer(
            &frame,
            gated_call(
                SCENE_STOP_ANIMATION,
                section.part,
                Some(item),
                vec![wave.clone()],
            ),
        ),
        scene_call_answer(
            &frame,
            gated_call(
                SCENE_GET_ANIMATION_OVERRIDE,
                section.part,
                Some(item),
                vec![b"SIT".to_vec()],
            ),
        ),
        scene_call_answer(
            &frame,
            gated_call(
                SCENE_SET_ANIMATION_OVERRIDE,
                section.part,
                Some(item),
                vec![b"CROUCH".to_vec(), wave.clone()],
            ),
        ),
        scene_call_answer(
            &frame,
            gated_call(
                SCENE_RESET_ANIMATION_OVERRIDE,
                section.part,
                Some(item),
                vec![b"SIT".to_vec()],
            ),
        ),
    ];
    for (index, answer) in answers.iter().enumerate() {
        let want = if index == 2 {
            SceneAnswer::Value(SceneValue::Text(Vec::new()))
        } else {
            SceneAnswer::Value(SceneValue::Void)
        };
        assert_eq!(
            *answer, want,
            "the child granter's gated call {index} is not the pin's silence"
        );
    }
    // The two reads gate on the presence's child flag too: "" and the empty
    // list, not the movement name and the default.
    assert_eq!(
        scene_call_answer(
            &frame,
            gated_call(
                SCENE_GET_ANIMATION,
                section.part,
                Some(item),
                vec![granter_text.clone()],
            ),
        ),
        SceneAnswer::Value(SceneValue::Text(Vec::new())),
        "the child granter's llGetAnimation is not empty"
    );
    assert_eq!(
        scene_call_answer(
            &frame,
            gated_call(
                SCENE_GET_ANIMATION_LIST,
                section.part,
                Some(item),
                vec![granter_text],
            ),
        ),
        SceneAnswer::Value(SceneValue::List(Vec::new())),
        "the child granter's llGetAnimationList is not empty"
    );
    let state = frame
        .agent_animation_state(section.granter)
        .unwrap()
        .blocking_wait()
        .unwrap()
        .expect("the replay holds the granter");
    assert_eq!(
        state.animations.len(),
        1,
        "the child granter's animator moved: {:?}",
        state.animations
    );
    assert_eq!(
        state.overrides,
        vec![("SIT".to_owned(), section.wave_asset)],
        "the child granter's trio changed the override map"
    );

    // The same part and item under the root granter: the start plays, with
    // the part as the entry's object id. The refusal above was the child
    // flag and nothing else.
    frame.set_child(section.granter, false).unwrap();
    wait_frames(&frame, 2);
    assert_eq!(
        scene_call_answer(
            &frame,
            gated_call(SCENE_START_ANIMATION, section.part, Some(item), vec![wave]),
        ),
        SceneAnswer::Value(SceneValue::Void),
        "the root granter's start did not answer"
    );
    let state = frame
        .agent_animation_state(section.granter)
        .unwrap()
        .blocking_wait()
        .unwrap()
        .expect("the replay holds the granter");
    assert_eq!(
        state.animations,
        vec![
            (section.anims[0].0, Uuid::nil()),
            (section.wave_asset, section.part)
        ],
        "the root granter's start did not play the wave under the part"
    );
}

/// The pin's null-host, null-item and zero-granter branches (D181), which no
/// recording can carry: a scene call whose owner names no live part, whose
/// item the part does not hold, or whose granter is the zero UUID answers
/// what the pin's null host, null item and granter-zero branches answer —
/// the writes nothing and the reads the empty value — while a live part's
/// own grant still plays beside them. The mask-no-granter frame's zero
/// granter under the trigger bit is the granter-zero check's own kill: a
/// mask-only implementation plays there.
#[test]
fn a_gone_part_a_null_item_and_a_zero_granter_answer_the_pins_silence() {
    let recording = anim_recording();
    let trigger = recording.section("trigger");
    let frame = anim_frame(vec![anim_part(trigger, &recording)]);
    login(&frame, trigger.granter, pose_at(trigger.granter_at));
    reuse(&frame, trigger.granter);
    let item = Uuid::from_u128(ANIM_SCRIPT_ITEM);
    let unknown = Uuid::from_u128(ANIM_UNKNOWN_ITEM);
    let gone = Uuid::from_u128(ANIM_GONE_OWNER);
    let wave = trigger.wave_name.as_bytes().to_vec();
    let sit = b"SIT".to_vec();

    // Every refusal shape against the gated calls: the gone part in both
    // owner shapes, the rezzed drive's null item, and an item the part does
    // not hold. Each answers what the pin's null host, null item and
    // granter-zero branches answer: the writes nothing, the reads "".
    let mut refusals: Vec<SceneCall> = vec![
        gated_call(SCENE_START_ANIMATION, gone, Some(item), vec![wave.clone()]),
        gated_call(SCENE_STOP_ANIMATION, gone, Some(item), vec![wave.clone()]),
        gated_call(
            SCENE_GET_ANIMATION_OVERRIDE,
            gone,
            Some(item),
            vec![sit.clone()],
        ),
        gated_call(
            SCENE_SET_ANIMATION_OVERRIDE,
            gone,
            Some(item),
            vec![sit.clone(), wave.clone()],
        ),
        gated_call(
            SCENE_RESET_ANIMATION_OVERRIDE,
            gone,
            Some(item),
            vec![sit.clone()],
        ),
        // The other owner shape: a local id no live part carries.
        SceneCall {
            func: SCENE_START_ANIMATION,
            session: SessionId::Item(Uuid::nil()),
            owner: SceneOwner::Local(4242),
            item: None,
            args: SceneArgs {
                texts: vec![wave.clone()],
                ..SceneArgs::default()
            },
        },
        // The rezzed drive's null item and an item the part does not hold.
        gated_call(SCENE_STOP_ANIMATION, trigger.part, None, vec![wave.clone()]),
        gated_call(
            SCENE_STOP_ANIMATION,
            trigger.part,
            Some(unknown),
            vec![wave.clone()],
        ),
        gated_call(
            SCENE_RESET_ANIMATION_OVERRIDE,
            trigger.part,
            None,
            vec![sit.clone()],
        ),
        gated_call(
            SCENE_RESET_ANIMATION_OVERRIDE,
            trigger.part,
            Some(unknown),
            vec![sit.clone()],
        ),
    ];
    // The gone local id's override read, the last refusal — the other
    // owner shape's resolution answers the null item's "" as well.
    refusals.push(SceneCall {
        func: SCENE_GET_ANIMATION_OVERRIDE,
        session: SessionId::Item(Uuid::nil()),
        owner: SceneOwner::Local(4243),
        item: Some(item),
        args: SceneArgs {
            texts: vec![sit.clone()],
            ..SceneArgs::default()
        },
    });
    for call in &refusals {
        let want = if call.func == SCENE_GET_ANIMATION_OVERRIDE {
            SceneAnswer::Value(SceneValue::Text(Vec::new()))
        } else {
            SceneAnswer::Value(SceneValue::Void)
        };
        assert_eq!(
            scene_call_answer(&frame, call.clone()),
            want,
            "the refused call {} is not the pin's silence",
            call.func
        );
    }
    // The state stands still through every refusal.
    let state = frame
        .agent_animation_state(trigger.granter)
        .unwrap()
        .blocking_wait()
        .unwrap()
        .expect("the replay holds the granter");
    assert_eq!(
        state.animations.len(),
        1,
        "a refused call moved the animator"
    );
    assert!(
        state.overrides.is_empty(),
        "a refused call stored an override"
    );

    // The live grant beside the refusals still plays: the gone part's start
    // answered nothing, and this one answers the pin's add.
    assert_eq!(
        scene_call_answer(
            &frame,
            gated_call(SCENE_START_ANIMATION, trigger.part, Some(item), vec![wave]),
        ),
        SceneAnswer::Value(SceneValue::Void),
        "the live grant's start did not answer"
    );
    let state = frame
        .agent_animation_state(trigger.granter)
        .unwrap()
        .blocking_wait()
        .unwrap()
        .expect("the replay holds the granter");
    assert_eq!(
        state.animations,
        vec![
            (trigger.anims[0].0, Uuid::nil()),
            (trigger.wave_asset, trigger.part)
        ],
        "the live grant's start did not play"
    );

    // The zero granter under the trigger bit: the granter-zero check comes
    // first at the pin, so the mask alone plays nothing.
    let masked = recording.section("mask-no-granter");
    let frame = anim_frame(vec![anim_part(masked, &recording)]);
    login(&frame, masked.granter, pose_at(masked.granter_at));
    reuse(&frame, masked.granter);
    assert_eq!(
        masked.grant_granter,
        Uuid::nil(),
        "the guard frame is not zero-granted"
    );
    assert_eq!(
        scene_call_answer(
            &frame,
            gated_call(
                SCENE_START_ANIMATION,
                masked.part,
                Some(Uuid::from_u128(ANIM_SCRIPT_ITEM)),
                vec![masked.wave_name.as_bytes().to_vec()],
            ),
        ),
        SceneAnswer::Value(SceneValue::Void),
        "the zero granter under the trigger bit played"
    );
    let state = frame
        .agent_animation_state(masked.granter)
        .unwrap()
        .blocking_wait()
        .unwrap()
        .expect("the replay holds the granter");
    assert_eq!(
        state.animations.len(),
        1,
        "the zero granter's animator moved under the trigger bit alone"
    );
}

/// The two resolution orders, which the recording cannot carry: no recorded
/// name is both an inventory name and a built-in's, so a start whose resolver
/// took the table before the inventory — or an override set that took the
/// inventory before the table — would answer every recorded case the same.
/// This holds a second inventory animation named like a built-in (`DANCE1`,
/// the decoy's own asset): the start's order is the inventory first
/// (`AnimationToStart`, `LSLSystemAPI.cs` 4699-4701), so the decoy's asset
/// plays under the part's UUID where a table-first resolver would play the
/// built-in's id; the override set's order is the table before the inventory
/// (4829 before 4832), so the built-in's id stores where an inventory-first
/// resolver would store the decoy's; and the stop's inventory arm (4713)
/// takes the decoy out again, which a table-only stopper leaves playing.
#[test]
fn the_name_orders_follow_the_pins_resolutions() {
    let recording = anim_recording();
    // The granted section's part and grant: both bits, so the start and the
    // override set both pass their gates and the orders below are the only
    // thing the answers turn on.
    let section = recording.section("granted");
    let mut part = anim_part(section, &recording);
    let mut decoy = crate::xml::blank_item(1);
    decoy.item_id = Uuid::from_u128(ANIM_DECOY_ITEM);
    decoy.asset_id = Uuid::from_u128(ANIM_DECOY_ASSET);
    decoy.name = "DANCE1".to_owned();
    decoy.inv_type = recording.itype_animation;
    decoy.asset_type = recording.atype_animation;
    part.items.push(decoy);
    let frame = anim_frame(vec![part]);
    login(&frame, section.granter, pose_at(section.granter_at));
    reuse(&frame, section.granter);
    let item = Uuid::from_u128(ANIM_SCRIPT_ITEM);
    let decoy_asset = Uuid::from_u128(ANIM_DECOY_ASSET);
    // The pin loader's own id for the name, from the recording's head: the
    // override set resolves a parseable UUID first, the table second and the
    // inventory third (4827-4832), and "DANCE1" is not a UUID, so the table's
    // row is the answer and no other id is.
    let dance1 = recording
        .table
        .iter()
        .find(|(name, _)| name == "DANCE1")
        .map(|(_, animation)| *animation)
        .unwrap_or_else(|| panic!("the recording's loader table holds no DANCE1 row"));

    // The start: the inventory's own arm first, so the decoy plays. The
    // built-in's id is not needed to kill the swap — the decoy's asset is
    // what a table-first resolver would not answer here.
    assert_eq!(
        scene_call_answer(
            &frame,
            gated_call(
                SCENE_START_ANIMATION,
                section.part,
                Some(item),
                vec![b"DANCE1".to_vec()],
            ),
        ),
        SceneAnswer::Value(SceneValue::Void),
        "the decoy start did not answer"
    );
    let state = frame
        .agent_animation_state(section.granter)
        .unwrap()
        .blocking_wait()
        .unwrap()
        .expect("the replay holds the granter");
    assert_eq!(
        state.animations,
        vec![
            (section.anims[0].0, Uuid::nil()),
            (decoy_asset, section.part)
        ],
        "the start did not take the inventory's name before the built-in table's"
    );

    // The override set: the table before the inventory, so the built-in's id
    // stores — the recording's own DANCE1 row, which the decoy's asset is not.
    assert_eq!(
        scene_call_answer(
            &frame,
            gated_call(
                SCENE_SET_ANIMATION_OVERRIDE,
                section.part,
                Some(item),
                vec![b"SIT".to_vec(), b"DANCE1".to_vec()],
            ),
        ),
        SceneAnswer::Value(SceneValue::Void),
        "the decoy set did not answer"
    );
    let state = frame
        .agent_animation_state(section.granter)
        .unwrap()
        .blocking_wait()
        .unwrap()
        .expect("the replay holds the granter");
    assert_eq!(state.overrides.len(), 1, "the set stored no override");
    let stored = &state.overrides[0];
    assert_eq!(stored.0, "SIT", "the set stored the wrong state");
    // The pin's own id for the name, not merely an id that is not the
    // decoy's and not nil: a resolver answering another built-in's row, or
    // the table's neighbour, would pass the two negations and fail here.
    assert_eq!(
        stored.1, dance1,
        "the set stored an id other than the pin loader's own DANCE1"
    );

    // The stop: the inventory's arm takes the decoy out, and the default
    // stands alone again.
    assert_eq!(
        scene_call_answer(
            &frame,
            gated_call(
                SCENE_STOP_ANIMATION,
                section.part,
                Some(item),
                vec![b"DANCE1".to_vec()],
            ),
        ),
        SceneAnswer::Value(SceneValue::Void),
        "the decoy stop did not answer"
    );
    let state = frame
        .agent_animation_state(section.granter)
        .unwrap()
        .blocking_wait()
        .unwrap()
        .expect("the replay holds the granter");
    assert_eq!(
        state.animations,
        vec![(section.anims[0].0, Uuid::nil())],
        "the stop did not take the decoy out through the inventory's arm"
    );
}

/// The end-to-end viewer proof (the row's live half, on one server): a
/// script-started animation rides the region's real `AvatarAnimation` path —
/// the pack an attached viewer receives carries the default and the
/// scripted entry, the part as the scripted entry's object id, exactly as
/// the pin adds script animations with `m_host.UUID`
/// (`LSLSystemAPI.cs` 4764 at Pin10). The sequence numbers are time-based
/// on both servers and are not compared.
#[test]
fn a_scripted_start_reaches_the_viewer_as_an_avatar_animation_pack() {
    let recording = anim_recording();
    let section = recording.section("trigger");
    let frame = anim_frame(vec![anim_part(section, &recording)]);
    let (_, feed, _) = attach(&frame, section.granter);
    login(&frame, section.granter, pose_at(section.granter_at));
    reuse(&frame, section.granter);
    wait_frames(&frame, 3);
    // The arrival's own packs, so what follows is the script's alone.
    let _ = feed.take_avatar_packets(usize::MAX);

    let (_answer, run) = start_anim_script(&frame, section.part, recording.script);
    assert_anim_says("the pack run", &run, &section.says);
    // Every change's pack flushes on the ticks after the run; three ticks
    // bound them all in before the read.
    wait_frames(&frame, 3);
    let packs = next_animations(&feed);
    assert!(!packs.is_empty(), "no animation pack arrived");
    let (agent, set) = packs.last().expect("the packs are not empty");
    assert_eq!(*agent, section.granter, "a pack named another agent");
    assert_eq!(
        set.len(),
        2,
        "the final pack holds {} entries, not the default and the wave",
        set.len()
    );
    assert_eq!(
        set[0].animation, section.anims[0].0,
        "the pack lost the default"
    );
    assert_eq!(
        set[0].object_id,
        Uuid::nil(),
        "the default carries an object id"
    );
    assert_eq!(
        set[1].animation, section.wave_asset,
        "the pack's scripted entry is not the wave"
    );
    assert_eq!(
        set[1].object_id, section.part,
        "the scripted entry's object id is not the part the pin added it under"
    );
}

/// One UUID word of a recording line.
fn anim_uuid<'a>(words: &mut impl Iterator<Item = &'a str>, what: &str) -> Uuid {
    let word = words.next().unwrap_or_else(|| panic!("{what} has no UUID"));
    Uuid::parse_str(word).unwrap_or_else(|error| panic!("{what} carries no UUID: {word}: {error}"))
}

/// The three values of one position line, as the tool's `V` writes them
/// (the .NET round-trip text, invariant), every one parsing back to the
/// float it names.
fn anim_triple<'a>(words: &mut impl Iterator<Item = &'a str>, what: &str) -> [f32; 3] {
    let mut value = [0f32; 3];
    for (index, slot) in value.iter_mut().enumerate() {
        let word = words
            .next()
            .unwrap_or_else(|| panic!("{what} has no value {index}"));
        *slot = word
            .parse()
            .unwrap_or_else(|error| panic!("{what} value is not a number: {word}: {error}"));
    }
    assert!(words.next().is_none(), "{what} has extra words");
    value
}

fn anim_hex_decode(text: &str) -> Vec<u8> {
    assert!(
        text.len().is_multiple_of(2),
        "the hex in the recording has a half byte"
    );
    (0..text.len() / 2)
        .map(|i| u8::from_str_radix(&text[2 * i..2 * i + 2], 16).unwrap())
        .collect()
}

fn anim_sha256(bytes: &[u8]) -> String {
    use sha2::{Digest, Sha256};
    Sha256::digest(bytes)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}
