// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT

//! Q557's seven of P4.G27.1's nine link inventory getters against the pin:
//! `fixtures/script-oracle/link-inventory-getters.txt`, written by
//! `tools/script-oracle` from a real Phlox engine on the Tranquillity pin,
//! replayed here on the Ferroan frame through the region-start path (D39: the
//! frame owns the scene state, and the script thread blocks for the answer
//! while this frame thread answers its own request loop).
//!
//! The recording holds three sections:
//!
//! - solo: one prim carrying items of seven asset types and the running
//!   script — the counts over every type and the empty ones, the asset type of
//!   one item of each, the LSL name order of one prim and its index rules, the
//!   five permission words of one item at every mask index and at the two
//!   outside them (its next word is above 2^31, so the pin's unchecked `(int)`
//!   cast answers a negative number), the prim's own last owner, an item's
//!   description and last owner, and the two misses — the description's empty
//!   and silent, which is the difference from `llGetInventoryDesc`.
//! - link: a root and a child with the script in the root — the child's items
//!   answered from the root's script, the three counts that tell LINK_SET from
//!   LINK_THIS from one prim, the AND of the two prims' current words (neither
//!   prim's, so a first-, last- or OR-reading implementation records other
//!   bytes), the name both prims hold read by name over the selection and
//!   answering the root's last owner (the selection's link order and the walk's
//!   first match), the merged LSL name order of the four textures beside the
//!   root's own, and the past-the-count link's seven empty answers.
//! - child: the same linkset with the script in the child — `iwGetLastOwner`
//!   answers the caller's prim and not the root's, and the two selectors answer
//!   from a child.
//!
//! The says are the whole compare: each case says its answer beside its name,
//! and the queue is 0 everywhere because none of the seven posts a script
//! event. No section carries a debug-channel line, and the replay asserts the
//! count is zero, so a description miss that shouted — `llGetInventoryDesc`'s
//! rule, not this row's — fails here rather than recording a line the pin
//! never spoke.
//!
//! Each section carries its own script and case list, and the recording's own
//! `script` line ties each section to its script's hash;
//! `link-inventory-getters.sha256` covers the recording.

use super::*;
use ferroan_scripting::RegionNote;

/// The pin the recording is of (REFERENCES.md, `OpenSim-Tranquillity`).
const LIG_PIN: &str = "7dbaf74dd6d4c520d31875b7e37a31fade29323a";

/// The longest the replay waits for the frame's say note.
const LIG_WAIT: Duration = Duration::from_secs(30);

/// The recorded prims of the replay (the oracle's LigRoot/LigChild). The solo
/// section stores the root at LinkNum 0 and the linkset's root and child at the
/// numbers linking leaves them — see [`lig_part`].
const LIG_ROOT_UUID: u128 = 0x5570_0001;
const LIG_CHILD_UUID: u128 = 0x5570_0002;

