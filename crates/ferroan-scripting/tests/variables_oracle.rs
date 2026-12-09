// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! P4.19i's `<Variables>` recording, `fixtures/script-oracle/variables.txt`, and the two
//! documents behind it.
//!
//! This row records and verifies the C# side only. The manager took that decision in #513:
//! "record and verify the C# side here; the full Rust match against the file belongs to
//! P4.13a. Do not implement P4.13a's behavior in this row." So nothing here claims a match
//! against a Rust path: Ferroan's engine does not read `<Variables>` at all yet, and the
//! coverage check at the end classifies every recorded line by its key and its count, so a
//! line of a new kind cannot arrive unclaimed while P4.13a/Q247 owns the whole of it.
//!
//! What is checked is that the recording is a faithful record of the fixtures it was made
//! from, and that its attributions agree with Ferroan's own port of the compiler's
//! global slot walk:
//!
//! - the digest covers `variables.txt` with the six recordings that came before it;
//! - the recording names Pin10, hashes `variables.lsl`, and names the engine the run ended up
//!   on. That name is not a label the tool writes: the harness asks every script module
//!   registered on the scene whether it holds the item — the region's own walk, `SceneBase.cs`
//!   505 and `Scene.Inventory.cs` 176-190 — and records the name the module that answers
//!   reports (`XMREngine.cs` 1107-1114). Each section carries the engine the run asked
//!   `CreateScriptInstances` for beside the engine that answered, so the two lines together
//!   are the evidence that the document alone moved the script;
//! - each section hashes the document it was fed, and the state and running flag it records
//!   are the ones that document carries;
//! - every `global` line's name and array is the slot `assign_global_slots` gives that name
//!   in `variables.lsl`, so a recording that put the key in `iarIntegers`, or carried a
//!   global the script does not declare, would not survive it;
//! - every `global` line's LSL type is the type `variables.lsl` declares that name with,
//!   read straight off the source rather than through a second copy of the mapping;
//! - the values are the document's literals, and the two refusals are the two entries that
//!   cannot land: a name the script has no global for, and a bare CLR type the reader
//!   resolves and converts and then drops, because no `is LSL_*` test in the Variables
//!   branch takes a boxed `int`. The second `gi` is what makes that last one worth
//!   recording: a restore that went by name alone would answer 99 where the engine holds 7.
//!
//! The reader is the pin's `processXstate`
//! (`Source/OpenSim.Region.ScriptEngine.YEngine/XMRInstCtor.cs` 800-1147), reached through
//! `YEngine.SetXMLState` (`XMREngine.cs` 1176-1229), which writes the document's inner
//! `<ScriptState>` as the item's `.state` file, and the region's saved-state engine choice
//! (`SceneObjectPartInventory.cs` 553-556, `Scene.Inventory.cs` 176-190), which places the
//! script on YEngine because YEngine holds that file and Phlox, the shipped default, holds
//! no row for the item. Nothing in the run asks for YEngine, and the recording says so in two
//! lines per section: the engine asked for and the engine found. Two facts about the reader are
//! worth carrying forward, and both are in
//! `docs/found/Q265.md`. The `type` attribute is a .NET type name resolved by `Type.GetType`
//! and then by the same name qualified with `OpenSim.Region.ScriptEngine.Shared`
//! (XMRInstCtor.cs 1204-1212), and the seven `LSL_Types` members are nested, so the documents
//! carry the one spelling that resolves — the namespace-qualified nested form,
//! `OpenSim.Region.ScriptEngine.Shared.LSL_Types+LSLInteger`; the dotted spelling and the
//! namespace-less `LSL_Types+LSLInteger` resolve to nothing under both lookups and the entry
//! is dropped without a word. And the allow-list admits the bare CLR primitives, but the
//! Variables branch pattern-matches `LSL_Integer`, `LSL_Float`, `LSL_String`, `LSL_Rotation`,
//! `LSL_Vector`, `LSL_Key`, `UUID` and `LSL_List` (XMRInstCtor.cs 890-955), none of which a
//! boxed `int` is, so a primitive entry is converted and then silently dropped.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::collections::BTreeMap;

use ferroan_scripting::{assign_global_slots, tokenize};
use sha2::{Digest, Sha256};

/// The Pin10 revision in `docs/REFERENCES.md`, which every recording names.
const PIN: &str = "7dbaf74dd6d4c520d31875b7e37a31fade29323a";

/// The engine the run asks `SceneObjectGroup.CreateScriptInstances` for: the pin's shipped
/// default (`PhloxEngineHeader.cs` 69), and the one a script with no saved state would land on.
const REQUESTED_ENGINE: &str = "InWorldz.Phlox";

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

