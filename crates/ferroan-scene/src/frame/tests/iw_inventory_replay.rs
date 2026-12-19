// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT

//! Q432d's worked example for need 4 — the two `iwGetLinkInventory*` scene
//! reads against the pin: `fixtures/script-oracle/link-inventory.txt`, written
//! by `tools/script-oracle` from a real Phlox engine on the Tranquillity pin,
//! replayed here on the Ferroan frame through the region-start path (D39: the
//! frame owns the scene state, and the script thread blocks for the answer
//! while this frame thread answers its own request loop).
//!
//! The recording holds three sections:
//!
//! - key: the solo prim's four answer shapes for iwGetLinkInventoryKey — the
//!   full-perm item's asset, the copy-only item's NULL_KEY, the nil-asset
//!   item's NULL_KEY and the calling script's own item answering its asset
//!   with its perms zeroed (IsMyScript is the only path left that can) — plus
//!   a link past the prim count, which selects nothing.
//! - creator: the solo prim's iwGetLinkInventoryCreator — the hit's creator,
//!   the miss's debug-channel shout with the no-suffix wording (a solo prim's
//!   LinkNum is 0), and the past-the-count link, which the pin answers
//!   NULL_KEY silently.
//! - creator-link: the same read over a root-and-child linkset — the child's
//!   creator at link 2, and the three misses whose suffixes (" in link 2",
//!   " in link 0", " in link -1") tell the selections apart. The root miss
//!   and the creator section's miss together pin that the suffix turns on the
//!   selected part's LinkNum, not on the part count.
//!
//! The says are the whole compare: each case says its answer beside its name,
//! and the debug-channel shouts sit in the sequence where the pin spoke them —
//! a miss shouts while its expression evaluates, before the say. The queue is
//! 0 everywhere: the reads post no script event.
//!
//! Each section carries its own script and case list — the three `-cases.txt`
//! files name and express every case — and the recording's own `script` line
//! ties each section to its script's hash; `link-inventory.sha256` covers the
//! recording.

use super::*;
use ferroan_scripting::RegionNote;

/// The pin the recording is of (REFERENCES.md, `OpenSim-Tranquillity`).
const LI_PIN: &str = "7dbaf74dd6d4c520d31875b7e37a31fade29323a";

/// The longest the replay waits for the frame's say note.
const LI_WAIT: Duration = Duration::from_secs(30);

/// The recorded prims of the replay (the oracle's LiRoot/LiChild). The solo
/// sections store the root at LinkNum 0 and the linkset's root and child at
/// the numbers linking leaves them — see [`li_part`].
const LI_ROOT_UUID: u128 = 0x432d_0005;
const LI_CHILD_UUID: u128 = 0x432d_0006;

/// The rezzed script's item id per section, distinct per run so no two
/// sections share a session.
const LI_ITEM_KEY: u128 = 0x432d_0015;
const LI_ITEM_CREATOR: u128 = 0x432d_0016;
const LI_ITEM_LINK: u128 = 0x432d_0017;

/// The recorded inventory the sections answer from. The item ids are the
/// oracle's own — invisible in the recording, because both reads match items
/// by name — while the asset and creator ids are the recorded answers
/// themselves, so the rows carry them exactly.
const LI_NOTE_ITEM: u128 = 0x432d_0121;
const LI_NOTE_ASSET: u128 = 0x432d_0201;
const LI_COPY_ITEM: u128 = 0x432d_0122;
const LI_COPY_ASSET: u128 = 0x432d_0202;
const LI_NIL_ITEM: u128 = 0x432d_0123;
const LI_OWN_ASSET: u128 = 0x432d_0204;
const LI_NOTE2_ITEM: u128 = 0x432d_0124;
const LI_NOTE2_ASSET: u128 = 0x432d_0205;
const LI_CHILD_ITEM: u128 = 0x432d_0125;
const LI_CHILD_ASSET: u128 = 0x432d_0206;
const LI_CREATOR_1: u128 = 0x432d_0301;
const LI_CREATOR_2: u128 = 0x432d_0302;

/// AssetType.Notecard (libomv Enums.cs 77, the pin's `AddNotecard`): the type
/// every notecard row carries. IsMyScript reads the asset type, so the rows
/// that are not the script's must not carry 10.
const LI_NOTECARD: i32 = 7;