/// The solo section's items and their assets, the oracle's own ids. The item
/// ids are invisible in the recording — every by-name case matches on the name
/// — and the script item's is the one the region start runs.
const LIG_TEX_A_ITEM: u128 = 0x5570_0101;
const LIG_TEX_A_ASSET: u128 = 0x5570_0201;
const LIG_TEX_FIRST_ITEM: u128 = 0x5570_0102;
const LIG_TEX_FIRST_ASSET: u128 = 0x5570_0202;
const LIG_TEX_A2_ITEM: u128 = 0x5570_0103;
const LIG_TEX_A2_ASSET: u128 = 0x5570_0203;
const LIG_TEX_ZZ_ITEM: u128 = 0x5570_0104;
const LIG_TEX_ZZ_ASSET: u128 = 0x5570_0204;
const LIG_SOUND_ITEM: u128 = 0x5570_0105;
const LIG_SOUND_ASSET: u128 = 0x5570_0205;
const LIG_CARD_ITEM: u128 = 0x5570_0106;
const LIG_CARD_ASSET: u128 = 0x5570_0206;
const LIG_LAND_ITEM: u128 = 0x5570_0107;
const LIG_LAND_ASSET: u128 = 0x5570_0207;
const LIG_ANIM_ITEM: u128 = 0x5570_0108;
const LIG_ANIM_ASSET: u128 = 0x5570_0208;
const LIG_MASK_ITEM: u128 = 0x5570_0109;
const LIG_MASK_ASSET: u128 = 0x5570_0209;
// 010a is unused. The solo section carries no item whose description is null:
// the pin's description read returns the field with no `?? string.Empty` arm
// and stops the script on one, so the recording cannot hold the case.
//
// The running script's item and asset, one pair per section and the oracle's
// own: the Phlox loader's disk bytecode cache is keyed by the asset id alone
// (`PhloxScriptLoader.cs` 622-668) and every harness of one process shares the
// bytecode folder, so the oracle gives each section its own pair — one id
// across the three ran the solo script's bytecode in the link section. The
// replay's sections are three tests over three frames and nothing here keys on
// the pair but the start call, which takes the section's own.
const LIG_SOLO_SCRIPT_ITEM: u128 = 0x5570_010b;
const LIG_SOLO_SCRIPT_ASSET: u128 = 0x5570_020b;
const LIG_LINK_SCRIPT_ITEM: u128 = 0x5570_010c;
const LIG_LINK_SCRIPT_ASSET: u128 = 0x5570_020c;
const LIG_CHILD_SCRIPT_ITEM: u128 = 0x5570_010d;
const LIG_CHILD_SCRIPT_ASSET: u128 = 0x5570_020d;

/// The linkset sections' items and their assets.
const LIG_SHARED_ROOT_ITEM: u128 = 0x5570_0111;
const LIG_SHARED_ROOT_ASSET: u128 = 0x5570_0211;
const LIG_SHARED_CHILD_ITEM: u128 = 0x5570_0112;
const LIG_SHARED_CHILD_ASSET: u128 = 0x5570_0212;
const LIG_ROOT_ONLY_ITEM: u128 = 0x5570_0113;
const LIG_ROOT_ONLY_ASSET: u128 = 0x5570_0213;
const LIG_CHILD_NOTE_ITEM: u128 = 0x5570_0114;
const LIG_CHILD_NOTE_ASSET: u128 = 0x5570_0214;
const LIG_TEX_M_ITEM: u128 = 0x5570_0115;
const LIG_TEX_M_ASSET: u128 = 0x5570_0215;
const LIG_TEX_Z_ITEM: u128 = 0x5570_0116;
const LIG_TEX_Z_ASSET: u128 = 0x5570_0216;
const LIG_TEX_B_ITEM: u128 = 0x5570_0117;
const LIG_TEX_B_ASSET: u128 = 0x5570_0217;
const LIG_TEX_C_ITEM: u128 = 0x5570_0118;
const LIG_TEX_C_ASSET: u128 = 0x5570_0218;

/// The last owners the two reads answer, set apart from one another and from
/// the harness owner's: the two prims' and the three items'.
const LIG_ROOT_LAST: u128 = 0x5570_0301;
const LIG_CHILD_LAST: u128 = 0x5570_0302;
const LIG_CARD_LAST: u128 = 0x5570_0303;
const LIG_SCRIPT_LAST: u128 = 0x5570_0304;
const LIG_CHILD_NOTE_LAST: u128 = 0x5570_0305;

/// The asset types the seven read, spelled as the recording states them
/// (`AssetType`, libomv Enums.cs): the values `iwGetLinkInventoryType` answers
/// and `iwGetLinkInventoryNumber` counts. Not borrowed from the crate's own
/// constants, so a wrong one in the frame reddens a case instead of being
/// copied into the fixture beside the check that should fail it.
const LIG_TEXTURE: i32 = 0;
const LIG_SOUND: i32 = 1;
const LIG_LANDMARK: i32 = 3;
const LIG_OBJECT: i32 = 6;
const LIG_NOTECARD: i32 = 7;
const LIG_LSL_TEXT: i32 = 10;
const LIG_ANIMATION: i32 = 20;

