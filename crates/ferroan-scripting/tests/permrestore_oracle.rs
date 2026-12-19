// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT

//! P4.19l's restored-permissions recording, `fixtures/script-oracle/permrestore.txt`,
//! and the three documents behind it.
//!
//! This row records and verifies the C# side only, on the pattern Q265 (P4.19i)
//! set and the manager's #513 decision behind it: "record and verify the C# side
//! here; the full Rust match against the file belongs to" the row that implements
//! the behavior. Here that row is P4.13d (Q250), whose pass rule the plan makes
//! this file: Ferroan reads the `<Variables>` document's globals, state and
//! running as of P4.13a/Q247, and its `<Permissions>` element as of
//! P4.13d/Q250 — whose Rust match `tests/permrestore_restore.rs` takes this
//! file as its pass rule — and the coverage check at the end classifies every
//! recorded line by its key and its count, so a line of a new kind cannot
//! arrive unclaimed while P4.13d/Q250 owns the whole of it.
//!
//! What is checked is that the recording is a faithful record of the fixtures it
//! was made from, and that it carries the two facts the row names:
//!
//! - the digest is the set's own, `permrestore.sha256`, the SHA-256 of
//!   `permrestore.txt` alone;
//! - the recording names Pin10, hashes `permrestore.lsl`, and names the engine
//!   the document sections ended up on. That name is not a label the tool
//!   writes: the harness asks every script module registered on the scene
//!   whether it holds the item — the region's own walk, `SceneBase.cs` 505 and
//!   `Scene.Inventory.cs` 176-190 — and records the name the module that
//!   answers reports. Each document section carries the engine the run asked
//!   `CreateScriptInstances` for beside the engine that answered, so the two
//!   lines together are the evidence that the document alone moved the script;
//! - each document section hashes the document it was fed, and its
//!   `perms-granter` and `perms-mask` are what the pin's reader keeps of that
//!   document's `<Permissions granter mask/>`. The reader's Permissions case
//!   (`processXstate`, `XMRInstCtor.cs` 1058-1080) parses the mask, reads the
//!   granter only inside `if (mask != 0)`, and takes the grant only inside
//!   `if (!granter.IsZero())`; the granter and the mask start at the zero key
//!   and 0 (814-815) and are assigned to the item unconditionally (1107-1110).
//!   The grant section's document therefore keeps both, the empty section's —
//!   a granter key behind a zero mask — keeps neither, because the mask gate
//!   means the granter is not read, and the zerogranter section's — a non-zero
//!   mask behind the zero key — keeps neither, because the granter gate
//!   rejects it. An implementation that read the granter regardless of the
//!   mask, or kept the mask regardless of the granter, or swapped the two
//!   attributes, would not match those three sections;
//! - the script's own reads agree with what the engine holds: each document
//!   section's `said` lines are the mask and the key the running script read
//!   back in its region-start `changed` event, and `state-entry none` holds
//!   because the script has a `state_entry` whose marker would otherwise be
//!   there — the script was restored, not started;
//! - the denial section is the empty-mask denial P4.19h recorded, byte for
//!   byte: its DEBUG_CHANNEL line is the same line `permissions.txt` carries,
//!   and the mask and key the fresh run reads around it are the empty ones.
//!   The denial can only come from Phlox — YEngine's `llTakeControls` is a
//!   silent no-op on an empty mask (`LSL_Api.cs` 4117-4139), and the oracle is
//!   Phlox (D124), whose permission flow Ferroan's session follows (P4.12) —
//!   so that section runs the same script rezzed fresh on Phlox and carries
//!   the engine it ran on.
//!
//! The reader is the pin's `processXstate`
//! (`Source/OpenSim.Region.ScriptEngine.YEngine/XMRInstCtor.cs` 800-1147),
//! reached through `YEngine.SetXMLState` (`XMREngine.cs` 1176-1229), which
//! writes the document's inner `<ScriptState>` as the item's `.state` file, and
//! the region's saved-state engine choice (`SceneObjectPartInventory.cs`
//! 553-556, `Scene.Inventory.cs` 176-190), which places the script on YEngine
//! because YEngine holds that file and Phlox, the shipped default, holds no row
//! for the item. Two facts about the document are worth carrying forward, and
//! both are in `docs/found/Q268.md`: the inner `<ScriptState>` must carry a
//! `<Variables>` child — even an empty one — or `LoadScriptState` throws
//! `MissingEngineAttribute` before the switch ever runs (XMRInstCtor.cs
//! 617-626), which is why all three documents carry the empty element; and a
//! `<Permissions>` element missing its `mask` attribute, or missing its
//! `granter` attribute under a non-zero mask, is no refusal of the element —
//! `GetNamedItem` answers null, the `.Value` read throws, and the whole
//! document fails as "Xstate fail decode" (1089), which is why every document
//! here carries both attributes.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::collections::BTreeMap;

