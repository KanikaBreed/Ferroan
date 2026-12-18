// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT

//! Q558's five P4.G27.2 calls against the pin:
//! `fixtures/script-oracle/iw-search.txt`, written by `tools/script-oracle`
//! from a real Phlox engine on the Tranquillity pin, replayed here on the
//! Ferroan frame through the region-start path (D39: the frame owns the scene
//! state, and the script thread blocks for the answer while this frame thread
//! answers its own request loop).
//!
//! The recording holds four sections, each on its own linkset of a root and two
//! children:
//!
//! - search: `iwSearchLinkInventory` over the whole selection and over one
//!   link, `iwSearchInventory` as the forward it is, the five match types the
//!   two accept, a pattern that matches nothing, the asset-type filter, a link
//!   past the prim count, and the three refused match types — two of them
//!   shouting and one silent.
//! - child: `iwSearchInventory` from a script rezzed into the first child rather
//!   than the root, which is the only place the forward of `m_host.LinkNum` and
//!   a hard-coded root selection answer differently — the root's link number 1
//!   is `LINK_ROOT`, so every case above agrees with a constant and this section
//!   does not.
//! - links: `iwSearchLinksByName` and `iwSearchLinksByDesc` over the same
//!   three prims — the interleaved link-number-and-text answer, `linksOnly` 0
//!   against 1, a pattern that matches nothing, and a refused type from each
//!   with its own wording.
//! - remove: `iwRemoveLinkInventory` from one link and then from `LINK_SET`,
//!   the list after each, a name no prim holds and an absent link.
//!
//! The says are the whole compare: each case says its answer beside its name,
//! and the debug-channel shouts sit in the sequence where the pin spoke them —
//! a refused match type shouts while its expression evaluates, before the say.
//! The queue is 0 everywhere: a notecard removal from a child that holds no
//! script posts nothing (`SceneObjectPartInventory.cs` 1498-1499), and the four
//! searches post nothing either.
//!
//! Each section carries its own script and case list — the four `-cases.txt`
//! files name and express every case — and the recording's own `script` line
//! ties each section to its script's hash; `iw-search.sha256` covers the
//! recording.

use super::*;
use ferroan_scripting::{RegionNote, SceneArgs, SessionId};

/// The pin the recording is of (REFERENCES.md, `OpenSim-Tranquillity`).
const IWS_PIN: &str = "7dbaf74dd6d4c520d31875b7e37a31fade29323a";

/// The longest the replay waits for the frame's first say note.
const IWS_WAIT: Duration = Duration::from_secs(30);

/// The quiet that ends the drain: once a note has arrived, the run's last note
/// follows it well inside this window, and a run that says nothing at all never
/// reaches it. The window is generous because a short one only ever turns a
/// green run red — the compare beside it holds the whole recording, so a drain
/// that stopped early fails on the missing lines and cannot pass quietly.
///
/// A drain is needed at all because a refused match type's shout carries the
/// pin's 15 ms `ChatSleep` (`LSLSystemAPI.cs` 258-261), and the replay's frame
/// runs with that switch on: `EngineThrottles::from_config` answers
/// `defaults()` — both keys true — when the region's config holds no
/// `[InWorldz.Phlox]` section (`throttles.rs` 45-53, 64-67), which is what a
/// frame opened without one gets. The pause hands the rest of the run to a
/// later drive, whose says arrive as a later note.
const IWS_QUIET: Duration = Duration::from_secs(10);

/// The recorded prims of the replay (the oracle's IwSRoot/IwSChildA/IwSChildB).
/// The link numbers are the ones linking leaves: the root 1 and the two
/// children 2 and 3 in the order they were added
/// (`SceneObjectGroup.cs` 4394-4398, 4416, 4434). `iwSearchInventory` forwards
/// `m_host.LinkNum`, the root's 1, and `GetLinkParts`' `case LINK_ROOT` takes
/// it to the root alone (`LSLSystemAPI.cs` 7068-7070).
const IWS_ROOT_UUID: u128 = 0x5580_0001;
const IWS_CHILD_A_UUID: u128 = 0x5580_0002;
const IWS_CHILD_B_UUID: u128 = 0x5580_0003;
const IWS_LINK_ROOT: i32 = 1;
const IWS_LINK_A: i32 = 2;
const IWS_LINK_B: i32 = 3;

/// The three prims' own names and descriptions, which the two link searches
/// read and the recording's `links` section answers from.
const IWS_ROOT_NAME: &str = "aa-root";
const IWS_ROOT_DESC: &str = "alpha root";
const IWS_CHILD_A_NAME: &str = "ab-child";
const IWS_CHILD_A_DESC: &str = "beta child";
const IWS_CHILD_B_NAME: &str = "ba-leaf";
const IWS_CHILD_B_DESC: &str = "gamma leaf";

/// The rezzed script's item id per section, distinct per run so no two sections
/// share a session. The oracle's `RezScriptInto` numbers the item from the
/// harness's own counter, which no case reads; the replay stores one row per
/// section so the part's inventory carries the script the pin's does.
const IWS_ITEM_SEARCH: u128 = 0x5580_0011;
const IWS_ITEM_LINKS: u128 = 0x5580_0012;
const IWS_ITEM_REMOVE: u128 = 0x5580_0013;
const IWS_ITEM_CHILD: u128 = 0x5580_0014;

/// AssetType.LSLText, the type the script's own row carries. Spelled here
/// rather than borrowed from the frame's constant, the way Q432d's replay does,
/// so a wrong constant in the frame reddens a case instead of being copied into
/// the fixture beside the check that should fail it.
const IWS_LSL_TEXT: i32 = 10;

/// AssetType.Notecard and AssetType.Texture (`DefaultConstants.cs` 191-202's
/// INVENTORY_NOTECARD 7 and INVENTORY_TEXTURE 0), the two types the searches'
/// `type` argument carries in the recording.
const IWS_NOTECARD: i32 = 7;
const IWS_TEXTURE: i32 = 0;