/// Util.cs 78-80: Transfer 1<<13, Modify 1<<14, Copy 1<<15. The two
/// `Q557Shared` rows hold the one shared name under two current words that
/// overlap in Modify alone — the root's `Transfer|Modify`, the child's
/// `Modify|Copy` — so `iwGetLinkInventoryPermMask(LINK_SET, "Q557Shared", 1)`
/// answers Modify `0x4000`, a word neither prim holds.
const LIG_TRANSFER_MODIFY_PERMS: u32 = 0x00006000;
const LIG_MODIFY_COPY_PERMS: u32 = 0x0000C000;

/// The sound item's current word: every bit but copy, the word the oracle sets
/// on it. No case of the seven reads it, and the row carries it so the stored
/// inventory is the one the recording ran on.
const LIG_SOUND_CURRENT: u32 = 0x7fff_ffff & !0x8000;

/// A fresh item's five words: `TaskInventoryItem`'s default,
/// `FULL_MASK_PERMISSIONS_GENERAL`, which `blank_item`'s own default already
/// is. Spelled here for the rows that set one word of it.
const LIG_FRESH_PERMS: u32 = 0x7fff_ffff;

/// The mask item's five words, the fifth above 2^31 on purpose: the pin's
/// unchecked `(int)` cast (5993-6012) answers -8192 for it and a clamping or
/// saturating implementation answers something else.
const LIG_MASK_PERMS: [u32; 5] = [
    0x1111_1111,
    0x2222_2222,
    0x3333_3333,
    0x4444_4444,
    0xFFFF_E000,
];

/// One recorded item row as the oracle's `LigAddItem` writes it, over
/// `blank_item`'s defaults: the empty description and the nil last owner it
/// starts from are the two the cases turn on, and the five permission words it
/// fills with 0x7FFFFFFF are what a fresh `TaskInventoryItem` carries.
struct LigRow {
    item: u128,
    asset: u128,
    asset_type: i32,
    name: &'static str,
    description: &'static str,
    last_owner: u128,
    perms: Option<[u32; 5]>,
    inv_type: i32,
}

impl LigRow {
    fn new(item: u128, asset: u128, asset_type: i32, name: &'static str) -> Self {
        Self {
            item,
            asset,
            asset_type,
            name,
            description: "",
            last_owner: 0,
            perms: None,
            inv_type: 0,
        }
    }

    fn desc(mut self, description: &'static str) -> Self {
        self.description = description;
        self
    }

    fn last_owner(mut self, last_owner: u128) -> Self {
        self.last_owner = last_owner;
        self
    }

    fn perms(mut self, perms: [u32; 5]) -> Self {
        self.perms = Some(perms);
        self
    }

    /// The script row's inventory type, the one the frame's script paths read.
    fn script(self) -> Self {
        self.inv_type(INV_TYPE_LSL)
    }

    fn inv_type(mut self, inv_type: i32) -> Self {
        self.inv_type = inv_type;
        self
    }

    /// The stored row the frame reads.
    fn build(self) -> InventoryItem {
        let mut item = crate::xml::blank_item(1);
        item.item_id = Uuid::from_u128(self.item);
        item.asset_id = Uuid::from_u128(self.asset);
        item.asset_type = self.asset_type;
        item.inv_type = self.inv_type;
        item.name = self.name.to_owned();
        item.description = self.description.to_owned();
        if self.last_owner != 0 {
            item.last_owner_id = Uuid::from_u128(self.last_owner);
        }
        if let Some(perms) = self.perms {
            item.base_permissions = perms[0];
            item.current_permissions = perms[1];
            item.group_permissions = perms[2];
            item.everyone_permissions = perms[3];
            item.next_permissions = perms[4];
        }
        item
    }
}

/// One recorded section: its name, engine, script hash and the said
/// (channel, bytes) pairs in the order the pin spoke them.
struct LigSection {
    name: String,
    engine: String,
    script: String,
    says: Vec<(i32, Vec<u8>)>,
    queue: Option<usize>,
}

/// One section's script source and case list, keyed by the section name.
struct LigScript {
    name: &'static str,
    source: &'static str,
    cases: Vec<(String, String)>,
    hash: String,
}