/// AssetType.LSLText: the type the script's own row carries, spelled as the
/// pin's own recording states it — `fixtures/script-oracle/animation.txt`'s
/// `atype lsltext 10` line under the `pin 7dbaf74dd6…` head the recording
/// tool's harness wrote (the value Q476's probe read from the OpenMetaverse
/// assembly the same way) — and not borrowed from `ASSET_TYPE_LSL_TEXT`, so
/// a wrong constant in the frame reddens the `own` case instead of being
/// copied into the fixture beside the check that should fail it.
const LI_LSL_TEXT: i32 = 10;

/// The debug channel `ShoutError` speaks on (SlConst.cs 77).
const LI_DEBUG_CHANNEL: i32 = 2147483647;

/// The perms the oracle set on the items (Util.cs 54-80): the block IsFullPerm
/// (LSLSystemAPI.cs 7193-7199) compares against, and Copy alone.
const LI_FULL_PERMS: u32 = 0x0000E000;
const LI_COPY_PERMS: u32 = 0x00008000;

/// One recorded section: its name, engine, script hash, the said (channel,
/// bytes) pairs in the order the pin spoke them, and the queue the run left.
struct LiSection {
    name: String,
    engine: String,
    script: String,
    says: Vec<(i32, Vec<u8>)>,
    queue: Option<usize>,
}

/// One section's script source and case list, keyed by the section name.
struct LiScript {
    name: &'static str,
    source: &'static str,
    cases: Vec<(String, String)>,
    hash: String,
}

/// The recording and its six input files, every tie checked: the digest over
/// the recording, the pin, the engine, each section's script hash, the
/// per-section case and shout counts, and the queues empty everywhere.
struct LiRecording {
    sections: Vec<LiSection>,
    scripts: Vec<LiScript>,
}

impl LiRecording {
    fn section(&self, name: &str) -> &LiSection {
        self.sections
            .iter()
            .find(|section| section.name == name)
            .unwrap_or_else(|| panic!("the recording holds no {name} section"))
    }

    fn script(&self, name: &str) -> &LiScript {
        self.scripts
            .iter()
            .find(|script| script.name == name)
            .unwrap_or_else(|| panic!("the replay holds no {name} script"))
    }
}

/// One word of a line, panicking with the line's kind when it is missing.
fn li_word(words: &mut std::str::Split<'_, char>, what: &str, line: &str) -> String {
    words
        .next()
        .unwrap_or_else(|| panic!("a {what} is missing from: {line}"))
        .to_owned()
}

/// Hex bytes, the recording's own encoding.
fn li_hex(text: &str, line: &str) -> Vec<u8> {
    assert_eq!(text.len() % 2, 0, "an odd-length hex in: {line}");
    (0..text.len() / 2)
        .map(|i| {
            u8::from_str_radix(&text[i * 2..i * 2 + 2], 16)
                .unwrap_or_else(|error| panic!("a hex byte is invalid ({error}): {line}"))
        })
        .collect()
}