/// The debug channel `ShoutError` speaks on (SlConst.cs 77).
const IWS_DEBUG_CHANNEL: i32 = 2147483647;

/// One stored inventory row: a blank row with the fields the searches read — the
/// name and the asset type. No case reads an item's key, creator, permissions or
/// description, so the row carries the blank default for those.
fn iws_row(item_id: u128, asset_type: i32, name: &str) -> crate::objects::InventoryItem {
    let mut row = crate::xml::blank_item(1);
    row.item_id = Uuid::from_u128(item_id);
    row.asset_type = asset_type;
    row.name = name.to_owned();
    row
}

/// The section's script row: the item the region start runs, carrying the
/// inventory type the frame's script paths read.
fn iws_script_row(item_id: u128, name: &str) -> crate::objects::InventoryItem {
    let mut row = iws_row(item_id, IWS_LSL_TEXT, name);
    row.inv_type = INV_TYPE_LSL;
    row
}

/// One stored part for the replay: a blank part with the given uuid, link
/// number, name and description.
fn iws_part(uuid: Uuid, link_num: i32, name: &str, description: &str) -> ObjectPart {
    let mut part = crate::xml::blank_part();
    part.uuid = uuid;
    part.link_num = link_num;
    part.name = name.to_owned();
    part.description = description.to_owned();
    part
}

