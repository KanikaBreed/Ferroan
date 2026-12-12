// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT

//! P4.19k's restore recording, `fixtures/script-oracle/plugins.txt`, and the document
//! behind it.
//!
//! This row records and verifies the C# side only, as Q265's `<Variables>` row does: the row
//! leaves the full Rust match against the file to P4.13c/Q249, the row that implements the
//! restore. So nothing here claims a match against
//! a Rust path: Ferroan's engine does not read the `<Plugins>` element or the
//! `<MinEventDelay>` element yet, and the coverage check at the end classifies every
//! recorded line by its key and its count, so a line of a new kind cannot arrive unclaimed
//! while P4.13c owns the whole of it.
//!
//! What is checked is that the recording is a faithful record of the document it was made
//! from, and that it tells the row's four behaviors apart:
//!
//! - the digest is the set's own, `plugins.sha256`, the SHA-256 of `plugins.txt` alone;
//! - the recording names Pin10, hashes `plugins.lsl`, and names the engine the restore ended
//!   up on. That name is not a label the tool writes: the harness asks every script module
//!   registered on the scene whether it holds the item — the region's own walk, `SceneBase.cs`
//!   505 and `Scene.Inventory.cs` 176-190 — and records the name the module that answers
//!   reports. Each section carries the engine the run asked `CreateScriptInstances` for beside
//!   the engine that answered, so the two lines together are the evidence that the document
//!   alone moved the script;
//! - the section hashes the document it was fed, and the state and running flag it records are
//!   the ones that document carries;
//! - **the listen handles are the originals.** `plugins.xml` carries handles 3 and 42, on
//!   channels 5 and 6, with the name, key and message filters and the active flags beside
//!   them, and the recording gives every one of them back: a restore that renumbered handles
//!   from zero would answer 0 and 1, and one that hardcoded the active flag would not carry
//!   the second listener's `false`;
//! - **the timer's interval and time left are the ones the document gave.** The recording's
//!   `timer interval 18000000000 time-left 36000000000` is the document's own pair in the
//!   ticks `ScriptTimer` stores; the time left differs from the interval on purpose, so a
//!   restore that reset it to a whole interval would not match;
//! - **the sensor comes back from the `sensor` tag** with the six fields the document carries
//!   — interval, name, key, type, range and arc;
//! - **the minimum event delay is the document's**, 0.75 above the 0.001 s the instance's
//!   setter keeps, where a restore that left it at the default zero would not match.
//!
//! The reader is the pin's `processXstate`
//! (`Source/OpenSim.Region.ScriptEngine.YEngine/XMRInstCtor.cs` 800-1147), reached through
//! `YEngine.SetXMLState` (`XMREngine.cs` 1176-1229), which writes the document's inner
//! `<ScriptState>` as the item's `.state` file, and the region's saved-state engine choice
//! (`SceneObjectPartInventory.cs` 553-556, `Scene.Inventory.cs` 176-190), which places the
//! script on YEngine because YEngine holds that file and Phlox, the shipped default, holds no
//! row for the item. The `<Plugins>` items are read one `ReadXTypedValue` at a time
//! (XMRInstCtor.cs 1051-1056) and handed to the three shared plugins by
//! `AsyncCommandManager.CreateFromData` (`AsyncCommandManager.cs` 425-461); the
//! `<MinEventDelay>` element is read at 1081. The timer's time left is the one figure that
//! rides on the wall clock — `ScriptTimer`'s restore stores `next = DateTime.UtcNow.Ticks +
//! timeLeft` (`ScriptTimer.cs` 173-196) with no clock seam to freeze — so the C# run reads it at once
//! after the synchronous restore, requires the elapsed to be under half a second, and records
//! it rounded to the nearest whole second, which is the document's own figure whenever that
//! holds (`docs/found/Q267.md`).

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::collections::BTreeMap;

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

/// A canonical UUID string: the shape the item, asset and filter keys have in the recording.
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
    /// starts with `key` - `listen-count` against `listen`, `timer-count` against `timer` -
    /// does not match, because what follows the key has to be a space.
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