/// The recording and its six input files, every tie checked: the digest over
/// the recording, the pin, the engine, each section's script hash, the
/// per-section case count and the queues empty everywhere.
struct LigRecording {
    sections: Vec<LigSection>,
    scripts: Vec<LigScript>,
}

impl LigRecording {
    fn section(&self, name: &str) -> &LigSection {
        self.sections
            .iter()
            .find(|section| section.name == name)
            .unwrap_or_else(|| panic!("the recording holds no {name} section"))
    }

    fn script(&self, name: &str) -> &LigScript {
        self.scripts
            .iter()
            .find(|script| script.name == name)
            .unwrap_or_else(|| panic!("the replay holds no {name} script"))
    }
}

/// One word of a line, panicking with the line's kind when it is missing.
fn lig_word(words: &mut std::str::Split<'_, char>, what: &str, line: &str) -> String {
    words
        .next()
        .unwrap_or_else(|| panic!("a {what} is missing from: {line}"))
        .to_owned()
}

/// Hex bytes, the recording's own encoding.
fn lig_hex(text: &str, line: &str) -> Vec<u8> {
    assert_eq!(text.len() % 2, 0, "an odd-length hex in: {line}");
    (0..text.len() / 2)
        .map(|i| {
            u8::from_str_radix(&text[i * 2..i * 2 + 2], 16)
                .unwrap_or_else(|error| panic!("a hex byte is invalid ({error}): {line}"))
        })
        .collect()
}