/// A frame holding one group with the given parts. The group's first part is
/// the root the frame's own selections take (stored_scene.rs's `root_local`).
fn iws_frame(parts: Vec<ObjectPart>) -> TerrainFrame {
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

/// The region start of one stored item through the frame: the answer's says and
/// the sink's notes, the production path's (D39).
fn start_iws_script(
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
    // Every drive hands its says to the sink, in order, and a run whose call
    // answered a pause arrives in more than one note: `start_region_script`'s
    // own contract is that the sink takes the start's says and those of the
    // drives the script thread's scheduler loop runs later, "a sleep's resume"
    // named beside them. Reading the first note alone would compare the opening
    // of a run the recording holds whole.
    let notes = iws_drain(&rx);
    assert!(
        ran_state_entry || !notes.is_empty(),
        "state_entry did not run: the first drive left it unrun and the sink got no say"
    );
    if ran_state_entry {
        assert!(finished, "the region start did not finish");
    }
    (first_says, notes)
}

/// Every note the sink hands over until the run goes quiet, in order. The first
/// note is waited for as long as the whole replay allows and each later one for
/// [`IWS_QUIET`], so a run that says nothing fails the compare beside it and
/// not the wait.
fn iws_drain(rx: &mpsc::Receiver<RegionNote>) -> Vec<HostSay> {
    let mut says: Vec<HostSay> = Vec::new();
    loop {
        let window = if says.is_empty() { IWS_WAIT } else { IWS_QUIET };
        match rx.recv_timeout(window) {
            Ok(RegionNote::Says(mut next)) => says.append(&mut next),
            // The ran-event trace (P4.6): the events this drive ran to
            // completion, in order. The pin's completion list is not what the
            // recording holds and the region's delivery ignores it, so it rides
            // along and is dropped, as the grant test beside it does.
            Ok(RegionNote::Ran(_)) => {}
            Ok(RegionNote::Fault(fault)) => panic!("the drive faulted: {fault}"),
            Ok(RegionNote::Killed { message }) => panic!("the drive was killed: {message}"),
            Err(_) => return says,
        }
    }
}

/// One recorded section: its name, engine, script hash, the said (channel,
/// bytes) pairs in the order the pin spoke them, and the queue the run left.
struct IwsSection {
    name: String,
    engine: String,
    script: String,
    says: Vec<(i32, Vec<u8>)>,
    queue: Option<usize>,
}

/// One section's script source and case list, keyed by the section name.
struct IwsScript {
    name: &'static str,
    source: &'static str,
    cases: Vec<(String, String)>,
    hash: String,
}

/// The recording and its eight input files, every tie checked: the digest over the
/// recording, the pin, the engine, each section's script hash, the per-section
/// case and shout counts, and the queues empty everywhere.
struct IwsRecording {
    sections: Vec<IwsSection>,
    scripts: Vec<IwsScript>,
}

impl IwsRecording {
    fn section(&self, name: &str) -> &IwsSection {
        self.sections
            .iter()
            .find(|section| section.name == name)
            .unwrap_or_else(|| panic!("the recording holds no {name} section"))
    }

    fn script(&self, name: &str) -> &IwsScript {
        self.scripts
            .iter()
            .find(|script| script.name == name)
            .unwrap_or_else(|| panic!("the replay holds no {name} script"))
    }
}

/// One word of a line, panicking with the line's kind when it is missing.
fn iws_word(words: &mut std::str::Split<'_, char>, what: &str, line: &str) -> String {
    words
        .next()
        .unwrap_or_else(|| panic!("a {what} is missing from: {line}"))
        .to_owned()
}

/// Hex bytes, the recording's own encoding.
fn iws_hex(text: &str, line: &str) -> Vec<u8> {
    assert_eq!(text.len() % 2, 0, "an odd-length hex in: {line}");
    (0..text.len() / 2)
        .map(|i| {
            u8::from_str_radix(&text[i * 2..i * 2 + 2], 16)
                .unwrap_or_else(|error| panic!("a hex byte is invalid ({error}): {line}"))
        })
        .collect()
}

fn iws_sha256(bytes: &[u8]) -> String {
    use sha2::{Digest, Sha256};
    Sha256::digest(bytes)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

fn iws_recording() -> IwsRecording {
    let text = include_str!("../../../../../fixtures/script-oracle/iw-search.txt");
    let digest = include_str!("../../../../../fixtures/script-oracle/iw-search.sha256");
    assert_eq!(
        iws_sha256(text.as_bytes()),
        digest.trim(),
        "the digest does not cover the recording"
    );

    // The four scripts and case lists, each hashed against its section's
    // `script` line below.
    let mut scripts: Vec<IwsScript> = Vec::new();
    for (name, source, cases_text) in [
        (
            "search",
            include_str!("../../../../../fixtures/script-oracle/iw-search-search.lsl"),
            include_str!("../../../../../fixtures/script-oracle/iw-search-search-cases.txt"),
        ),
        (
            "child",
            include_str!("../../../../../fixtures/script-oracle/iw-search-child.lsl"),
            include_str!("../../../../../fixtures/script-oracle/iw-search-child-cases.txt"),
        ),
        (
            "links",
            include_str!("../../../../../fixtures/script-oracle/iw-search-links.lsl"),
            include_str!("../../../../../fixtures/script-oracle/iw-search-links-cases.txt"),
        ),
        (
            "remove",
            include_str!("../../../../../fixtures/script-oracle/iw-search-remove.lsl"),
            include_str!("../../../../../fixtures/script-oracle/iw-search-remove-cases.txt"),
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
        scripts.push(IwsScript {
            name,
            source,
            cases,
            hash: iws_sha256(source.as_bytes()),
        });
    }

    let mut sections: Vec<IwsSection> = Vec::new();
    for line in text.lines() {
        let mut words = line.split(' ');
        let kind = words
            .next()
            .unwrap_or_else(|| panic!("an empty line in iw-search.txt"));
        match kind {
            "pin" => {
                assert_eq!(
                    words.next(),
                    Some(IWS_PIN),
                    "iw-search.txt is not the recording at the pin"
                );
                assert!(words.next().is_none(), "a pin line has extra words");
            }
            "section" => {
                let name = iws_word(&mut words, "section name", line);
                assert!(words.next().is_none(), "a section line has extra words");
                sections.push(IwsSection {
                    name,
                    engine: String::new(),
                    script: String::new(),
                    says: Vec::new(),
                    queue: None,
                });
            }
            "engine" => {
                let engine = iws_word(&mut words, "engine name", line);
                assert!(words.next().is_none(), "an engine line has extra words");
                current_iws_section(&mut sections).engine = engine;
            }
            "script" => {
                let hash = iws_word(&mut words, "script hash", line);
                assert!(words.next().is_none(), "a script line has extra words");
                current_iws_section(&mut sections).script = hash;
            }
            "said" => {
                let channel: i32 = iws_word(&mut words, "said channel", line)
                    .parse()
                    .unwrap_or_else(|error| {
                        panic!("the said channel is not a number ({error}): {line}")
                    });
                let bytes = iws_hex(&iws_word(&mut words, "said hex", line), line);
                assert!(words.next().is_none(), "a said line has extra words");
                assert!(
                    channel == 0 || channel == IWS_DEBUG_CHANNEL,
                    "the recording holds a say on channel {channel}"
                );
                current_iws_section(&mut sections)
                    .says
                    .push((channel, bytes));
            }
            "queue" => {
                let count: usize = iws_word(&mut words, "queue count", line)
                    .parse()
                    .unwrap_or_else(|error| {
                        panic!("the queue count is not a number ({error}): {line}")
                    });
                assert!(words.next().is_none(), "a queue line has extra words");
                current_iws_section(&mut sections).queue = Some(count);
            }
            other => panic!("unknown line in iw-search.txt: {other}"),
        }
    }

    let names: Vec<&str> = sections.iter().map(|s| s.name.as_str()).collect();
    assert_eq!(
        names,
        ["search", "child", "links", "remove"],
        "the recording's sections are not the four iw-search facts"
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
        // The section's shout count: the search section's two LSLError refusals
        // (3 and 4; 5 is silent), the link section's three (3 and 5 from the
        // name search, 4 from the description search), and the child's and the
        // remove's none — neither of them carries a refused type or a miss.
        let expected_debug = match section.name.as_str() {
            "search" => 2,
            "child" => 0,
            "links" => 3,
            "remove" => 0,
            other => panic!("the recording holds an unexpected {other} section"),
        };
        let debug = section
            .says
            .iter()
            .filter(|(channel, _)| *channel == IWS_DEBUG_CHANNEL)
            .count();
        assert_eq!(
            debug, expected_debug,
            "the {} section recorded {debug} debug-channel says, the run's refusals shout {expected_debug}",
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

    IwsRecording { sections, scripts }
}

/// The section the parse is filling: every line but `pin` belongs to the
/// section above it, and a line before any section fails the test.
fn current_iws_section(sections: &mut [IwsSection]) -> &mut IwsSection {
    sections
        .last_mut()
        .expect("an iw-search.txt line before any section")
}

/// Every said line against the recording in the order the pin spoke them: the
/// channel and the bytes both, the debug-channel shouts sitting beside the case
/// says they preceded. A say on the wrong channel, an answer of the wrong bytes,
/// or a shout spoken after the say that follows it fails the compare.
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

/// The search section's item ids, the oracle's own. They are invisible in the
/// recording — every case matches items by name and filters by asset type — but
/// the replay stores the same rows at the same ids, so a handler that read an
/// item's id could not pass on one scene and fail on the other.
const IWS_ITEM_1: u128 = 0x5580_0101;
const IWS_ITEM_2: u128 = 0x5580_0102;
const IWS_ITEM_3: u128 = 0x5580_0103;
const IWS_ITEM_4: u128 = 0x5580_0104;
const IWS_ITEM_5: u128 = 0x5580_0105;
const IWS_ITEM_6: u128 = 0x5580_0106;
const IWS_ITEM_TEX: u128 = 0x5580_0107;

/// The remove section's item ids, the oracle's own. **Both** children hold two
/// notecards named "card", so the section's removals witness the pin's `break`
/// after the first hit in a part's inventory (`LSLSystemAPI.cs` 6050-6058) and
/// Halcyon's one-removal-per-prim rule (5498-5503): `after_a` answers
/// `[card,keep-a]` with the second copy still on the first child, `after_all`
/// the second copy still on the second child, and `after_set_again` the list
/// after a second `LINK_SET` removal took it.
const IWS_CARD_A: u128 = 0x5580_0111;
const IWS_CARD_B: u128 = 0x5580_0112;
const IWS_KEEP_A: u128 = 0x5580_0113;
const IWS_KEEP_B: u128 = 0x5580_0114;
const IWS_KEEP_ROOT: u128 = 0x5580_0115;
const IWS_CARD_A2: u128 = 0x5580_0116;
const IWS_CARD_B2: u128 = 0x5580_0117;

/// The child section's item ids, the oracle's own: the root's one notecard and
/// the two on the first child.
const IWS_ROOT_CARD: u128 = 0x5580_0121;
const IWS_A_ONE: u128 = 0x5580_0122;
const IWS_A_TWO: u128 = 0x5580_0123;

/// The timeout test's own item ids: the notecard whose name answers the
/// pattern and the two whose names time out on it.
const IWS_TIMEOUT_KEEP: u128 = 0x5580_0141;
const IWS_TIMEOUT_EVIL_A: u128 = 0x5580_0142;
const IWS_TIMEOUT_EVIL_B: u128 = 0x5580_0143;

/// The search section: the LSL order across three prims, the two selections, the
/// forward `iwSearchInventory` is, the type filter, a link past the count, the
/// five match types, a pattern that matches nothing and the three refused types.
/// A selection that took the wrong prim, an order that was the selection's own
/// or an ordinal one, a type filter read off the inventory type instead of the
/// asset type, a refused type answered silently or with the wrong wording, or a
/// miss treated as the empty pattern fails the compare.
#[test]
fn the_search_section_matches_the_phlox_recording() {
    let recording = iws_recording();
    let section = recording.section("search");
    let script = recording.script("search");
    let root_uuid = Uuid::from_u128(IWS_ROOT_UUID);
    let mut root = iws_part(root_uuid, IWS_LINK_ROOT, IWS_ROOT_NAME, IWS_ROOT_DESC);
    root.items.push(iws_row(IWS_ITEM_1, IWS_NOTECARD, "1"));
    root.items.push(iws_row(IWS_ITEM_2, IWS_NOTECARD, "ab"));
    root.items
        .push(iws_script_row(IWS_ITEM_SEARCH, "q558script"));
    let mut child_a = iws_part(
        Uuid::from_u128(IWS_CHILD_A_UUID),
        IWS_LINK_A,
        IWS_CHILD_A_NAME,
        IWS_CHILD_A_DESC,
    );
    child_a.items.push(iws_row(IWS_ITEM_3, IWS_NOTECARD, "_x"));
    child_a.items.push(iws_row(IWS_ITEM_4, IWS_NOTECARD, "b"));
    let mut child_b = iws_part(
        Uuid::from_u128(IWS_CHILD_B_UUID),
        IWS_LINK_B,
        IWS_CHILD_B_NAME,
        IWS_CHILD_B_DESC,
    );
    child_b.items.push(iws_row(IWS_ITEM_5, IWS_NOTECARD, "A"));
    child_b.items.push(iws_row(IWS_ITEM_6, IWS_NOTECARD, "ba"));
    child_b
        .items
        .push(iws_row(IWS_ITEM_TEX, IWS_TEXTURE, "tex"));
    let frame = iws_frame(vec![root, child_a, child_b]);
    let (says, notes) = start_iws_script(&frame, root_uuid, IWS_ITEM_SEARCH, script.source);
    assert_said("search section", &section.says, &notes);
    assert!(
        notes.starts_with(&says),
        "the search section's first drive said {} lines and the sink's notes do not open with them, the whole run having said {}",
        says.len(),
        notes.len()
    );
}

/// The child section, and the reason it is a section of its own: `iwSearchInventory`
/// from a script rezzed into the **first child** rather than the root. Every
/// other `iwSearchInventory` case in the recording runs from the root, whose link
/// number 1 is exactly `LINK_ROOT`, so the pin's forward of `m_host.LinkNum`
/// (5956) and a handler that hard-coded the root selection answer every one of
/// those lines identically and only this section tells them apart. A handler that
/// read the root's link number instead of its host's answers `[root-card]` to the
/// first case and to the second, where the pin answers the child's own two and
/// the empty list; one that took the group's first part answers the same; and one
/// that searched the whole selection answers `[root-card,a-one,a-two]` to the
/// first, which is what the third case records for `LINK_SET` from the same host.
#[test]
fn the_child_section_matches_the_phlox_recording() {
    let recording = iws_recording();
    let section = recording.section("child");
    let script = recording.script("child");
    let child_a_uuid = Uuid::from_u128(IWS_CHILD_A_UUID);
    let mut root = iws_part(
        Uuid::from_u128(IWS_ROOT_UUID),
        IWS_LINK_ROOT,
        IWS_ROOT_NAME,
        IWS_ROOT_DESC,
    );
    root.items
        .push(iws_row(IWS_ROOT_CARD, IWS_NOTECARD, "root-card"));
    let mut child_a = iws_part(child_a_uuid, IWS_LINK_A, IWS_CHILD_A_NAME, IWS_CHILD_A_DESC);
    child_a
        .items
        .push(iws_row(IWS_A_ONE, IWS_NOTECARD, "a-one"));
    child_a
        .items
        .push(iws_row(IWS_A_TWO, IWS_NOTECARD, "a-two"));
    // The script goes in the child, not the root: that is this section's whole
    // point, and the row's asset type keeps it out of every type-7 answer.
    child_a
        .items
        .push(iws_script_row(IWS_ITEM_CHILD, "q558script"));
    let child_b = iws_part(
        Uuid::from_u128(IWS_CHILD_B_UUID),
        IWS_LINK_B,
        IWS_CHILD_B_NAME,
        IWS_CHILD_B_DESC,
    );
    let frame = iws_frame(vec![root, child_a, child_b]);
    let (says, notes) = start_iws_script(&frame, child_a_uuid, IWS_ITEM_CHILD, script.source);
    assert_said("child section", &section.says, &notes);
    assert!(
        notes.starts_with(&says),
        "the child section's first drive said {} lines and the sink's notes do not open with them, the whole run having said {}",
        says.len(),
        notes.len()
    );
}

/// The link section: the two functions over the same three prims, the
/// interleaved answer, `linksOnly` 0 against 1, the two texts each searches and
/// the two refusals' own wordings. A handler that searched the name for both,
/// carried one function's refusal text into the other, read the description as
/// the name, dropped the link number or the text from the answer, or took
/// `linksOnly` as a truthiness instead of `== 0` fails the compare.
#[test]
fn the_links_section_matches_the_phlox_recording() {
    let recording = iws_recording();
    let section = recording.section("links");
    let script = recording.script("links");
    let root_uuid = Uuid::from_u128(IWS_ROOT_UUID);
    let mut root = iws_part(root_uuid, IWS_LINK_ROOT, IWS_ROOT_NAME, IWS_ROOT_DESC);
    root.items
        .push(iws_script_row(IWS_ITEM_LINKS, "q558script"));
    let child_a = iws_part(
        Uuid::from_u128(IWS_CHILD_A_UUID),
        IWS_LINK_A,
        IWS_CHILD_A_NAME,
        IWS_CHILD_A_DESC,
    );
    let child_b = iws_part(
        Uuid::from_u128(IWS_CHILD_B_UUID),
        IWS_LINK_B,
        IWS_CHILD_B_NAME,
        IWS_CHILD_B_DESC,
    );
    let frame = iws_frame(vec![root, child_a, child_b]);
    let (says, notes) = start_iws_script(&frame, root_uuid, IWS_ITEM_LINKS, script.source);
    assert_said("links section", &section.says, &notes);
    assert!(
        notes.starts_with(&says),
        "the links section's first drive said {} lines and the sink's notes do not open with them, the whole run having said {}",
        says.len(),
        notes.len()
    );
}

/// The remove section: one link and then `LINK_SET`, the list after each, a name
/// no prim holds and an absent link. **Both** children hold two notecards named
/// "card", which is what makes the one-removal-per-prim rule a witness and not
/// a claim: a remove that took the root only, that took every prim whatever the
/// link number named, that took more than one item per prim — the pin's `break`
/// after the first hit in a part's inventory (`LSLSystemAPI.cs` 6050-6058) — or
/// that answered the absent link as the whole selection fails the compare; so
/// does a remove that touched a prim the selection did not name, and a remove
/// that took one item per name or per prim per session instead of per call
/// fails `after_all` or `after_set_again`.
#[test]
fn the_remove_section_matches_the_phlox_recording() {
    let recording = iws_recording();
    let section = recording.section("remove");
    let script = recording.script("remove");
    let root_uuid = Uuid::from_u128(IWS_ROOT_UUID);
    let mut root = iws_part(root_uuid, IWS_LINK_ROOT, IWS_ROOT_NAME, IWS_ROOT_DESC);
    root.items
        .push(iws_row(IWS_KEEP_ROOT, IWS_NOTECARD, "keep-root"));
    root.items
        .push(iws_script_row(IWS_ITEM_REMOVE, "q558script"));
    let mut child_a = iws_part(
        Uuid::from_u128(IWS_CHILD_A_UUID),
        IWS_LINK_A,
        IWS_CHILD_A_NAME,
        IWS_CHILD_A_DESC,
    );
    child_a
        .items
        .push(iws_row(IWS_CARD_A, IWS_NOTECARD, "card"));
    // The second "card" on each child, at the oracle's own second ids: the
    // removals below take one per prim per call, so the post-removal searches
    // answer with a copy still present.
    child_a
        .items
        .push(iws_row(IWS_CARD_A2, IWS_NOTECARD, "card"));
    child_a
        .items
        .push(iws_row(IWS_KEEP_A, IWS_NOTECARD, "keep-a"));
    let mut child_b = iws_part(
        Uuid::from_u128(IWS_CHILD_B_UUID),
        IWS_LINK_B,
        IWS_CHILD_B_NAME,
        IWS_CHILD_B_DESC,
    );
    child_b
        .items
        .push(iws_row(IWS_CARD_B, IWS_NOTECARD, "card"));
    child_b
        .items
        .push(iws_row(IWS_CARD_B2, IWS_NOTECARD, "card"));
    child_b
        .items
        .push(iws_row(IWS_KEEP_B, IWS_NOTECARD, "keep-b"));
    let frame = iws_frame(vec![root, child_a, child_b]);
    let (says, notes) = start_iws_script(&frame, root_uuid, IWS_ITEM_REMOVE, script.source);
    assert_said("remove section", &section.says, &notes);
    assert!(
        notes.starts_with(&says),
        "the remove section's first drive said {} lines and the sink's notes do not open with them, the whole run having said {}",
        says.len(),
        notes.len()
    );
}

/// A part uuid no stored part carries, so the selection is empty and the
/// silent refusal's answer cannot depend on the matcher.
const IWS_GONE: u128 = 0xdead;

/// One scene call over the frame's own request channel — the shape the
/// bridge's calls take and the route the frame's loop answers, so what is
/// observed here is the answer the script reads and not a handler's return
/// value taken in place.
fn iws_call_answer(frame: &TerrainFrame, call: SceneCall) -> SceneAnswer {
    let (tx, rx) = mpsc::channel();
    frame
        .request(Request::ScriptScene { call, reply: tx })
        .expect("the frame is running");
    rx.recv_timeout(IWS_WAIT).expect("the frame did not answer")
}

/// The replay's three prims in a frame opened with `[InWorldz.Phlox]`'s
/// `ChatThrottle` at the given value. `None` adds no `[InWorldz.Phlox]`
/// section at all, which is the shape the recording's own harness and this
/// file's replay both have: `EngineThrottles::from_config` answers
/// `defaults()` — both keys true — when the section is absent
/// (`crates/ferroan-scripting/src/throttles.rs` 64-67, the key's default at
/// `PhloxEngine.cs` 185 and 304).
fn iws_chat_frame(chat_throttle: Option<bool>) -> TerrainFrame {
    let mut text = String::from("[Startup]\nphysics = Jolt\n");
    if let Some(on) = chat_throttle {
        text.push_str("\n[InWorldz.Phlox]\nChatThrottle = ");
        text.push_str(if on { "true" } else { "false" });
        text.push('\n');
    }
    let config = Config::parse(&text).expect("the region ini parses");
    // One notecard on the root, so an item search has a candidate to match:
    // `pattern_kept` reaches the matcher once per candidate, and an empty
    // selection would answer the empty list and pass a handler that never
    // matched at all. The pause test's owner is a part nothing carries, so its
    // selection is empty either way and this row changes nothing there.
    let mut root = iws_part(
        Uuid::from_u128(IWS_ROOT_UUID),
        IWS_LINK_ROOT,
        IWS_ROOT_NAME,
        IWS_ROOT_DESC,
    );
    root.items.push(iws_row(IWS_ITEM_1, IWS_NOTECARD, "1"));
    let group = ObjectGroup {
        from_item_id: Uuid::nil(),
        rez_parameter: None,
        parts: vec![
            root,
            iws_part(
                Uuid::from_u128(IWS_CHILD_A_UUID),
                IWS_LINK_A,
                IWS_CHILD_A_NAME,
                IWS_CHILD_A_DESC,
            ),
            iws_part(
                Uuid::from_u128(IWS_CHILD_B_UUID),
                IWS_LINK_B,
                IWS_CHILD_B_NAME,
                IWS_CHILD_B_DESC,
            ),
        ],
    };
    TerrainFrame::with_object_settings(
        None,
        None,
        Arc::new(vec![group]),
        None,
        PhysicsScaleLimits::default(),
        true,
        true,
        String::new(),
        config,
    )
    .expect("the frame opens on the region's ini")
}

/// The pause the pin's `ChatSleep` rides, read on both sides of the switch.
///
/// The recording cannot hold it and no mutation of the replay above can go
/// red on it: the oracle records the said text and the queue and carries no
/// timing, so the compare is insensitive to `sleep_ms` by construction
/// (`docs/found/Q558.md` records that, and why). This test is the witness the
/// recording cannot be, and it holds Ferroan's side of the bridge against the
/// pin's own pair — `AnErrorHalcyonPausedOnPauses15Ms`
/// (`ErrorPauseTests.cs` 245-251) with `ChatThrottle` on and
/// `WithChatThrottleOffAnErrorDoesNotPause` (255-261) with it off — over all
/// four texts the row speaks, and over the fifth refusal the pin measures at
/// 0 ms (`LinkInventoryOrderTests.cs` 121-124), which carries no
/// `ValueDelayed` at all and so no pause and no shout.
///
/// The four shout texts are written out rather than built with the frame's own
/// `script_error_shout`, so `ShoutError`'s `Script error: ` prefix (658-663)
/// and `LSLError`'s `LSL Runtime Error: ` (277) are pinned by this test and
/// not copied into it from the code under test.
#[test]
fn the_refusal_pauses_with_the_chat_throttle_and_the_silent_one_does_not() {
    const COUNT: &str = "IW_MATCH_COUNT is not a valid matching type for iwSearchInventory or iwSearchLinkInventory.";
    const COUNT_REGEX: &str = "IW_MATCH_COUNT_REGEX is not a valid matching type for iwSearchInventory or iwSearchLinkInventory.";

    // Three switch states, because the section's absence and the key's
    // presence are two readings of one default: a frame opened with no
    // `[InWorldz.Phlox]` section and one opened with the key at `true` must
    // agree, and only the third state drops the pause.
    for (chat_throttle, sleep_ms) in [
        (Option::<bool>::None, 15u32),
        (Some(true), 15),
        (Some(false), 0),
    ] {
        let frame = iws_chat_frame(chat_throttle);
        let cases: Vec<(i32, SceneArgs, String)> = vec![
            (
                SCENE_SEARCH_INVENTORY,
                SceneArgs {
                    ints: vec![IWS_NOTECARD, 3],
                    texts: vec![b"a".to_vec()],
                    ..SceneArgs::default()
                },
                format!("Script error: LSL Runtime Error: {COUNT}"),
            ),
            (
                SCENE_SEARCH_INVENTORY,
                SceneArgs {
                    ints: vec![IWS_NOTECARD, 4],
                    texts: vec![b"a".to_vec()],
                    ..SceneArgs::default()
                },
                format!("Script error: LSL Runtime Error: {COUNT_REGEX}"),
            ),
            (
                SCENE_SEARCH_LINKS_BY_NAME,
                SceneArgs {
                    ints: vec![3, 0],
                    texts: vec![b"a".to_vec()],
                    ..SceneArgs::default()
                },
                "Script error: IW_MATCH_COUNT/REGEX not valid for iwSearchLinksByName".to_owned(),
            ),
            (
                SCENE_SEARCH_LINKS_BY_DESC,
                SceneArgs {
                    ints: vec![4, 0],
                    texts: vec![b"a".to_vec()],
                    ..SceneArgs::default()
                },
                "Script error: IW_MATCH_COUNT/REGEX not valid for iwSearchLinksByDesc".to_owned(),
            ),
        ];
        for (func, args, shout) in cases {
            let answer = iws_call_answer(
                &frame,
                SceneCall {
                    func,
                    session: SessionId::Item(Uuid::nil()),
                    owner: SceneOwner::Part(Uuid::from_u128(IWS_GONE)),
                    item: None,
                    args,
                },
            );
            assert_eq!(
                answer,
                SceneAnswer::ValueDelayed {
                    value: SceneValue::List(Vec::new()),
                    sleep_ms,
                    shout: Some(shout),
                },
                "call {func} is not the pin's paused answer with ChatThrottle {chat_throttle:?}"
            );
        }

        // The silent refusal. A plain `Value` is the whole assertion: the pin
        // measures this one at 0 ms, and a `ValueDelayed` with `sleep_ms: 0`
        // would carry a shout the pin does not speak.
        //
        // This case witnesses the pause and not the refusal. The owner is gone,
        // so a search that ran instead of being refused would answer the empty
        // list here too and this assertion would still hold; what reddens a
        // fall-through is the recording's `refused_above_empty`, whose owner is
        // a live part holding names an empty pattern keeps.
        let answer = iws_call_answer(
            &frame,
            SceneCall {
                func: SCENE_SEARCH_INVENTORY,
                session: SessionId::Item(Uuid::nil()),
                owner: SceneOwner::Part(Uuid::from_u128(IWS_GONE)),
                item: None,
                args: SceneArgs {
                    ints: vec![IWS_NOTECARD, 5],
                    texts: vec![b"a".to_vec()],
                    ..SceneArgs::default()
                },
            },
        );
        assert_eq!(
            answer,
            SceneAnswer::Value(SceneValue::List(Vec::new())),
            "the silent refusal of type 5 carries a pause or a shout with ChatThrottle {chat_throttle:?}"
        );
    }
}

/// The regex timeout, which drops the timed-out name and lets the script go on
/// — the frame-side half of a shape no recording can carry.
///
/// `iwMatchString` catches `RegexMatchTimeoutException` around a single match,
/// shouts `ScriptRegex.TimedOutMessage` through `ShoutError` (15649-15653 over
/// `ScriptRegex.cs` 21-23: a 250 ms match deadline and the text `regex timed
/// out`, under the `Script error: ` prefix at 658-663) and answers 0, so the
/// candidate goes and the search runs on. The pin raises the shout once per
/// candidate and the bridge carries one shout per answer — the divergence
/// `docs/found/Q558.md` records — and this test holds both halves: two names
/// time out and exactly one shout rides the answer, while the name that answers
/// is kept. The pattern is the catastrophic-backtracking one Q347's own timeout
/// tests use — `(a+)+b` on a run of `a` with no `b`, in
/// `the_timeout_shouts_and_answers_zero` and
/// `the_timeout_empties_the_list_and_shouts` of
/// `crates/ferroan-scripting/src/functions/regex.rs` — whose walk cannot finish
/// inside the deadline on any host; the recording cannot carry the shape, so
/// the test drives both families over the frame's own request channel — the
/// route the bridge's calls take — and asserts the whole `ValueDelayed` against
/// the pin's text.
#[test]
fn a_timed_out_name_is_dropped_and_rides_one_shout() {
    // The evil subject and pattern: `(a+)+b` wrapped `^(a+)+b$` (15665) on a
    // run of `a` with no `b` backtracks past every deadline.
    let evil = "a".repeat(40);
    let shout = "Script error: regex timed out".to_owned();

    // One group for both families: the root carries the evil name, which the
    // link searches read, and holds the two evil notecards beside one that
    // answers, which the item searches read; the child carries the name that
    // answers the link search.
    let root_uuid = Uuid::from_u128(IWS_ROOT_UUID);
    let mut root = iws_part(root_uuid, IWS_LINK_ROOT, &evil, IWS_ROOT_DESC);
    root.items
        .push(iws_row(IWS_TIMEOUT_KEEP, IWS_NOTECARD, "ab"));
    root.items
        .push(iws_row(IWS_TIMEOUT_EVIL_A, IWS_NOTECARD, &evil));
    root.items
        .push(iws_row(IWS_TIMEOUT_EVIL_B, IWS_NOTECARD, &evil));
    let child_a = iws_part(
        Uuid::from_u128(IWS_CHILD_A_UUID),
        IWS_LINK_A,
        "ab",
        IWS_CHILD_A_DESC,
    );
    let frame = iws_frame(vec![root, child_a]);

    // The item family: `iwSearchLinkInventory` over the root's own notecards.
    // The two evil names time out and are dropped, the answering one is kept,
    // and the one shout rides the answer — a handler that kept a timed-out
    // candidate answers `[a…a,ab]`, one that swallowed the shout answers a
    // plain `Value`, and one that carried a shout per candidate cannot, the
    // answer holding one.
    let answer = iws_call_answer(
        &frame,
        SceneCall {
            func: SCENE_SEARCH_LINK_INVENTORY,
            session: SessionId::Item(Uuid::nil()),
            owner: SceneOwner::Part(root_uuid),
            item: None,
            args: SceneArgs {
                ints: vec![IWS_LINK_ROOT, IWS_NOTECARD, 2],
                texts: vec![b"(a+)+b".to_vec()],
                ..SceneArgs::default()
            },
        },
    );
    assert_eq!(
        answer,
        SceneAnswer::ValueDelayed {
            value: SceneValue::List(vec![ListValue::Text(b"ab".to_vec())]),
            sleep_ms: 0,
            shout: Some(shout.clone()),
        },
        "the item search did not drop the timed-out names and ride one shout"
    );

    // The link family: `iwSearchLinksByName` over the group, where the
    // timed-out candidate is a part's own name. The root's name goes, the
    // child's is kept at its link number, and the one shout rides.
    let answer = iws_call_answer(
        &frame,
        SceneCall {
            func: SCENE_SEARCH_LINKS_BY_NAME,
            session: SessionId::Item(Uuid::nil()),
            owner: SceneOwner::Part(root_uuid),
            item: None,
            args: SceneArgs {
                ints: vec![2, 1],
                texts: vec![b"(a+)+b".to_vec()],
                ..SceneArgs::default()
            },
        },
    );
    assert_eq!(
        answer,
        SceneAnswer::ValueDelayed {
            value: SceneValue::List(vec![ListValue::Int(IWS_LINK_A)]),
            sleep_ms: 0,
            shout: Some(shout),
        },
        "the link search did not drop the timed-out name and ride one shout"
    );
}

/// The pattern that does not parse, which leaves the search entirely — the
/// frame-side half of a mapping the recording cannot carry.
///
/// `ScriptRegex.Create("^" + pattern + "$")` (15665) throws on a pattern the
/// engine cannot compile and `iwMatchString` catches only the timeout
/// (15649-15653), so the throw leaves the matcher, the search and the Phlox
/// call together. Ferroan's `iw_match_string` answers `RegexOutcome::Die` with
/// the engine's own text and both search rules turn that into
/// `SceneAnswer::Failed`, which stops the script the way Q347's
/// `the_bad_pattern_stops_the_script_with_the_engine_text` holds for the bare
/// call (`crates/ferroan-scripting/src/functions/regex.rs` 967-980) and the
/// way the shim's own kill text is already pinned at `executor.rs`
/// 9969-9981. The recording cannot carry the shape — the harness records a
/// script that dies as a lost run rather than as a `said` line, which is why
/// `docs/found/Q558.md` leaves it out of the set and this test holds it
/// instead — and a handler that swallowed the die into an empty list, or into
/// a `Value` the script would read as an answer, goes red here.
///
/// The expected wording is the anchored form's and not the caller's: the wrap
/// adds `^` and `$`, so `(a` answers the text for `^(a$` at offset 4, the
/// string Q347's own control at `executor.rs` 9975-9981 pins.
#[test]
fn an_unparseable_pattern_stops_both_search_families_with_the_engine_text() {
    let frame = iws_chat_frame(None);
    let root = Uuid::from_u128(IWS_ROOT_UUID);
    // Type 2 is the only match type that reaches the regex, and the wrap is
    // what makes the pattern unparseable, so both families are probed through
    // it: the rule both item searches run and the one the two link searches
    // run, which are two call sites of the one `pattern_kept`.
    for (func, args) in [
        (
            SCENE_SEARCH_INVENTORY,
            SceneArgs {
                ints: vec![IWS_NOTECARD, 2],
                texts: vec![b"(a".to_vec()],
                ..SceneArgs::default()
            },
        ),
        (
            SCENE_SEARCH_LINKS_BY_NAME,
            SceneArgs {
                ints: vec![2, 0],
                texts: vec![b"(a".to_vec()],
                ..SceneArgs::default()
            },
        ),
    ] {
        let answer = iws_call_answer(
            &frame,
            SceneCall {
                func,
                session: SessionId::Item(Uuid::nil()),
                owner: SceneOwner::Part(root),
                item: None,
                args,
            },
        );
        assert_eq!(
            answer,
            SceneAnswer::Failed("Invalid pattern '^(a$' at offset 4. Not enough )'s.".into()),
            "call {func} did not stop the script with the engine's own text"
        );
    }
}

/// The gone host, whose answer no recording reaches: the harness rez's its
/// script into a live part and removes none mid-run. The pin throws for three
/// of the five — `m_host.LinkNum` at 5956 and `m_host.ParentGroup.Parts` at
/// 18500 and 18520 are unguarded — while the bridge has no throw for a scene
/// read (Q432c's rule, D181's gone-part clause), so all five answer their
/// empty or void value and the script goes on; `docs/found/Q558.md` records
/// the divergence. This test holds Ferroan's side of the rule: the two calls
/// that reach the host through `GetLinkParts`' null-group leg (7052-7053)
/// answer what the pin's null host answers, and the three that throw answer
/// the recorded divergence. Beside Q535's and Q369's gone-part tests, and
/// reddened by a handler that refused a gone host, that answered a
/// non-empty selection or that stopped the script.
#[test]
fn a_gone_host_answers_the_empty_list_and_the_remove_nothing() {
    // A frame holding the replay's root prim, and an owner no stored part
    // carries: the gone shape every call below takes.
    let frame = iws_frame(vec![iws_part(
        Uuid::from_u128(IWS_ROOT_UUID),
        IWS_LINK_ROOT,
        IWS_ROOT_NAME,
        IWS_ROOT_DESC,
    )]);

    // The four searches, each at the recording's own INCLUDE type (-2), so no
    // refusal stands between the call and the selection: the empty list is
    // the gone host's answer and not a candidate's, and the matcher never
    // runs because there is nothing to match.
    let gone = Uuid::from_u128(IWS_GONE);
    let searches = [
        (
            SCENE_SEARCH_INVENTORY,
            SceneArgs {
                ints: vec![IWS_NOTECARD, -2],
                texts: vec![b"card".to_vec()],
                ..SceneArgs::default()
            },
        ),
        (
            SCENE_SEARCH_LINK_INVENTORY,
            SceneArgs {
                ints: vec![IWS_LINK_ROOT, IWS_NOTECARD, -2],
                texts: vec![b"card".to_vec()],
                ..SceneArgs::default()
            },
        ),
        (
            SCENE_SEARCH_LINKS_BY_NAME,
            SceneArgs {
                ints: vec![-2, 0],
                texts: vec![b"alpha".to_vec()],
                ..SceneArgs::default()
            },
        ),
        (
            SCENE_SEARCH_LINKS_BY_DESC,
            SceneArgs {
                ints: vec![-2, 0],
                texts: vec![b"alpha".to_vec()],
                ..SceneArgs::default()
            },
        ),
    ];
    for (func, args) in searches {
        let answer = iws_call_answer(
            &frame,
            SceneCall {
                func,
                session: SessionId::Item(Uuid::nil()),
                owner: SceneOwner::Part(gone),
                item: None,
                args,
            },
        );
        assert_eq!(
            answer,
            SceneAnswer::Value(SceneValue::List(Vec::new())),
            "call {func} did not answer the gone host with the empty list"
        );
    }

    // The remove over `LINK_SET` (-1): nothing. The pin's own null host
    // answers it the same way through `GetLinkParts`' yield break, and
    // Ferroan's walk over an empty selection removes nothing and answers the
    // void.
    let answer = iws_call_answer(
        &frame,
        SceneCall {
            func: SCENE_REMOVE_LINK_INVENTORY,
            session: SessionId::Item(Uuid::nil()),
            owner: SceneOwner::Part(gone),
            item: None,
            args: SceneArgs {
                ints: vec![-1],
                texts: vec![b"card".to_vec()],
                ..SceneArgs::default()
            },
        },
    );
    assert_eq!(
        answer,
        SceneAnswer::Value(SceneValue::Void),
        "the remove did not answer the gone host with nothing"
    );
}