/// The recording parsed into its header and its one section.
fn recording() -> (String, String, String, Vec<Section>) {
    let text = include_str!("../../../fixtures/script-oracle/plugins.txt");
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

/// One restored listen, as the recording's `listen` line carries it.
#[derive(Debug, PartialEq)]
struct Listen {
    handle: i32,
    channel: i32,
    name: String,
    key: String,
    message: String,
    active: bool,
    regex: i32,
}

/// The `listen <handle> channel <ch> name <hex> key <uuid> message <hex> active <bool> regex <n>`
/// line, parsed field by field. The thirteen fields are read by position, so a line that drops
/// or adds one is caught by the length check rather than by a misaligned parse.
fn parse_listen(line: &str) -> Listen {
    let f: Vec<&str> = line.split(' ').filter(|s| !s.is_empty()).collect();
    assert_eq!(
        f.len(),
        13,
        "a listen line carries {} fields, not 13",
        f.len()
    );
    let handle: i32 = f[0].parse().expect("a listen handle is an integer");
    assert_eq!(f[1], "channel");
    let channel: i32 = f[2].parse().expect("a listen channel is an integer");
    assert_eq!(f[3], "name");
    let name = f[4];
    assert_eq!(f[5], "key");
    let key = f[6];
    assert_eq!(f[7], "message");
    let message = f[8];
    assert_eq!(f[9], "active");
    let active = match f[10] {
        "true" => true,
        "false" => false,
        other => panic!("a listen active flag is {other}"),
    };
    assert_eq!(f[11], "regex");
    let regex: i32 = f[12]
        .parse()
        .expect("a listen regex bitfield is an integer");
    Listen {
        handle,
        channel,
        name: hex_decode(name),
        key: key.to_owned(),
        message: hex_decode(message),
        active,
        regex,
    }
}

/// The recording's hex text back to its UTF-8, so the comparison is against the document's own
/// literal and not against a second copy of the hex.
fn hex_decode(text: &str) -> String {
    let bytes: Vec<u8> = text
        .as_bytes()
        .chunks(2)
        .map(|pair| {
            let s = std::str::from_utf8(pair).expect("hex pairs are ascii");
            u8::from_str_radix(s, 16).expect("a listen name is hex")
        })
        .collect();
    String::from_utf8(bytes).expect("a listen name is UTF-8")
}

/// The P4.19k recording against the row: the original listen handles, the timer interval and
/// time left, the restored sensor, and the minimum event delay.
#[test]
fn the_plugins_recording_is_what_the_row_names() {
    // The set's own digest, written by the oracle beside the recording: the SHA-256 of
    // plugins.txt alone (Q432 removed the joined digest.txt).
    let plugins = include_str!("../../../fixtures/script-oracle/plugins.txt");
    let digest = include_str!("../../../fixtures/script-oracle/plugins.sha256");
    let document = include_str!("../../../fixtures/script-oracle/plugins.xml");
    let script = include_str!("../../../fixtures/script-oracle/plugins.lsl");

    assert_eq!(
        sha256(plugins),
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
        "the recording is not of plugins.lsl"
    );
    assert_eq!(
        sections.iter().map(|s| s.name.as_str()).collect::<Vec<_>>(),
        ["restore"]
    );

    let section = &sections[0];
    assert!(
        is_uuid(section.only("item")),
        "the section names no item id"
    );
    assert!(
        is_uuid(section.only("asset")),
        "the section names no asset id"
    );
    assert_ne!(
        section.only("item"),
        section.only("asset"),
        "the item and asset are one id"
    );
    // Which engine the region placed the script on, against the one the run asked for. Both
    // lines come out of the harness: the first is the argument it handed to
    // CreateScriptInstances, the second the name the module that holds the item reports.
    assert_eq!(
        section.only("requested"),
        REQUESTED_ENGINE,
        "the section does not name the engine the run asked for"
    );
    assert_eq!(
        section.only("held"),
        engine,
        "the section is not on the engine the recording carries"
    );
    assert_ne!(
        section.only("held"),
        REQUESTED_ENGINE,
        "the section: the region left the script on the engine the run asked for, so the \
         document alone did not move it"
    );
    assert_eq!(
        section.only("document"),
        sha256(document),
        "the section is not a recording of its fixture"
    );
    assert_eq!(section.only("state"), "default");
    assert_eq!(section.only("running"), "true");
    assert!(
        document.contains("<State>default</State>"),
        "the document names no state"
    );
    assert!(
        document.contains("<Running>true</Running>"),
        "the document carries no Running flag"
    );

    // The minimum event delay: the document's own figure, above the setter's 0.001 s floor.
    assert_eq!(section.only("min-event-delay"), "0.75");
    assert!(
        document.contains("<MinEventDelay>0.75</MinEventDelay>"),
        "the document carries no minimum event delay"
    );

    // The listens: the two the document carries, in handle order, every field back.
    assert_eq!(section.only("listen-count"), "2");
    let listens: Vec<Listen> = section
        .values("listen")
        .iter()
        .map(|line| parse_listen(line))
        .collect();
    assert_eq!(listens.len(), 2, "the section carries two listens");
    assert_eq!(
        listens[0],
        Listen {
            handle: 3,
            channel: 5,
            name: "alpha".to_owned(),
            key: "00000000-0000-0000-0000-000000000000".to_owned(),
            message: "one".to_owned(),
            active: true,
            regex: 0,
        },
        "the first listen is not the one the document carries"
    );
    assert_eq!(
        listens[1],
        Listen {
            handle: 42,
            channel: 6,
            name: "bob".to_owned(),
            key: "00000000-0000-0000-0000-000000000001".to_owned(),
            message: "two".to_owned(),
            active: false,
            regex: 0,
        },
        "the second listen is not the one the document carries"
    );
    // The handles are the document's originals, not a renumbering from zero, and the second
    // listener's inactive flag is the document's, not a hardcoded true.
    assert!(document.contains("<plugin type=\"System.Int32\">3</plugin>"));
    assert!(document.contains("<plugin type=\"System.Int32\">42</plugin>"));
    assert!(document.contains("<plugin type=\"System.Boolean\">false</plugin>"));
    assert!(document.contains("<plugin type=\"System.String\">alpha</plugin>"));
    assert!(document.contains("<plugin type=\"System.String\">bob</plugin>"));

    // The timer: the document's interval and time left, in the ticks ScriptTimer stores, the
    // two figures different so a reset time left would not match.
    assert_eq!(section.only("timer-count"), "1");
    assert_eq!(
        section.only("timer"),
        "interval 18000000000 time-left 36000000000",
        "the timer is not the one the document carries"
    );
    assert!(document.contains("<plugin type=\"System.Int64\">18000000000</plugin>"));
    assert!(document.contains("<plugin type=\"System.Int64\">36000000000</plugin>"));

    // The sensor: the six fields the document's sensor tag carries.
    assert_eq!(section.only("sensor-count"), "1");
    assert_eq!(
        section.only("sensor"),
        "interval 3600 name 67616d6d61 key 00000000-0000-0000-0000-000000000002 type 1 range 20 arc 3.1415927",
        "the sensor is not the one the document carries"
    );
    assert_eq!(hex_decode("67616d6d61"), "gamma");
    assert!(document.contains("<plugin type=\"System.String\">gamma</plugin>"));
    assert!(document.contains("<plugin type=\"System.Single\">20</plugin>"));
    assert!(document.contains("<plugin type=\"System.Single\">3.1415927</plugin>"));

    // Coverage. Every line the recording carries is one of the keys checked above, in the
    // count checked, so a line of a new kind cannot arrive unclassified. None of them is
    // matched by a Rust path: Ferroan's engine does not read <Plugins> or <MinEventDelay> yet,
    // and P4.13c/Q249 takes this file as its pass rule, so the whole of it is that row's.
    let mut seen: BTreeMap<&str, usize> = BTreeMap::new();
    for line in &section.lines {
        let key = line.split(' ').next().expect("a recorded line has a key");
        *seen.entry(key).or_default() += 1;
    }
    let mut want: BTreeMap<&str, usize> = BTreeMap::new();
    for (key, count) in [
        ("item", 1),
        ("asset", 1),
        ("requested", 1),
        ("held", 1),
        ("document", 1),
        ("state", 1),
        ("running", 1),
        ("min-event-delay", 1),
        ("listen-count", 1),
        ("listen", 2),
        ("timer-count", 1),
        ("timer", 1),
        ("sensor-count", 1),
        ("sensor", 1),
    ] {
        *want.entry(key).or_default() += count;
    }
    assert_eq!(
        seen, want,
        "the recording carries a line nothing classifies"
    );
}