fn lig_sha256(bytes: &[u8]) -> String {
    use sha2::{Digest, Sha256};
    Sha256::digest(bytes)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

fn lig_recording() -> LigRecording {
    let text = include_str!("../../../../../fixtures/script-oracle/link-inventory-getters.txt");
    let digest =
        include_str!("../../../../../fixtures/script-oracle/link-inventory-getters.sha256");
    assert_eq!(
        lig_sha256(text.as_bytes()),
        digest.trim(),
        "the digest does not cover the recording"
    );

    // The three scripts and case lists, each hashed against its section's
    // `script` line below.
    let mut scripts: Vec<LigScript> = Vec::new();
    for (name, source, cases_text) in [
        (
            "solo",
            include_str!("../../../../../fixtures/script-oracle/link-inventory-getters-solo.lsl"),
            include_str!(
                "../../../../../fixtures/script-oracle/link-inventory-getters-solo-cases.txt"
            ),
        ),
        (
            "link",
            include_str!("../../../../../fixtures/script-oracle/link-inventory-getters-link.lsl"),
            include_str!(
                "../../../../../fixtures/script-oracle/link-inventory-getters-link-cases.txt"
            ),
        ),
        (
            "child",
            include_str!("../../../../../fixtures/script-oracle/link-inventory-getters-child.lsl"),
            include_str!(
                "../../../../../fixtures/script-oracle/link-inventory-getters-child-cases.txt"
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
        scripts.push(LigScript {
            name,
            source,
            cases,
            hash: lig_sha256(source.as_bytes()),
        });
    }

    let mut sections: Vec<LigSection> = Vec::new();
    for line in text.lines() {
        let mut words = line.split(' ');
        let kind = words
            .next()
            .unwrap_or_else(|| panic!("an empty line in link-inventory-getters.txt"));
        match kind {
            "pin" => {
                assert_eq!(
                    words.next(),
                    Some(LIG_PIN),
                    "link-inventory-getters.txt is not the recording at the pin"
                );
                assert!(words.next().is_none(), "a pin line has extra words");
            }
            "section" => {
                let name = lig_word(&mut words, "section name", line);
                assert!(words.next().is_none(), "a section line has extra words");
                sections.push(LigSection {
                    name,
                    engine: String::new(),
                    script: String::new(),
                    says: Vec::new(),
                    queue: None,
                });
            }
            "engine" => {
                let engine = lig_word(&mut words, "engine name", line);
                assert!(words.next().is_none(), "an engine line has extra words");
                current_lig_section(&mut sections).engine = engine;
            }
            "script" => {
                let hash = lig_word(&mut words, "script hash", line);
                assert!(words.next().is_none(), "a script line has extra words");
                current_lig_section(&mut sections).script = hash;
            }
            "said" => {
                let channel: i32 = lig_word(&mut words, "said channel", line)
                    .parse()
                    .unwrap_or_else(|error| {
                        panic!("the said channel is not a number ({error}): {line}")
                    });
                let bytes = lig_hex(&lig_word(&mut words, "said hex", line), line);
                assert!(words.next().is_none(), "a said line has extra words");
                assert_eq!(
                    channel, 0,
                    "the recording holds a say on channel {channel}; none of the seven reads shouts"
                );
                current_lig_section(&mut sections)
                    .says
                    .push((channel, bytes));
            }
            "queue" => {
                let count: usize = lig_word(&mut words, "queue count", line)
                    .parse()
                    .unwrap_or_else(|error| {
                        panic!("the queue count is not a number ({error}): {line}")
                    });
                assert!(words.next().is_none(), "a queue line has extra words");
                current_lig_section(&mut sections).queue = Some(count);
            }
            other => panic!("unknown line in link-inventory-getters.txt: {other}"),
        }
    }

    let names: Vec<&str> = sections.iter().map(|s| s.name.as_str()).collect();
    assert_eq!(
        names,
        ["solo", "link", "child"],
        "the recording's sections are not the three link-inventory-getters facts"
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
    }

    LigRecording { sections, scripts }
}

/// The section the parse is filling: every line but `pin` belongs to the
/// section above it, and a line before any section fails the test.
fn current_lig_section(sections: &mut [LigSection]) -> &mut LigSection {
    sections
        .last_mut()
        .expect("a link-inventory-getters.txt line before any section")
}

/// One stored part for the replay: a blank part with the given uuid, link
/// number and last owner. The link numbers are the pin's own after each
/// section's setup: a solo prim's is 0 (`SceneObjectGroup.cs` 4394's own
/// comment — "If there is only one SOP in a SOG, the LinkNum is zero. I.e., not
/// a linkset." — and `SetRootPart` at 2898), and linking leaves the root at 1
/// and the first child at 2 (4394-4398, 4416 and 4434). `iwGetLastOwner` reads
/// the part's own `LastOwnerID` (5125), so the two prims carry two different
/// ones.
fn lig_part(uuid: Uuid, link_num: i32, last_owner: u128) -> ObjectPart {
    let mut part = crate::xml::blank_part();
    part.uuid = uuid;
    part.link_num = link_num;
    part.last_owner_id = Uuid::from_u128(last_owner);
    part
}

/// A frame holding one group with the given parts. The group's first part is
/// the root the frame's own selections take (`stored_scene.rs`'s `root_local`).
fn lig_frame(parts: Vec<ObjectPart>) -> TerrainFrame {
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
fn start_lig_script(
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
    // sequence whether the first drive ran `state_entry` to the end or a resume
    // drive did after the engine parked the first one.
    let notes = match rx.recv_timeout(LIG_WAIT) {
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
    let says = if ran_state_entry {
        first_says
    } else {
        notes.clone()
    };
    (says, notes)
}

/// Every said line against the recording in the order the pin spoke them: the
/// channel and the bytes both. A say on the wrong channel or an answer of the
/// wrong bytes fails the compare.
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

/// The solo section's stored prim: the four scrambled texture names, the sound,
/// the card, the landmark, the animation, the mask object with its five words
/// and the script's own — ten rows, every one carrying a description, because
/// the pin's description read stops the script on one that does not.
fn lig_solo_part() -> ObjectPart {
    let mut part = lig_part(Uuid::from_u128(LIG_ROOT_UUID), 0, LIG_ROOT_LAST);
    part.items.push(
        LigRow::new(LIG_TEX_A_ITEM, LIG_TEX_A_ASSET, LIG_TEXTURE, "a")
            .desc("sort")
            .build(),
    );
    part.items.push(
        LigRow::new(LIG_TEX_FIRST_ITEM, LIG_TEX_FIRST_ASSET, LIG_TEXTURE, "1st")
            .desc("sort")
            .build(),
    );
    part.items.push(
        LigRow::new(LIG_TEX_A2_ITEM, LIG_TEX_A2_ASSET, LIG_TEXTURE, "A2")
            .desc("sort")
            .build(),
    );
    part.items.push(
        LigRow::new(LIG_TEX_ZZ_ITEM, LIG_TEX_ZZ_ASSET, LIG_TEXTURE, "zz")
            .desc("sort")
            .build(),
    );
    part.items.push(
        LigRow::new(LIG_SOUND_ITEM, LIG_SOUND_ASSET, LIG_SOUND, "Q557Snd")
            .desc("snd desc")
            .perms([
                LIG_FRESH_PERMS,
                LIG_SOUND_CURRENT,
                LIG_FRESH_PERMS,
                LIG_FRESH_PERMS,
                LIG_FRESH_PERMS,
            ])
            .build(),
    );
    part.items.push(
        LigRow::new(LIG_CARD_ITEM, LIG_CARD_ASSET, LIG_NOTECARD, "Q557Card")
            .desc("card desc")
            .last_owner(LIG_CARD_LAST)
            .build(),
    );
    part.items.push(
        LigRow::new(LIG_LAND_ITEM, LIG_LAND_ASSET, LIG_LANDMARK, "Q557Land")
            .desc("land desc")
            .build(),
    );
    part.items.push(
        LigRow::new(LIG_ANIM_ITEM, LIG_ANIM_ASSET, LIG_ANIMATION, "Q557Anim")
            .desc("anim desc")
            .build(),
    );
    part.items.push(
        LigRow::new(LIG_MASK_ITEM, LIG_MASK_ASSET, LIG_OBJECT, "Q557Mask")
            .desc("mask desc")
            .perms(LIG_MASK_PERMS)
            .build(),
    );
    part.items.push(
        LigRow::new(
            LIG_SOLO_SCRIPT_ITEM,
            LIG_SOLO_SCRIPT_ASSET,
            LIG_LSL_TEXT,
            "Q557Script",
        )
        .last_owner(LIG_SCRIPT_LAST)
        .script()
        .build(),
    );
    part
}

/// The solo section: the seven reads over one prim, every answer the function's
/// own return value. A count over the wrong type, a type answered from another
/// item, a name order that is not Halcyon's, a mask index taken as anything but
/// the pin's five arms, a last owner taken as the owner's or the creator's, or a
/// description miss that shouted fails the compare.
#[test]
fn the_solo_section_matches_the_phlox_recording() {
    let recording = lig_recording();
    let section = recording.section("solo");
    let script = recording.script("solo");
    let root = Uuid::from_u128(LIG_ROOT_UUID);
    let frame = lig_frame(vec![lig_solo_part()]);
    let (says, notes) = start_lig_script(&frame, root, LIG_SOLO_SCRIPT_ITEM, script.source);
    assert_said("solo section", &section.says, &says);
    assert_said("solo sink", &section.says, &notes);
}

/// The linkset sections' shared rows: the root's and the child's, the name both
/// hold under different current words and the textures whose merged order the
/// section reads.
fn lig_link_parts(script_on_root: bool, script_item: u128, script_asset: u128) -> Vec<ObjectPart> {
    let mut root = lig_part(Uuid::from_u128(LIG_ROOT_UUID), 1, LIG_ROOT_LAST);
    let mut child = lig_part(Uuid::from_u128(LIG_CHILD_UUID), 2, LIG_CHILD_LAST);
    child.items.push(
        LigRow::new(
            LIG_SHARED_CHILD_ITEM,
            LIG_SHARED_CHILD_ASSET,
            LIG_NOTECARD,
            "Q557Shared",
        )
        .desc("shared desc")
        .last_owner(LIG_CHILD_NOTE_LAST)
        .perms([
            LIG_FRESH_PERMS,
            LIG_MODIFY_COPY_PERMS,
            LIG_FRESH_PERMS,
            LIG_FRESH_PERMS,
            LIG_FRESH_PERMS,
        ])
        .build(),
    );
    child.items.push(
        LigRow::new(
            LIG_CHILD_NOTE_ITEM,
            LIG_CHILD_NOTE_ASSET,
            LIG_NOTECARD,
            "Q557ChildNote",
        )
        .desc("child desc")
        .last_owner(LIG_CHILD_NOTE_LAST)
        .build(),
    );
    child.items.push(
        LigRow::new(LIG_TEX_B_ITEM, LIG_TEX_B_ASSET, LIG_TEXTURE, "b")
            .desc("sort")
            .build(),
    );
    child.items.push(
        LigRow::new(LIG_TEX_C_ITEM, LIG_TEX_C_ASSET, LIG_TEXTURE, "c")
            .desc("sort")
            .build(),
    );
    root.items.push(
        LigRow::new(
            LIG_SHARED_ROOT_ITEM,
            LIG_SHARED_ROOT_ASSET,
            LIG_NOTECARD,
            "Q557Shared",
        )
        .desc("shared desc")
        .last_owner(LIG_CARD_LAST)
        .perms([
            LIG_FRESH_PERMS,
            LIG_TRANSFER_MODIFY_PERMS,
            LIG_FRESH_PERMS,
            LIG_FRESH_PERMS,
            LIG_FRESH_PERMS,
        ])
        .build(),
    );
    root.items.push(
        LigRow::new(
            LIG_ROOT_ONLY_ITEM,
            LIG_ROOT_ONLY_ASSET,
            LIG_NOTECARD,
            "Q557RootOnly",
        )
        .desc("root only")
        .build(),
    );
    root.items.push(
        LigRow::new(LIG_TEX_M_ITEM, LIG_TEX_M_ASSET, LIG_TEXTURE, "m")
            .desc("sort")
            .build(),
    );
    root.items.push(
        LigRow::new(LIG_TEX_Z_ITEM, LIG_TEX_Z_ASSET, LIG_TEXTURE, "z")
            .desc("sort")
            .build(),
    );
    let script = LigRow::new(script_item, script_asset, LIG_LSL_TEXT, "Q557Script")
        .last_owner(LIG_SCRIPT_LAST)
        .script()
        .build();
    if script_on_root {
        root.items.push(script);
    } else {
        child.items.push(script);
    }
    vec![root, child]
}

/// The link section: the child's items answered from the root's script, the two
/// counts that tell the selections apart, the AND of the two prims' current
/// words beside each prim's own, the merged name order beside the root's own,
/// and the past-the-count link's seven empty answers. A read that took one prim
/// instead of the selection, a mask that answered a prim's own word instead of
/// the AND, a per-prim name sort or a miss that answered something but the
/// empty fails the compare.
#[test]
fn the_link_section_matches_the_phlox_recording() {
    let recording = lig_recording();
    let section = recording.section("link");
    let script = recording.script("link");
    let root_uuid = Uuid::from_u128(LIG_ROOT_UUID);
    let frame = lig_frame(lig_link_parts(
        true,
        LIG_LINK_SCRIPT_ITEM,
        LIG_LINK_SCRIPT_ASSET,
    ));
    let (says, notes) = start_lig_script(&frame, root_uuid, LIG_LINK_SCRIPT_ITEM, script.source);
    assert_said("link section", &section.says, &says);
    assert_said("link sink", &section.says, &notes);
}

/// The child section: the same linkset with the script in the child, so
/// `iwGetLastOwner` answers the caller's prim and not the root's and the two
/// selectors answer from a child. A last owner read off the root, the owner or
/// an item fails the compare.
#[test]
fn the_child_section_matches_the_phlox_recording() {
    let recording = lig_recording();
    let section = recording.section("child");
    let script = recording.script("child");
    let child_uuid = Uuid::from_u128(LIG_CHILD_UUID);
    let frame = lig_frame(lig_link_parts(
        false,
        LIG_CHILD_SCRIPT_ITEM,
        LIG_CHILD_SCRIPT_ASSET,
    ));
    let (says, notes) = start_lig_script(&frame, child_uuid, LIG_CHILD_SCRIPT_ITEM, script.source);
    assert_said("child section", &section.says, &says);
    assert_said("child sink", &section.says, &notes);
}