use sha2::{Digest, Sha256};

/// The Pin10 revision in `docs/REFERENCES.md`, which every recording names.
const PIN: &str = "7dbaf74dd6d4c520d31875b7e37a31fade29323a";

/// The engine the run asks `SceneObjectGroup.CreateScriptInstances` for: the pin's
/// shipped default (`PhloxEngineHeader.cs` 69), and the one a script with no saved
/// state would land on — and the engine the denial section runs on, the oracle
/// engine whose permission flow Ferroan follows.
const REQUESTED_ENGINE: &str = "InWorldz.Phlox";

/// The granter key the grant and empty documents carry, and the zero key the
/// zerogranter document and the empty restores hold.
const GRANTER: &str = "00000000-0000-0000-0000-000000001919";
const ZERO_KEY: &str = "00000000-0000-0000-0000-000000000000";

/// The mask the grant and zerogranter documents ask for: PERMISSION_TAKE_CONTROLS,
/// the bit the denied call asks for and P4.19h recorded granted.
const TAKE_CONTROLS: &str = "4";

/// `SlConst.cs` 77: the error channel ShoutError speaks on.
const DEBUG_CHANNEL: i64 = 2147483647;

/// The pin's refusal text: ShoutError's "Script error: " prefix (LSLSystemAPI.cs
/// 658-662) over the llTakeControls message (3420-3428).
const DENIAL_TEXT: &str = "Script error: llTakeControls: PERMISSION_TAKE_CONTROLS not granted.";