fn li_sha256(bytes: &[u8]) -> String {
    use sha2::{Digest, Sha256};
    Sha256::digest(bytes)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

fn li_recording() -> LiRecording {
    let text = include_str!("../../../../../fixtures/script-oracle/link-inventory.txt");
    let digest = include_str!("../../../../../fixtures/script-oracle/link-inventory.sha256");
    assert_eq!(
        li_sha256(text.as_bytes()),
        digest.trim(),
        "the digest does not cover the recording"
    );

    // The three scripts and case lists, each hashed against its section's
    // `script` line below.
    let mut scripts: Vec<LiScript> = Vec::new();
    for (name, source, cases_text) in [
        (
            "key",
            include_str!("../../../../../fixtures/script-oracle/link-inventory-key.lsl"),
            include_str!("../../../../../fixtures/script-oracle/link-inventory-key-cases.txt"),
        ),
        (
            "creator",
            include_str!("../../../../../fixtures/script-oracle/link-inventory-creator.lsl"),
            include_str!("../../../../../fixtures/script-oracle/link-inventory-creator-cases.txt"),
        ),
        (
            "creator-link",
            include_str!("../../../../../fixtures/script-oracle/link-inventory-creator-link.lsl"),
            include_str!(
                "../../../../../fixtures/script-oracle/link-inventory-creator-link-cases.txt"
            ),
        ),
    ] {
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
        scripts.push(LiScript {
            name,
            source,
            cases,
            hash: li_sha256(source.as_bytes()),
        });
    }

    let mut sections: Vec<LiSection> = Vec::new();
    for line in text.lines() {
        let mut words = line.split(' ');
        let kind = words
            .next()
            .unwrap_or_else(|| panic!("an empty line in link-inventory.txt"));
        match kind {
            "pin" => {
                assert_eq!(
                    words.next(),
                    Some(LI_PIN),
                    "link-inventory.txt is not the recording at the pin"
                );
                assert!(words.next().is_none(), "a pin line has extra words");
            }
            "section" => {
                let name = li_word(&mut words, "section name", line);
                assert!(words.next().is_none(), "a section line has extra words");
                sections.push(LiSection {
                    name,
                    engine: String::new(),
                    script: String::new(),
                    says: Vec::new(),
                    queue: None,
                });
            }
            "engine" => {
                let engine = li_word(&mut words, "engine name", line);
                assert!(words.next().is_none(), "an engine line has extra words");
                current_li_section(&mut sections).engine = engine;
            }
            "script" => {
                let hash = li_word(&mut words, "script hash", line);
                assert!(words.next().is_none(), "a script line has extra words");
                current_li_section(&mut sections).script = hash;
            }
            "said" => {
                let channel: i32 = li_word(&mut words, "said channel", line)
                    .parse()
                    .unwrap_or_else(|error| {
                        panic!("the said channel is not a number ({error}): {line}")
                    });
                let bytes = li_hex(&li_word(&mut words, "said hex", line), line);
                assert!(words.next().is_none(), "a said line has extra words");
                assert!(
                    channel == 0 || channel == LI_DEBUG_CHANNEL,
                    "the recording holds a say on channel {channel}"
                );
                current_li_section(&mut sections)
                    .says
                    .push((channel, bytes));
            }
            "queue" => {
                let count: usize = li_word(&mut words, "queue count", line)
                    .parse()
                    .unwrap_or_else(|error| {
                        panic!("the queue count is not a number ({error}): {line}")
                    });
                assert!(words.next().is_none(), "a queue line has extra words");
                current_li_section(&mut sections).queue = Some(count);
            }
            other => panic!("unknown line in link-inventory.txt: {other}"),
        }
    }

    let names: Vec<&str> = sections.iter().map(|s| s.name.as_str()).collect();
    assert_eq!(
        names,
        ["key", "creator", "creator-link"],
        "the recording's sections are not the three link-inventory facts"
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
        // The section's shout count: the creator section's one miss, and the
        // linkset's three. The key never shouts.
        let expected_debug = match section.name.as_str() {
            "key" => 0,
            "creator" => 1,
            "creator-link" => 3,
            other => panic!("the recording holds an unexpected {other} section"),
        };
        let debug = section
            .says
            .iter()
            .filter(|(channel, _)| *channel == LI_DEBUG_CHANNEL)
            .count();
        assert_eq!(
            debug, expected_debug,
            "the {} section recorded {debug} debug-channel says, the run's misses shout {expected_debug}",
            section.name
        );
        let said = section.says.len() - debug;
        assert_eq!(
            said,
            script.cases.len(),
            "the {} section recorded {said} channel-0 says for {} cases",
            section.name,
            script.cases.len()
        );
        assert_eq!(
            section.queue,
            Some(0),
            "the {} section left events in the queue",
            section.name
        );
    }

    LiRecording { sections, scripts }
}

/// The section the parse is filling: every line but `pin` belongs to the
/// section above it, and a line before any section fails the test.
fn current_li_section(sections: &mut [LiSection]) -> &mut LiSection {
    sections
        .last_mut()
        .expect("a link-inventory.txt line before any section")
}

/// One stored inventory row: a blank row with the fields the two reads answer
/// from — the name the case asks for, the asset id, the asset type IsMyScript
/// reads, the perms mask IsFullPerm compares, and the creator the creator read
/// answers. The reads never read `inv_type` (the pin's selection is by name
/// over the whole task inventory, LSLSystemAPI.cs 6018-6024 and 6033-6037), so
/// the notecard rows carry the blank default there.
fn li_row(
    item_id: u128,
    asset_id: Uuid,
    asset_type: i32,
    name: &str,
    perms: u32,
    creator: Option<Uuid>,
) -> crate::objects::InventoryItem {
    let mut row = crate::xml::blank_item(1);
    row.item_id = Uuid::from_u128(item_id);
    row.asset_id = asset_id;
    row.asset_type = asset_type;
    row.name = name.to_owned();
    row.current_permissions = perms;
    if let Some(creator) = creator {
        row.creator_id = creator.to_string();
    }
    row
}

/// The section's script row: the item the region start runs, carrying the
/// inventory type the frame's script paths read and the asset type IsMyScript
/// compares against (LSLSystemAPI.cs 5443-5445) — the value the pin's
/// recording states, not the frame's constant.
fn li_script_row(
    item_id: u128,
    asset_id: Uuid,
    name: &str,
    perms: u32,
) -> crate::objects::InventoryItem {
    let mut row = li_row(item_id, asset_id, LI_LSL_TEXT, name, perms, None);
    row.inv_type = INV_TYPE_LSL;
    row
}

/// One stored part for the replay: a blank part with the given uuid and link
/// number. The link numbers are the pin's own after each section's setup: a
/// solo prim's is 0 (SceneObjectGroup.cs 4394's own comment — "If there is
/// only one SOP in a SOG, the LinkNum is zero. I.e., not a linkset." — and
/// SetRootPart at 2898), and linking leaves the root at 1 and the first child
/// at 2 (4394-4398, 4416 and 4434). The creator section's no-suffix shout and
/// the linkset's three suffixes both turn on these numbers.
fn li_part(uuid: Uuid, link_num: i32) -> ObjectPart {
    let mut part = crate::xml::blank_part();
    part.uuid = uuid;
    part.link_num = link_num;
    part
}

/// A frame holding one group with the given parts. The group's first part is
/// the root the frame's own selections take (stored_scene.rs's `root_local`).
fn li_frame(parts: Vec<ObjectPart>) -> TerrainFrame {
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
fn start_li_script(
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
    // resume drive did after the engine parked the first one: the eight
    // slices of work the drive budgets (Q630a) can leave it parked, leaving
    // the first drive's own readout `ran_state_entry`/`finished` false for a
    // run that did happen.
    let notes = match rx.recv_timeout(LI_WAIT) {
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

/// Every said line against the recording in the order the pin spoke them: the
/// channel and the bytes both, the debug-channel shouts sitting beside the
/// case says they preceded. A say on the wrong channel, an answer of the wrong
/// bytes, or a shout spoken after the say that follows it fails the compare.
fn assert_said(what: &str, recorded: &[(i32, Vec<u8>)], got: &[HostSay]) {
    assert_eq!(
        got.len(),
        recorded.len(),
        "the {what} said {} lines, the pin recorded {}",
        got.len(),
        recorded.len()
    );
    for (index, (say, (channel, want))) in got.iter().zip(recorded).enumerate() {
        assert_eq!(
            say.channel, *channel,
            "the {what} say {index} rode channel {}, the pin recorded {}",
            say.channel, channel
        );
        assert_eq!(
            &say.message,
            want,
            "the {what} say {index}: Ferroan says {:?}, the pin recorded {:?}",
            String::from_utf8_lossy(&say.message),
            String::from_utf8_lossy(want)
        );
    }
}

/// The key section: the solo prim's four answer shapes and the past-the-count
/// link. The stored rows are the oracle's — the full-perm notecard, the
/// copy-only notecard, the nil-asset notecard and the script's own item under
/// IsMyScript's three conditions with its perms zeroed — and every answer is
/// the function's own return value. A perm gate taken as anything but
/// IsFullPerm's block, an IsMyScript branch dropped, or a nil asset answered
/// as its own id fails the compare.
#[test]
fn the_key_section_matches_the_phlox_recording() {
    let recording = li_recording();
    let section = recording.section("key");
    let script = recording.script("key");
    let root = Uuid::from_u128(LI_ROOT_UUID);
    let mut part = li_part(root, 0);
    part.items.push(li_row(
        LI_NOTE_ITEM,
        Uuid::from_u128(LI_NOTE_ASSET),
        LI_NOTECARD,
        "Q432dNote",
        LI_FULL_PERMS,
        None,
    ));
    part.items.push(li_row(
        LI_COPY_ITEM,
        Uuid::from_u128(LI_COPY_ASSET),
        LI_NOTECARD,
        "Q432dCopy",
        LI_COPY_PERMS,
        None,
    ));
    // The nil-asset item: the oracle stores the asset at its fixed id, then
    // zeroes the row's asset id the way a deleted asset leaves it; the row's
    // end state is what the replay stores.
    part.items.push(li_row(
        LI_NIL_ITEM,
        Uuid::nil(),
        LI_NOTECARD,
        "Q432dNilAsset",
        LI_COPY_PERMS,
        None,
    ));
    part.items.push(li_script_row(
        LI_ITEM_KEY,
        Uuid::from_u128(LI_OWN_ASSET),
        "Q432dOwn",
        0,
    ));
    let frame = li_frame(vec![part]);
    let (says, notes) = start_li_script(&frame, root, LI_ITEM_KEY, script.source);
    assert_said("key section", &section.says, &says);
    assert_said("key sink", &section.says, &notes);
}

/// The creator section: the solo prim's hit, its miss with the no-suffix
/// shout, and the past-the-count link the pin answers NULL_KEY silently. The
/// solo part's LinkNum 0 is what takes the no-suffix branch; a miss that
/// shouted a suffix, a silent past-the-count that shouted, or a hit answering
/// the item's asset instead of its creator fails the compare.
#[test]
fn the_creator_section_matches_the_phlox_recording() {
    let recording = li_recording();
    let section = recording.section("creator");
    let script = recording.script("creator");
    let root = Uuid::from_u128(LI_ROOT_UUID);
    let mut part = li_part(root, 0);
    part.items.push(li_row(
        LI_NOTE2_ITEM,
        Uuid::from_u128(LI_NOTE2_ASSET),
        LI_NOTECARD,
        "Q432dNote2",
        LI_COPY_PERMS,
        Some(Uuid::from_u128(LI_CREATOR_1)),
    ));
    // The creator read touches none of the script row's own fields; the name
    // stays clear of the two the cases ask for.
    part.items.push(li_script_row(
        LI_ITEM_CREATOR,
        Uuid::nil(),
        "Q432dScript",
        0,
    ));
    let frame = li_frame(vec![part]);
    let (says, notes) = start_li_script(&frame, root, LI_ITEM_CREATOR, script.source);
    assert_said("creator section", &section.says, &says);
    assert_said("creator sink", &section.says, &notes);
}

/// The creator-link section: the root and the child as pinned parts, the
/// script in the root, and the three misses whose suffixes tell the selections
/// apart. A selection that took the wrong prim, a suffix taken as the part
/// count instead of the selected part's LinkNum, or a child miss answering the
/// root's creator fails the compare.
#[test]
fn the_creator_link_section_matches_the_phlox_recording() {
    let recording = li_recording();
    let section = recording.section("creator-link");
    let script = recording.script("creator-link");
    let root_uuid = Uuid::from_u128(LI_ROOT_UUID);
    let child_uuid = Uuid::from_u128(LI_CHILD_UUID);
    let mut root = li_part(root_uuid, 1);
    root.items
        .push(li_script_row(LI_ITEM_LINK, Uuid::nil(), "Q432dScript", 0));
    let mut child = li_part(child_uuid, 2);
    child.items.push(li_row(
        LI_CHILD_ITEM,
        Uuid::from_u128(LI_CHILD_ASSET),
        LI_NOTECARD,
        "Q432dChildNote",
        LI_COPY_PERMS,
        Some(Uuid::from_u128(LI_CREATOR_2)),
    ));
    let frame = li_frame(vec![root, child]);
    let (says, notes) = start_li_script(&frame, root_uuid, LI_ITEM_LINK, script.source);
    assert_said("creator-link section", &section.says, &says);
    assert_said("creator-link sink", &section.says, &notes);
}