/// One section of the recording: its name and the lines it carries, in order.
struct Section {
    name: String,
    lines: Vec<String>,
}

impl Section {
    /// The text after the first space of every line keyed `key`, in order. A longer key that
    /// starts with `key` - `said-count` against `said`, `state-entry` against `state` - does
    /// not match, because what follows the key has to be a space.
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

/// The recording parsed into its header and its two sections.
fn recording() -> (String, String, String, Vec<Section>) {
    let text = include_str!("../../../fixtures/script-oracle/variables.txt");
    let mut pin = None;
    let mut engine = None;
    let mut script = None;
    let mut sections: Vec<Section> = Vec::new();
    for line in text.lines() {
        if let Some(rest) = line.strip_prefix("pin ") {
            pin = Some(rest.to_owned());
        } else if let Some(rest) = line.strip_prefix("engine ") {
            engine = Some(rest.to_owned());
        } else if let Some(rest) = line.strip_prefix("script ") {
            script = Some(rest.to_owned());
        } else if let Some(name) = line.strip_prefix("section ") {
            sections.push(Section {
                name: name.to_owned(),
                lines: Vec::new(),
            });
        } else if let Some(section) = sections.last_mut() {
            section.lines.push(line.to_owned());
        } else {
            panic!("a line before any section: {line}");
        }
    }
    (
        pin.expect("the recording names no pin"),
        engine.expect("the recording names no engine"),
        script.expect("the recording names no script"),
        sections,
    )
}

/// The P4.19i recording against the row: the globals by name and type, the state name, the
/// running flag, and that no fresh `state_entry` ran.
#[test]
fn the_variables_recording_is_what_the_row_names() {
    let defaults = include_str!("../../../fixtures/script-oracle/default.txt");
    let flood = include_str!("../../../fixtures/script-oracle/flood.txt");
    let strings = include_str!("../../../fixtures/script-oracle/strings.txt");
    let overflow = include_str!("../../../fixtures/script-oracle/overflow.txt");
    let reset = include_str!("../../../fixtures/script-oracle/reset.txt");
    let permissions = include_str!("../../../fixtures/script-oracle/permissions.txt");
    let int = include_str!("../../../fixtures/script-oracle/int.txt");
    let int_kill = include_str!("../../../fixtures/script-oracle/int-kill.txt");
    let parse = include_str!("../../../fixtures/script-oracle/parsestring2list.txt");
    let variables = include_str!("../../../fixtures/script-oracle/variables.txt");
    let digest = include_str!("../../../fixtures/script-oracle/digest.txt");
    let document = include_str!("../../../fixtures/script-oracle/variables.xml");
    let stopped = include_str!("../../../fixtures/script-oracle/variables-stopped.xml");
    let script = include_str!("../../../fixtures/script-oracle/variables.lsl");

    assert_eq!(
        sha256(&format!(
            "{defaults}{flood}{strings}{overflow}{reset}{permissions}{int}{int_kill}{parse}{variables}"
        )),
        digest.trim(),
        "the digest does not cover the recordings"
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
        "the recording is not of variables.lsl"
    );
    assert_eq!(
        sections.iter().map(|s| s.name.as_str()).collect::<Vec<_>>(),
        ["restore", "stopped"]
    );
    assert_ne!(
        sections[0].only("item"),
        sections[1].only("item"),
        "the two sections carried the same item"
    );

    // Ferroan's own port of the compiler's global slot walk over the same source: the name
    // and the array every declared global is in, in declaration order.
    let parsed = tokenize(script).expect("variables.lsl tokenizes");
    let assigned = assign_global_slots(&parsed.tokens);
    let want_slots: Vec<String> = assigned
        .iter()
        .map(|global| format!("{} {}", global.name, global.type_name))
        .collect();
    assert_eq!(
        want_slots,
        [
            "gi iarIntegers",
            "gf iarFloats",
            "gs iarStrings",
            "gk iarStrings",
            "gv iarVectors",
            "gr iarRotations",
            "gl iarLists"
        ]
    );

    for (section, fixture, want_running) in [
        (&sections[0], document, "true"),
        (&sections[1], stopped, "false"),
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
        // Which engine the region placed the script on, against the one the run asked for. Both
        // lines come out of the harness: the first is the argument it handed to
        // CreateScriptInstances, the second the name the module that holds the item reports.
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
            "{}: the region left the script on the engine the run asked for, so the document \
             alone did not move it",
            section.name
        );
        assert_eq!(
            section.only("document"),
            sha256(fixture),
            "{} is not a recording of its fixture",
            section.name
        );
        assert_eq!(section.only("state"), "two");
        assert_eq!(section.only("running"), want_running);
        assert_eq!(section.only("state-entry"), "none");
        assert!(
            fixture.contains("<State>two</State>"),
            "{} names no state",
            section.name
        );
        assert!(
            fixture.contains(&format!("<Running>{want_running}</Running>")),
            "{} carries no Running flag",
            section.name
        );

        // The globals the engine holds: name and array against the ported slot walk, and the
        // LSL type against the declaration in the script itself.
        let globals: Vec<(&str, &str, &str, &str)> = section
            .values("global")
            .iter()
            .map(|line| {
                let mut parts = line.splitn(4, ' ');
                let name = parts.next().expect("a global has a name");
                let lsl = parts.next().expect("a global has an LSL type");
                let array = parts.next().expect("a global has an array");
                let value = parts.next().expect("a global has a value");
                (name, lsl, array, value)
            })
            .collect();
        let got_slots: Vec<String> = globals
            .iter()
            .map(|(name, _, array, _)| format!("{name} {array}"))
            .collect();
        assert_eq!(
            got_slots, want_slots,
            "{} attributes a global elsewhere",
            section.name
        );
        for (name, lsl, _, _) in &globals {
            assert!(
                script.contains(&format!("{lsl} {name};")),
                "{} records {name} as {lsl}, which the script does not declare",
                section.name
            );
        }

        // The values: the document's own literals, and the two refusals beside them.
        let values: Vec<(&str, &str)> = globals
            .iter()
            .map(|(name, _, _, value)| (*name, *value))
            .collect();
        assert_eq!(
            values,
            [
                ("gi", "7"),
                ("gf", "2.5"),
                ("gs", "hello world"),
                ("gk", "00000000-0000-0000-0000-000000003333"),
                ("gv", "<1.5, 2.5, 3.5>"),
                ("gr", "<0, 0, 0.707107, 0.707107>"),
                ("gl", "1|two"),
            ],
            "{} holds other values",
            section.name
        );
        assert_eq!(
            section.values("refused"),
            [
                "ghost integer no-such-global",
                "gi integer type-not-accepted"
            ],
            "{} refused other entries",
            section.name
        );
    }