fn sha256(text: &str) -> String {
    Sha256::digest(text.as_bytes())
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

/// A canonical UUID string: the shape the item and asset ids have in the recording.
fn is_uuid(text: &str) -> bool {
    let bytes = text.as_bytes();
    bytes.len() == 36
        && bytes.iter().enumerate().all(|(i, byte)| match i {
            8 | 13 | 18 | 23 => *byte == b'-',
            _ => byte.is_ascii_hexdigit(),
        })
}

fn hex_bytes(hex: &str) -> Vec<u8> {
    hex.as_bytes()
        .chunks(2)
        .map(|pair| {
            let digit = |c: u8| match c {
                b'0'..=b'9' => c - b'0',
                b'a'..=b'f' => c - b'a' + 10,
                _ => panic!("not hex: {}", String::from_utf8_lossy(pair)),
            };
            (digit(pair[0]) << 4) | digit(pair[1])
        })
        .collect()
}

/// One section of the recording: its name and the lines it carries, in order.
struct Section {
    name: String,
    lines: Vec<String>,
}

impl Section {
    /// The text after the first space of every line keyed `key`, in order. A longer key
    /// that starts with `key` - `state-entry` against `state`, `perms-mask` against
    /// `perms` - does not match, because what follows the key has to be a space.
    fn values(&self, key: &str) -> Vec<&str> {
        self.lines
            .iter()
            .filter_map(|line| line.strip_prefix(key))
            .filter_map(|rest| rest.strip_prefix(' '))
            .collect()
    }

    /// The one line keyed `key`.
    fn only(&self, key: &str) -> &str {
        let found = self.values(key);
        assert_eq!(
            found.len(),
            1,
            "{} holds {} {key} lines",
            self.name,
            found.len()
        );
        found[0]
    }
}

/// The recording parsed into its header and its four sections. The header slots
/// are filled only before the first `section` line: the denial section carries an
/// `engine` line of its own — the engine the fresh run ran on — and that line
/// belongs to the section, not to the header the document sections' engine came
/// from.
fn recording() -> (String, String, String, Vec<Section>) {
    let text = include_str!("../../../fixtures/script-oracle/permrestore.txt");
    let mut pin = None;
    let mut engine = None;
    let mut script = None;
    let mut sections: Vec<Section> = Vec::new();
    let mut header = true;
    for line in text.lines() {
        if header {
            if let Some(name) = line.strip_prefix("section ") {
                sections.push(Section {
                    name: name.to_owned(),
                    lines: Vec::new(),
                });
                header = false;
            } else if let Some(rest) = line.strip_prefix("pin ") {
                pin = Some(rest.to_owned());
            } else if let Some(rest) = line.strip_prefix("engine ") {
                engine = Some(rest.to_owned());
            } else if let Some(rest) = line.strip_prefix("script ") {
                script = Some(rest.to_owned());
            } else {
                panic!("a line before any section: {line}");
            }
        } else if let Some(name) = line.strip_prefix("section ") {
            sections.push(Section {
                name: name.to_owned(),
                lines: Vec::new(),
            });
        } else if let Some(section) = sections.last_mut() {
            section.lines.push(line.to_owned());
        } else {
            panic!("a line with no section: {line}");
        }
    }
    (
        pin.expect("the recording names no pin"),
        engine.expect("the recording names no engine"),
        script.expect("the recording names no script"),
        sections,
    )
}

/// The P4.19l recording against the row: the granter and the mask surviving the
/// document, in all three shapes the reader's two gates take, and the empty-mask
/// denial P4.19h recorded.
#[test]
fn the_permrestore_recording_is_what_the_row_names() {
    // The set's own digest, written by the oracle beside the recording: the
    // SHA-256 of permrestore.txt alone (Q432 removed the joined digest.txt).
    let permrestore = include_str!("../../../fixtures/script-oracle/permrestore.txt");
    let digest = include_str!("../../../fixtures/script-oracle/permrestore.sha256");
    let grant_doc = include_str!("../../../fixtures/script-oracle/permrestore.xml");
    let empty_doc = include_str!("../../../fixtures/script-oracle/permrestore-empty.xml");
    let zero_doc = include_str!("../../../fixtures/script-oracle/permrestore-zerogranter.xml");
    let script = include_str!("../../../fixtures/script-oracle/permrestore.lsl");

    assert_eq!(
        sha256(permrestore),
        digest.trim(),
        "the digest does not cover the recording"
    );

    let (pin, engine, script_hash, sections) = recording();
    assert_eq!(pin, PIN);
    assert_eq!(
        engine, "YEngine",
        "the carried document did not move the script off the engine the run asked for"
    );
    assert_eq!(
        script_hash,
        sha256(script),
        "the recording is not of permrestore.lsl"
    );
    assert_eq!(
        sections.iter().map(|s| s.name.as_str()).collect::<Vec<_>>(),
        ["grant", "empty", "zerogranter", "denial"]
    );
    assert_ne!(
        sections[0].only("item"),
        sections[1].only("item"),
        "the grant and empty sections carried the same item"
    );
    assert_ne!(
        sections[0].only("item"),
        sections[2].only("item"),
        "the grant and zerogranter sections carried the same item"
    );
    assert_ne!(
        sections[1].only("item"),
        sections[2].only("item"),
        "the empty and zerogranter sections carried the same item"
    );

    // The script: the event a restored running script is given reports the mask and
    // the key, and the state_entry whose marker the restored sections must not
    // carry is the one the fresh denial run answers with - the call P4.12 defined.
    assert!(script.contains("changed(integer n)"));
    assert!(script.contains("llGetPermissions()"));
    assert!(script.contains("llGetPermissionsKey()"));
    assert!(script.contains("llTakeControls(CONTROL_LBUTTON, TRUE, FALSE)"));
    assert!(script.contains("state_entry()"));

    // The three document sections: what the document asked, what the reader kept,
    // and what the running script read back, all in agreement.
    for (section, fixture, asked_granter, asked_mask) in [
        (&sections[0], grant_doc, GRANTER, TAKE_CONTROLS),
        (&sections[1], empty_doc, GRANTER, "0"),
        (&sections[2], zero_doc, ZERO_KEY, TAKE_CONTROLS),
    ] {
        assert!(
            is_uuid(section.only("item")),
            "{} names no item id",
            section.name
        );
        assert!(
            is_uuid(section.only("asset")),
            "{} names no asset id",
            section.name
        );
        // Which engine the region placed the script on, against the one the run
        // asked for. Both lines come out of the harness: the first is the argument
        // it handed to CreateScriptInstances, the second the name the module that
        // holds the item reports.
        assert_eq!(
            section.only("requested"),
            REQUESTED_ENGINE,
            "{} does not name the engine the run asked for",
            section.name
        );
        assert_eq!(
            section.only("held"),
            engine,
            "{} is not on the engine the recording carries",
            section.name
        );
        assert_ne!(
            section.only("held"),
            REQUESTED_ENGINE,
            "{}: the region left the script on the engine the run asked for, so \
             the document alone did not move it",
            section.name
        );
        assert_eq!(
            section.only("document"),
            sha256(fixture),
            "{} is not a recording of its fixture",
            section.name
        );

        // The document: the outer element YEngine's SetXMLState accepts, the empty
        // Variables child the dispatch requires, the running flag and the state
        // name the script was restored into, and the Permissions element with both
        // attributes - a missing one fails the whole document, not the element.
        assert!(
            fixture.contains("<State Engine=\"XEngine\""),
            "{} does not say the engine SetXMLState accepts",
            section.name
        );
        assert!(
            fixture.contains("<Variables>"),
            "{} carries no Variables child for the dispatch",
            section.name
        );
        assert!(
            fixture.contains("<Running>true</Running>"),
            "{} does not carry a running flag",
            section.name
        );
        assert!(
            fixture.contains("<State>default</State>"),
            "{} does not carry a state name",
            section.name
        );
        assert!(
            fixture.contains(&format!(
                "<Permissions granter=\"{asked_granter}\" mask=\"{asked_mask}\"/>"
            )),
            "{} does not carry the Permissions element the section asks for",
            section.name
        );

        // What the reader kept: the grant survives only when the mask is not zero
        // and the granter is not the zero key, and then both survive together;
        // otherwise the item keeps the zero key and 0 the reader started with.
        let survives = asked_mask != "0" && asked_granter != ZERO_KEY;
        let want_granter = if survives { asked_granter } else { ZERO_KEY };
        let want_mask = if survives { asked_mask } else { "0" };
        assert_eq!(
            section.only("perms-granter"),
            want_granter,
            "{}: the granter the engine holds is not what the document's gates keep",
            section.name
        );
        assert_eq!(
            section.only("perms-mask"),
            want_mask,
            "{}: the mask the engine holds is not what the document's gates keep",
            section.name
        );

        // What the running script itself read back, which is the value a round trip
        // must not change (Q8): the two lines are the mask and the key the engine
        // holds, and the state_entry marker is not there - the script was restored,
        // not started.
        assert_eq!(
            section.values("said"),
            vec![
                format!("changed mask {want_mask}"),
                format!("changed key {want_granter}"),
            ],
            "{}: the script's reads are not what the engine holds",
            section.name
        );
        assert_eq!(section.only("state-entry"), "none");
    }

    // The two gates, each on its own: the empty section's document carries the
    // grant section's granter key behind a zero mask and keeps neither, and the
    // zerogranter section's carries the grant section's mask behind the zero key
    // and keeps neither. Were either gate dropped, one of those two sections would
    // hold the grant.
    assert_eq!(sections[0].only("perms-granter"), GRANTER);
    assert_eq!(sections[0].only("perms-mask"), TAKE_CONTROLS);
    assert_eq!(sections[1].only("perms-granter"), ZERO_KEY);
    assert_eq!(sections[1].only("perms-mask"), "0");
    assert_eq!(sections[2].only("perms-granter"), ZERO_KEY);
    assert_eq!(sections[2].only("perms-mask"), "0");

    // The denial section: the engine the oracle is, the four lines in the order the
    // fresh run speaks them, and the denial itself - the pin's text on
    // DEBUG_CHANNEL, the same line P4.19h recorded.
    let denial = &sections[3];
    assert_eq!(
        denial.only("engine"),
        REQUESTED_ENGINE,
        "the denial did not run on the engine whose permission flow Ferroan follows"
    );
    let mut said: Vec<(i64, String)> = Vec::new();
    for line in denial.values("said") {
        let mut parts = line.splitn(3, ' ');
        let channel: i64 = parts
            .next()
            .expect("a said line has a channel")
            .parse()
            .expect("the channel is a number");
        let hex = parts.next().expect("a said line has hex");
        assert!(
            parts.next().is_none(),
            "a said line holds more than a channel and hex"
        );
        said.push((channel, String::from_utf8(hex_bytes(hex)).unwrap()));
    }
    assert_eq!(
        said.len(),
        4,
        "the denial script said other than the four lines"
    );
    assert_eq!(said[0], (0, "entry mask 0".to_owned()));
    assert_eq!(
        said[1].0, DEBUG_CHANNEL,
        "the denial is not on DEBUG_CHANNEL"
    );
    assert_eq!(said[1].1, DENIAL_TEXT, "the denial is not the pin's text");
    assert_eq!(said[2], (0, "changed mask 0".to_owned()));
    assert_eq!(
        said[3],
        (0, format!("changed key {ZERO_KEY}")),
        "the key the fresh run reads is not the zero key"
    );

    // The denial P4.19h recorded: permissions.txt carries the one DEBUG_CHANNEL
    // line of that run, and this file carries the same line, byte for byte. The
    // match against this file is P4.13d's pass rule, so the text it compares
    // against has to be the text the pin spoke in both recordings.
    let p4_19h = include_str!("../../../fixtures/script-oracle/permissions.txt");
    let denials: Vec<&str> = p4_19h
        .lines()
        .filter(|line| line.starts_with("said 2147483647 "))
        .collect();
    assert_eq!(
        denials.len(),
        1,
        "P4.19h's recording holds {} denials, not one",
        denials.len()
    );
    let mine: Vec<&str> = denial
        .values("said")
        .into_iter()
        .filter(|line| line.starts_with("2147483647 "))
        .collect();
    assert_eq!(
        mine.len(),
        1,
        "this recording holds {} denials, not one",
        mine.len()
    );
    assert_eq!(
        denials[0],
        format!("said {}", mine[0]),
        "the denial this file records is not the line P4.19h recorded"
    );

    // Coverage. Every line the recording carries is one of the keys checked above,
    // in the count checked, so a line of a new kind cannot arrive unclassified.
    // Every line of it is matched by a Rust path as of P4.13d/Q250: Ferroan
    // reads the <Variables> document's globals, state and running as of
    // P4.13a/Q247 and its <Permissions> element as of P4.13d/Q250, and
    // tests/permrestore_restore.rs takes this file as its pass rule — the plan
    // stage against the perms lines, the engine stage end to end — so the
    // whole of it is that row's.
    let mut seen: BTreeMap<&str, usize> = BTreeMap::new();
    for section in &sections {
        for line in &section.lines {
            let key = line.split(' ').next().expect("a recorded line has a key");
            *seen.entry(key).or_default() += 1;
        }
    }
    let mut want: BTreeMap<&str, usize> = BTreeMap::new();
    for (key, count) in [
        ("item", 3),
        ("asset", 3),
        ("requested", 3),
        ("held", 3),
        ("document", 3),
        ("perms-granter", 3),
        ("perms-mask", 3),
        ("said", 10),
        ("state-entry", 3),
        ("engine", 1),
    ] {
        *want.entry(key).or_default() += count;
    }
    assert_eq!(
        seen, want,
        "the recording carries a line nothing classifies"
    );
}