    // The script declares the state the recording names, and a state_entry in both states,
    // so "state-entry none" is a refusal the script could have failed rather than a case it
    // never had.
    assert!(script.contains("state two"));
    assert_eq!(script.matches("state_entry()").count(), 2);

    // The second gi: the document carries it twice, once as an LSL integer and once as a bare
    // CLR type, and the engine holds the first. This is the entry a restore by name alone
    // would answer 99 for.
    assert_eq!(document.matches("name=\"gi\"").count(), 2);
    assert!(document.contains("<Variable name=\"gi\" type=\"System.Int32\">99</Variable>"));
    assert!(
        !script.contains("ghost"),
        "the refused name is declared after all"
    );

    // What the running script itself saw, which is the value a round trip must not change
    // (Q8): every line carries the state the document named, and the seven are the seven
    // globals. A stopped script says nothing at all.
    assert_eq!(
        sections[0].values("said"),
        [
            "two gi 7",
            "two gf 2.500000",
            "two gs hello world",
            "two gk 00000000-0000-0000-0000-000000003333",
            "two gv <1.500000, 2.500000, 3.500000>",
            "two gr <0.000000, 0.000000, 0.707107, 0.707107>",
            "two gl 1|two",
        ]
    );
    assert_eq!(sections[1].only("said-count"), "0");

    // Coverage. Every line the recording carries is one of the keys checked above, in the
    // count checked, so a line of a new kind cannot arrive unclassified. None of them is
    // matched by a Rust path: Ferroan's engine does not read <Variables> yet, and P4.13a/Q247
    // takes this file as its pass rule, so the whole of it is that row's.
    let mut seen: BTreeMap<&str, usize> = BTreeMap::new();
    for section in &sections {
        for line in &section.lines {
            let key = line.split(' ').next().expect("a recorded line has a key");
            *seen.entry(key).or_default() += 1;
        }
    }
    let mut want: BTreeMap<&str, usize> = BTreeMap::new();
    for (key, count) in [
        ("item", 2),
        ("asset", 2),
        ("requested", 2),
        ("held", 2),
        ("document", 2),
        ("state", 2),
        ("running", 2),
        ("global", 14),
        ("refused", 4),
        ("said", 7),
        ("said-count", 1),
        ("state-entry", 2),
    ] {
        *want.entry(key).or_default() += count;
    }
    assert_eq!(
        seen, want,
        "the recording carries a line nothing classifies"
    );
}
