// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT

//! P4.19j's restored-queue recording, `fixtures/script-oracle/restoredqueue.txt`, and the two
//! documents and the script behind it.
//!
//! This row records and verifies the C# side only, as #513 (`580ee262a`) settled for every P4.19
//! oracle row: each row's own text now says the Rust match against the file is the pass rule of
//! the engine row that implements the behavior, and P4.19j's names P4.13b. So nothing here claims
//! a match against a Rust path: Ferroan's engine does not read `<Queue>` at all yet, and the
//! coverage check at the end classifies every recorded line by its key and its count, so a line
//! of a new kind cannot arrive unclaimed while P4.13b/Q248 owns the whole of it.
//!
//! What is checked is that the recording is a faithful record of the fixtures it was made from.
//! Most of the expected values below are read off `restoredqueue.xml`, `restoredqueue-stopped.xml`
//! or `restoredqueue.lsl` — the inputs the oracle was handed — and not off a second copy of the
//! data, so the test cannot pass by agreeing with itself. Not all of them are: the expectations
//! the fixtures cannot falsify are listed after the bullets, each with the source it comes from,
//! and a reader of P4.13b's compare should read that list before trusting any one line of this
//! test:
//!
//! - the digest is the set's own, `restoredqueue.sha256`, the SHA-256 of `restoredqueue.txt`
//!   alone;
//! - the recording names Pin10, hashes `restoredqueue.lsl`, and names the engine the run ended
//!   up on. That name is not a label the tool writes: the harness asks every script module
//!   registered on the scene whether it holds the item — the region's own walk, `SceneBase.cs`
//!   505 and `Scene.Inventory.cs` 176-190 — and records the name the module that answers
//!   reports. Each section carries the engine the run asked `CreateScriptInstances` for beside
//!   the engine that answered, so the two lines together are the evidence that the document
//!   alone moved the script;
//! - each section hashes the document it was fed, and the state and running flag it records are
//!   the ones that document carries;
//! - the queue each section carries is the document's: one `qevent` line per `<event>` element,
//!   in the document's order, with that element's name, its `<Params>` count, its detect count
//!   and which of the three detect shapes the document gave it; one `qparam` line per parameter;
//!   and one `qdetect` line per `<detect>` element carrying that element's ten fields. A reader
//!   that sorted the queue, dropped an event, filled an empty detect array with a default record
//!   or read one field of a record as another would not match;
//! - the two zero-detect events are different cases from each other and from the populated ones:
//!   one document carries an empty `<Detected/>` element and the other carries no `<Detected>`
//!   element at all, and both record no detect records, which is the row's "an empty detect
//!   array stays empty";
//! - the running section's `said` lines are the events the document queues and the script has a
//!   handler for, in the document's order, each carrying the detect count the script's own probe
//!   counted and the parameter the engine delivered to the handler — the document's own
//!   `<Params>` text for an event it queued, and the pin's `CHANGED_REGION_START` for the one the
//!   engine posts itself, which no document carries — and `timer`, which the document queues and
//!   the script has no handler for, is among the events `dequeued` counts and is not among them;
//! - no fresh `state_entry` ran in either section, and the running section leaves an empty queue
//!   behind it. The `state-entry` line carries the harness's own verdict rather than anything a
//!   fixture holds — the runners' `RequireQueue` fails the generation if a fresh `state_entry`
//!   said anything, so the recorded line can only read `none` — and the test's assertion on it
//!   guards the fixture's shape, the capture the verdict is drawn from being the section's own
//!   `said` lines and `said-count`.
//!
//! The expectations the fixtures cannot falsify, and where each one comes from. Every one of them
//! is a literal written in this file rather than a read of one of the three, so no edit to a
//! document can move it and no fixture can refute it; what the fixtures do is bound everything
//! around it. This is the list a reader of P4.13b's compare should hold beside the bullets above,
//! which describe what the fixtures do prove:
//!
//! - the pin revision `7dbaf74dd6d4c520d31875b7e37a31fade29323a`, from `docs/REFERENCES.md` at
//!   Pin10. The recording's first line names it and the test compares the two;
//! - the engine the run asks `SceneObjectGroup.CreateScriptInstances` for, `InWorldz.Phlox`, which
//!   is the pin's shipped default (`PhloxEngineHeader.cs` 69, `PhloxName`) and a value no document
//!   carries;
//! - the engine the run ends up on, `YEngine`, the name the walk over the scene's `IScriptModule`
//!   implementations reports for the item: `HasScript` at `IScriptModule.cs` 94, asked of every
//!   module `SceneBase.cs` 505 returns. The region itself places the script on that engine by a
//!   different question, `HasSavedScriptState` (`Scene.Inventory.cs` 176-190), which YEngine
//!   answers because it holds the `.state` file the document wrote. Neither document names
//!   YEngine — both say `Engine="XEngine"` — and the test asserts the recorded `held` differs
//!   from the `requested` one, so those two lines are evidence about the scene and not about the
//!   document;
//! - `changed`, the event the engine posts itself at a region start
//!   (`XMRInstCtor.cs` 393-423, the `RegionStart` case at 419-420). Neither document carries one,
//!   and the test asserts that;
//! - `1024`, the single parameter the engine delivers to that `changed`: the pin's
//!   `CHANGED_REGION_START` (`LSL_Constants.cs` 382, the same value written `0x400` at
//!   `PhloxEngine.cs` 1211, posted by `changedEvent_CRS` at `XMRInstCtor.cs` 450);
//! - the six `qtouch` surface-touch literals — `<-1, -1, 0>`, three `<0, 0, 0>`, `<-1, -1, 0>` and
//!   `-1`, in the order the constructor writes them: ST, normal, binormal, position, UV and face.
//!   They are `DetectParams`'s defaults, set by `initializeSurfaceTouch` (`Helpers.cs` 156-164)
//!   from the constructor at 103-116. A document cannot carry them: the pin's reader assigns ten
//!   of a detect record's fields (`XMRInstCtor.cs` 1028-1038) and leaves these six at the
//!   constructor's, so every restored record has them and the recording writes them as one line.
//!   A port that filled them from a scene query, or left them at zero, would answer a script's
//!   `llDetectedTouch*` differently from the pin's;
//! - the `state-entry` verdict `none`, the harness's own and not a measurement of the run, for the
//!   reason the last bullet above gives.
//!
//! The reader is the pin's `processXstate`
//! (`Source/OpenSim.Region.ScriptEngine.YEngine/XMRInstCtor.cs` 800-1147), reached through
//! `YEngine.SetXMLState` (`XMREngine.cs` 1176-1229), which writes the document's inner
//! `<ScriptState>` as the item's `.state` file, and the region's saved-state engine choice
//! (`SceneObjectPartInventory.cs` 553-556, `Scene.Inventory.cs` 176-190), which places the
//! script on YEngine because YEngine holds that file and Phlox, the shipped default, holds no
//! row for the item. Nothing in the run asks for YEngine, and the recording says so in two
//! lines per section: the engine asked for and the engine found.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::collections::BTreeMap;

use sha2::{Digest, Sha256};

/// The Pin10 revision in `docs/REFERENCES.md`, which every recording names.
const PIN: &str = "7dbaf74dd6d4c520d31875b7e37a31fade29323a";

/// The engine the run asks `SceneObjectGroup.CreateScriptInstances` for: the pin's shipped
/// default (`PhloxEngineHeader.cs` 69), and the one a script with no saved state would land on.
const REQUESTED_ENGINE: &str = "InWorldz.Phlox";

/// The engine the region places the script on, because it holds the `.state` file
/// `SetXMLState` wrote. The recording does not take this name from the tool; it reads it off the
/// scene's own `IScriptModule` walk, and this is what that walk answers.
const CARRIED_ENGINE: &str = "YEngine";

/// The one event the document queues and the script has no handler for, so the run loop takes it
/// off the queue and starts nothing for it (`XMRInstRun.cs` 479-480). The row's filter case.
const UNDELIVERED: &str = "timer";

/// The event the engine itself posts at a region start, after the reader has filled the queue
/// (`XMRInstCtor.cs` 393-423), which the document does not carry.
const REGION_START: &str = "changed";

/// The one parameter the engine itself delivers to `changed` at a region start, which no document
/// queues. The pin declares `CHANGED_REGION_START` as 1024 (`LSL_Constants.cs` 382, the same
/// value written `0x400` at `PhloxEngine.cs` 1211) and posts it as the single parameter of
/// `changedEvent_CRS` (`XMRInstCtor.cs` 450, reached from the `RegionStart` case at
/// 419-420), and `restoredqueue.lsl`'s `changed(integer mask)` prints it. It is the one
/// delivered parameter in this recording whose expected value is the pin's rather than a fixture's.
const CHANGED_REGION_START: &str = "1024";

fn sha256(text: &str) -> String {
    Sha256::digest(text.as_bytes())
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

/// A canonical UUID string: the shape the item, asset, key, owner and group ids have.
fn is_uuid(text: &str) -> bool {
    let bytes = text.as_bytes();
    bytes.len() == 36
        && bytes.iter().enumerate().all(|(i, byte)| match i {
            8 | 13 | 18 | 23 => *byte == b'-',
            _ => byte.is_ascii_hexdigit(),
        })
}

/// The fields a record line carries, in the order `restoredqueue.lsl` says them. A vector's text
/// holds spaces, so a field runs to the next marker rather than to the next space.
const RECORD_MARKERS: [&str; 9] = [
    " key ", " name ", " owner ", " type ", " link ", " pos ", " vel ", " grab ", " rot ",
];

/// One field of a record line, by its marker.
fn record_field<'a>(line: &'a str, marker: &str) -> &'a str {
    let at = line
        .find(marker)
        .unwrap_or_else(|| panic!("a record line with no {marker} field: {line}"))
        + marker.len();
    let mut end = line.len();
    for other in RECORD_MARKERS {
        if let Some(further) = line[at..].find(other) {
            end = end.min(at + further);
        }
    }
    &line[at..end]
}

/// The document's vector or rotation attribute as the script prints it: every field parsed as
/// a double and rendered at six decimals. The rendering is `LSL_Types.Vector3.ToString` and
/// `Quaternion.ToString` at `LSL_Types.cs` 178 and 694, each a `String.Format` of
/// `<{0:0.000000}, …>`, and that is what the script's `(string)p` cast prints; `LSL_Types.cs`
/// 95 and 490 are the *parse* constructors that produced the held value and print nothing.
/// The document holds `<10.5, 20.25, 30.125>` and a record line holds
/// `<10.500000, 20.250000, 30.125000>`, so the comparison is against the rendering and not
/// against the document's own text. The `qdetect` listing carries a third rendering still —
/// this tool's own `Vec`/`Quat` over `Num`, the double's round-trip format under the
/// invariant culture — which is why the two are never compared with each other.
fn lsl_rendered(attr: &str) -> String {
    let inner = attr
        .strip_prefix('<')
        .and_then(|rest| rest.strip_suffix('>'))
        .unwrap_or_else(|| {
            panic!("a vector or rotation attribute that is not wrapped in angle brackets: {attr}")
        });
    let fields: Vec<String> = inner
        .split(',')
        .map(|field| {
            let value: f64 = field.trim().parse().unwrap_or_else(|error| {
                panic!("a vector field that is not a number: {field}: {error}")
            });
            format!("{value:.6}")
        })
        .collect();
    format!("<{}>", fields.join(", "))
}

// ── The fixture documents, read as the reader reads them ──────────────────────

/// One `<detect>` element of a document: its attributes in the order it writes them and the key
/// in its text. The attributes are kept as written rather than as fields, so a check names the
/// attribute the pin's reader reads (`XMRInstCtor.cs` 982-1019) and not a spelling of it.
struct DocDetect {
    attrs: Vec<(String, String)>,
    key: String,
}

impl DocDetect {
    fn attr(&self, name: &str) -> &str {
        self.attrs
            .iter()
            .find(|(held, _)| held == name)
            .unwrap_or_else(|| panic!("the document's <detect> carries no {name} attribute"))
            .1
            .as_str()
    }
}

/// One `<event>` element of a document's `<Queue>`: its `event` attribute, its `<Params>`
/// children, and its detect records with the shape the document gave them.
struct DocEvent {
    name: String,
    params: Vec<(String, String)>,
    detects: Vec<DocDetect>,
    /// `present` for a `<Detected>` element with children, `empty-element` for an empty one and
    /// `absent` for no element. The reader answers an empty array for all three
    /// (`XMRInstCtor.cs` 964 and 1040-1047), and the recording says which the document carried.
    shape: &'static str,
}

/// The document's text between `<Queue>` and `</Queue>`.
fn queue_body(document: &str) -> &str {
    let open = "<Queue>";
    let start = document
        .find(open)
        .unwrap_or_else(|| panic!("the document carries no <Queue>"));
    let body = start + open.len();
    let close = document[body..]
        .find("</Queue>")
        .unwrap_or_else(|| panic!("the document's <Queue> is not closed"));
    &document[body..body + close]
}

/// Every `<event>` element of a document's queue, in the document's order.
fn queue_events(document: &str) -> Vec<DocEvent> {
    let mut out = Vec::new();
    let mut rest = queue_body(document);
    let marker = "<event event=\"";
    while let Some(at) = rest.find(marker) {
        let head = &rest[at + marker.len()..];
        let named = head
            .find('"')
            .unwrap_or_else(|| panic!("an <event> element whose name is not quoted"));
        let name = head[..named].to_owned();
        let body_at = at + marker.len() + named + 2;
        let closed = rest[body_at..]
            .find("</event>")
            .unwrap_or_else(|| panic!("an <event> element that is not closed"));
        out.push(queue_event(name, &rest[body_at..body_at + closed]));
        rest = &rest[body_at + closed..];
    }
    assert!(!out.is_empty(), "the document's <Queue> carries no event");
    out
}

fn queue_event(name: String, body: &str) -> DocEvent {
    let params = match body.find("<Params>") {
        Some(at) => {
            let closed = body[at..]
                .find("</Params>")
                .unwrap_or_else(|| panic!("a <Params> element that is not closed"));
            typed_items(&body[at + "<Params>".len()..at + closed])
        }
        None => Vec::new(),
    };
    let (shape, detects) = if body.contains("<Detected>") {
        let at = body.find("<Detected>").unwrap();
        let closed = body[at..]
            .find("</Detected>")
            .unwrap_or_else(|| panic!("a <Detected> element that is not closed"));
        (
            "present",
            detect_items(&body[at + "<Detected>".len()..at + closed]),
        )
    } else if body.contains("<Detected/>") {
        ("empty-element", Vec::new())
    } else {
        ("absent", Vec::new())
    };
    DocEvent {
        name,
        params,
        detects,
        shape,
    }
}

/// The `<Item type="…">text</Item>` children of a `<Params>` element.
fn typed_items(body: &str) -> Vec<(String, String)> {
    let mut out = Vec::new();
    let mut rest = body;
    while let Some(at) = rest.find("<Item ") {
        // Every offset below is into `tag`, the text from the element's own `<`, so what advances
        // `rest` has to add `at` back. Reading them as offsets into `rest` shifts the element text
        // by `at` and hands back the start tag's `>` as part of it.
        let tag = &rest[at..];
        let open = tag
            .find('>')
            .unwrap_or_else(|| panic!("an <Item> element whose start tag is not closed"));
        let attrs = attributes(&tag["<Item ".len()..open]);
        let kind = attrs
            .iter()
            .find(|(name, _)| name == "type")
            .unwrap_or_else(|| panic!("an <Item> element with no type attribute"))
            .1
            .clone();
        let closed = tag[open + 1..]
            .find("</Item>")
            .unwrap_or_else(|| panic!("an <Item> element that is not closed"));
        out.push((kind, unescape(&tag[open + 1..open + 1 + closed])));
        rest = &tag[open + 1 + closed + "</Item>".len()..];
    }
    out
}

/// The `<detect …>key</detect>` children of a `<Detected>` element.
fn detect_items(body: &str) -> Vec<DocDetect> {
    let mut out = Vec::new();
    let mut rest = body;
    while let Some(at) = rest.find("<detect ") {
        // As in `typed_items`: the offsets are into `tag`, not into `rest`.
        let tag = &rest[at..];
        let open = tag
            .find('>')
            .unwrap_or_else(|| panic!("a <detect> element whose start tag is not closed"));
        let attrs = attributes(&tag["<detect ".len()..open]);
        let closed = tag[open + 1..]
            .find("</detect>")
            .unwrap_or_else(|| panic!("a <detect> element that is not closed"));
        let key = tag[open + 1..open + 1 + closed].trim().to_owned();
        out.push(DocDetect { attrs, key });
        rest = &tag[open + 1 + closed + "</detect>".len()..];
    }
    out
}

/// The `name="value"` pairs of one start tag. The values carry spaces — a vector attribute is
/// `<1.25, 2.5, 3.75>` — so this scans for the closing quote rather than splitting on space.
fn attributes(open: &str) -> Vec<(String, String)> {
    let mut out = Vec::new();
    let mut rest = open.trim();
    while !rest.is_empty() {
        let eq = rest
            .find('=')
            .unwrap_or_else(|| panic!("an attribute with no value in {open}"));
        let name = rest[..eq].trim().to_owned();
        let after = &rest[eq + 1..];
        assert!(
            after.starts_with('"'),
            "an attribute value that is not quoted in {open}"
        );
        let end = after[1..]
            .find('"')
            .unwrap_or_else(|| panic!("an unterminated attribute value in {open}"));
        out.push((name, unescape(&after[1..1 + end])));
        rest = after[2 + end..].trim_start();
    }
    out
}

/// The two escapes the documents carry. Every ampersand here belongs to one of them; an `&amp;`,
/// a `&quot;` or a numeric character reference would survive the two replacements, so the
/// assertion names what is left rather than assuming the documents hold no other escape.
fn unescape(text: &str) -> String {
    let out = text.replace("&lt;", "<").replace("&gt;", ">");
    assert!(
        !out.contains('&'),
        "a fixture value carries an escape other than &lt; and &gt;: {text}"
    );
    out
}

// ── The recording ─────────────────────────────────────────────────────────────

/// One section of the recording: its name and the lines it carries, in order.
struct Section {
    name: String,
    lines: Vec<String>,
}

impl Section {
    /// The tab-separated fields of every line keyed `key`. A longer key that starts with `key` —
    /// `said-count` against `said`, `state-entry` against `state` — does not match, because what
    /// follows the key has to be a tab.
    fn fields(&self, key: &str) -> Vec<Vec<&str>> {
        self.lines
            .iter()
            .filter_map(|line| line.strip_prefix(key))
            .filter_map(|rest| rest.strip_prefix('\t'))
            .map(|rest| rest.split('\t').collect())
            .collect()
    }

    /// The one line keyed `key`, and its single value.
    fn value(&self, key: &str) -> &str {
        let found = self.fields(key);
        assert_eq!(
            found.len(),
            1,
            "{} holds {} {key} lines",
            self.name,
            found.len()
        );
        assert_eq!(found[0].len(), 1, "{key} carries {} fields", found[0].len());
        found[0][0]
    }

    /// The text of every `said` line, in order.
    fn said(&self) -> Vec<&str> {
        self.lines
            .iter()
            .filter_map(|line| line.strip_prefix("said\t"))
            .collect()
    }
}

/// The recording parsed into its header and its two sections.
fn recording() -> (String, String, String, Vec<Section>) {
    let text = include_str!("../../../fixtures/script-oracle/restoredqueue.txt");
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

/// Whether `restoredqueue.lsl` declares a handler for an event. The match is at the start of a
/// line and not anywhere in it: `sensor(` is a substring of `no_sensor()`, so a plain `contains`
/// would read the no-sensor handler as declaring both and the row's filter case would rest on a
/// string that cannot tell the two apart. The filter case rests on this, and the script is a
/// fixture, so the question is answered off its source and not off the document or the recording
/// agreeing about it.
fn script_declares(script: &str, event: &str) -> bool {
    script.lines().any(|line| {
        line.trim_start()
            .strip_prefix(event)
            .is_some_and(|rest| rest.starts_with('('))
    })
}

/// The P4.19j recording against the row: the restored events in the document's order, their
/// detect records, the empty detect arrays left empty, and the one event the script has no
/// handler for restored but not delivered.
#[test]
fn the_restored_queue_recording_is_what_the_row_names() {
    let text = include_str!("../../../fixtures/script-oracle/restoredqueue.txt");
    let digest = include_str!("../../../fixtures/script-oracle/restoredqueue.sha256");
    let document = include_str!("../../../fixtures/script-oracle/restoredqueue.xml");
    let stopped = include_str!("../../../fixtures/script-oracle/restoredqueue-stopped.xml");
    let script = include_str!("../../../fixtures/script-oracle/restoredqueue.lsl");

    assert_eq!(
        sha256(text),
        digest.trim(),
        "the digest does not cover the recording"
    );

    let (pin, engine, script_hash, sections) = recording();
    assert_eq!(pin, PIN);
    assert_eq!(engine, CARRIED_ENGINE);
    assert_eq!(
        script_hash,
        sha256(script),
        "the recording does not hash the script it ran"
    );
    assert_eq!(
        sections.iter().map(|s| s.name.as_str()).collect::<Vec<_>>(),
        ["stopped", "running"],
        "the recording's sections are not the row's two"
    );
    assert_ne!(
        sections[0].value("item"),
        sections[1].value("item"),
        "both sections ran on one item, so the two runs share a harness state"
    );

    // The filter case is a fact about the script: every queued event but one has a handler, and
    // the one that has not is the one the run's `dequeued` count carries and its said lines do not.
    let events = queue_events(document);
    for event in &events {
        assert_eq!(
            script_declares(script, &event.name),
            event.name != UNDELIVERED,
            "restoredqueue.lsl's {} handler and the row's filter case need it to declare \
             every queued event but {UNDELIVERED}",
            event.name
        );
    }
    let queued: Vec<String> = events.iter().map(|event| event.name.clone()).collect();
    let want_ran: Vec<String> = events
        .iter()
        .filter(|event| script_declares(script, &event.name))
        .map(|event| event.name.clone())
        .chain(std::iter::once(REGION_START.to_owned()))
        .collect();
    let params: usize = events.iter().map(|event| event.params.len()).sum();
    let detects: usize = events.iter().map(|event| event.detects.len()).sum();
    let said_lines: usize = want_ran
        .iter()
        .map(|name| {
            1 + events
                .iter()
                .find(|event| &event.name == name)
                .map_or(0, |event| event.detects.len())
        })
        .sum::<usize>();

    for (index, fixture) in [(0usize, stopped), (1, document)] {
        let section = &sections[index];
        let want_running = index == 1;
        assert!(
            is_uuid(section.value("item")),
            "{} carries no item",
            section.name
        );
        assert!(
            is_uuid(section.value("asset")),
            "{} carries no asset",
            section.name
        );
        assert_eq!(section.value("requested"), REQUESTED_ENGINE);
        assert_eq!(
            section.value("held"),
            engine,
            "{} ran on an engine other than the one the scene reports",
            section.name
        );
        assert_ne!(
            section.value("held"),
            REQUESTED_ENGINE,
            "{} never left the shipped default engine, so the document did not place the script",
            section.name
        );
        assert_eq!(
            section.value("document"),
            sha256(fixture),
            "{} does not hash the document it was fed",
            section.name
        );
        assert_eq!(section.value("state"), "default");
        assert_eq!(
            section.value("running"),
            if want_running { "true" } else { "false" }
        );
        assert_eq!(
            section.value("state-entry"),
            "none",
            "{} let a restored script start again",
            section.name
        );
        assert!(
            fixture.contains("<State>default</State>")
                && fixture.contains(&format!(
                    "<Running>{}</Running>",
                    if want_running { "true" } else { "false" }
                )),
            "the fixture document does not carry the state and running flag {} records",
            section.name
        );
        // The queue each section holds is what the document queues: the running section has run
        // it to the end, and the stopped one has not been touched by a run loop at all.
        let want_left = if want_running {
            "0".to_owned()
        } else {
            queued.len().to_string()
        };
        assert_eq!(
            section.value("queue"),
            want_left,
            "{} holds a queue that is not what the document queues",
            section.name
        );
    }

    // The listing is the stopped section's, and the document it lists is the one the running
    // section was fed. The running section reads the queue exactly once, after the pump has reached
    // the run's last said line, and does two things with it: it requires the count it found to be 0
    // and it records that count. What it does not take is a listing, because by the time
    // CreateScriptInstances returns the engine has appended its own region-start changed to what
    // the reader left and the run thread may already be taking events off, so a listing read there
    // would be a race. The two fixtures carry the same <Queue> — they differ only in the Running
    // flag, the item and the asset — and that equality is what ties the stopped section's listing
    // to the running section's delivery.
    assert_eq!(
        queue_body(document),
        queue_body(stopped),
        "the two fixture documents do not carry the same <Queue>"
    );
    {
        let section = &sections[0];

        // The queue is the document's, event for event and in its order.
        let recorded = section.fields("qevent");
        assert_eq!(
            recorded.len(),
            events.len(),
            "{} carries {} qevent lines for {} queued events",
            section.name,
            recorded.len(),
            events.len()
        );
        for (position, event) in events.iter().enumerate() {
            let line = &recorded[position];
            assert_eq!(line.len(), 5, "a qevent line carries {} fields", line.len());
            assert_eq!(
                line[0],
                (position + 1).to_string(),
                "the qevent lines are not numbered in order"
            );
            assert_eq!(line[1], event.name);
            assert_eq!(
                line[2],
                event.params.len().to_string(),
                "{} carries {} parameters and the document's carries {}",
                event.name,
                line[2],
                event.params.len()
            );
            assert_eq!(
                line[3],
                event.detects.len().to_string(),
                "{} carries {} detect records, and the row's empty detect array has to stay empty",
                event.name,
                line[3]
            );
            assert_eq!(line[4], event.shape, "{}'s detect shape", event.name);
        }
        assert_eq!(
            section.fields("qparam").len(),
            params,
            "{} carries the wrong number of qparam lines",
            section.name
        );
        assert_eq!(
            section.fields("qdetect").len(),
            detects,
            "{} carries the wrong number of qdetect lines",
            section.name
        );

        // Every detect record, field for field, is the document's.
        let records = section.fields("qdetect");
        let mut at = 0usize;
        for (position, event) in events.iter().enumerate() {
            for (rank, detect) in event.detects.iter().enumerate() {
                let line = &records[at];
                at += 1;
                assert_eq!(
                    line.len(),
                    12,
                    "a qdetect line carries {} fields",
                    line.len()
                );
                assert_eq!(line[0], (position + 1).to_string());
                assert_eq!(line[1], (rank + 1).to_string());
                assert_eq!(line[2], detect.key, "{} record {}'s key", event.name, rank);
                assert!(
                    is_uuid(line[2]),
                    "{} record {}'s key is not a UUID",
                    event.name,
                    rank
                );
                assert_eq!(line[3], detect.attr("pos"));
                assert_eq!(line[4], detect.attr("linkNum"));
                assert_eq!(line[5], detect.attr("group"));
                assert!(
                    is_uuid(line[5]),
                    "{} record {}'s group is not a UUID",
                    event.name,
                    rank
                );
                assert_eq!(line[6], detect.attr("name"));
                assert!(
                    !line[6].is_empty(),
                    "{} record {} carries no name for the script to probe on",
                    event.name,
                    rank
                );
                assert_eq!(line[7], detect.attr("owner"));
                assert!(
                    is_uuid(line[7]),
                    "{} record {}'s owner is not a UUID",
                    event.name,
                    rank
                );
                assert_eq!(line[8], detect.attr("position"));
                assert_eq!(line[9], detect.attr("rotation"));
                assert_eq!(line[10], detect.attr("type"));
                assert_eq!(line[11], detect.attr("velocity"));
            }
        }
        assert_eq!(
            at,
            records.len(),
            "the qdetect lines are not the document's records"
        );

        // The parameters are in the document's order. Each column is the reader's own answer —
        // the tool reads the type off the instance's queue and asserts it against the document's
        // attribute before it writes the line — so what this loop checks is that the recording
        // carried what the reader answered, and the document is the second copy of it.
        let parameters = section.fields("qparam");
        let mut param_at = 0usize;
        for (position, event) in events.iter().enumerate() {
            for (rank, (kind, value)) in event.params.iter().enumerate() {
                let line = &parameters[param_at];
                param_at += 1;
                assert_eq!(line.len(), 3, "a qparam line carries {} fields", line.len());
                assert_eq!(line[0], (position + 1).to_string());
                assert_eq!(line[1], *kind, "{} parameter {}'s type", event.name, rank);
                assert_eq!(line[2], *value, "{} parameter {}", event.name, rank);
            }
        }
        assert_eq!(
            param_at, params,
            "the qparam lines are not the document's parameters"
        );

        // The surface-touch fields this reader does not assign are the constructor's defaults
        // (Helpers.cs 156-164), and P4.5's detect shape names them.
        let touch = section.fields("qtouch");
        assert_eq!(
            touch.len(),
            1,
            "{} carries {} qtouch lines",
            section.name,
            touch.len()
        );
        assert_eq!(
            touch[0].len(),
            6,
            "a qtouch line carries {} fields",
            touch[0].len()
        );
        for (field, want) in [
            (touch[0][0], "<-1, -1, 0>"),
            (touch[0][1], "<0, 0, 0>"),
            (touch[0][2], "<0, 0, 0>"),
            (touch[0][3], "<0, 0, 0>"),
            (touch[0][4], "<-1, -1, 0>"),
            (touch[0][5], "-1"),
        ] {
            assert_eq!(
                field, want,
                "a restored record's surface-touch field is not the constructor's"
            );
        }
    }

    // The stopped section: nothing ran, so its queue is the reader's work and not the run loop's.
    assert_eq!(sections[0].value("said-count"), "0");
    assert_eq!(sections[0].value("dequeued"), "0");
    assert!(
        sections[0].said().is_empty(),
        "the stopped section carries {} said lines",
        sections[0].said().len()
    );

    // The running section: every queued event the script has a handler for, in the document's
    // order, then the region-start changed the engine posts, and nothing else. The undeclared one
    // is dequeued — `dequeued` counts it — and runs nothing.
    assert_eq!(
        sections[1].value("dequeued"),
        (want_ran.len() + 1).to_string(),
        "the run loop took a different number of events off the queue than the document queues \
         plus the one the engine posts"
    );

    let said = sections[1].said();
    let mut ran: Vec<String> = Vec::new();
    let mut current: Option<String> = None;
    let mut rank = 0usize;
    for line in &said {
        let name = line
            .split(' ')
            .next()
            .filter(|token| !token.is_empty())
            .unwrap_or_else(|| panic!("an empty said line"));
        if let Some(at) = line.find(" detect ") {
            current = Some(name.to_owned());
            rank = 0;
            ran.push(name.to_owned());
            let count: usize = line[at + " detect ".len()..]
                .parse()
                .unwrap_or_else(|error| panic!("a detect count that is not a number: {error}"));
            // The region-start changed is the engine's own event and not one the document queued,
            // so it carries no records: XMRInstCtor.cs 393-423 posts it when the instance is
            // running. Every other event the script reports has to be in the document.
            let queued = events.iter().find(|event| event.name == name);
            let want = if name == REGION_START {
                assert!(
                    queued.is_none(),
                    "{REGION_START} is the engine's own event, so the document must not queue one"
                );
                0
            } else {
                queued
                    .unwrap_or_else(|| {
                        panic!("the script reported an event the document does not queue: {name}")
                    })
                    .detects
                    .len()
            };
            assert_eq!(
                count, want,
                "{name} ran with {count} detect records and the document queues {want}"
            );
            // The script prints the handler's own argument, so the tokens between the event
            // name and " detect " are the parameters the engine delivered: the document's own
            // `<Params>` text, in the document's order, for an event it queued, and the pin's
            // `CHANGED_REGION_START` for the one the engine posts itself. The `qparam` lines
            // carry the queued text and these lines carry the delivered one, and nothing else
            // in the recording joins the two, so without this comparison a run that delivered
            // a different parameter for an event it had restored would still match in the file
            // P4.13b takes its pass rule from.
            let delivered: Vec<&str> = line[name.len()..at]
                .split(' ')
                .filter(|token| !token.is_empty())
                .collect();
            let want_params: Vec<&str> = if name == REGION_START {
                vec![CHANGED_REGION_START]
            } else {
                queued
                    .unwrap_or_else(|| {
                        panic!("the script reported an event the document does not queue: {name}")
                    })
                    .params
                    .iter()
                    .map(|(_, text)| text.as_str())
                    .collect()
            };
            assert_eq!(
                delivered, want_params,
                "{name} was delivered the parameters {delivered:?}, and the document queues \
                 {want_params:?}"
            );
            continue;
        }
        assert!(
            line.contains(" rec "),
            "a said line that is neither a detect count nor a record: {line}"
        );
        assert_eq!(
            current.as_deref(),
            Some(name),
            "a record line that follows a different event than its detect line"
        );
        // What the script read through the real llDetected* getters is the document's record, not
        // merely a record of the right count: the key, the name, the owner, the type and the link
        // number are the document's own text, and the index the script counted agrees with the
        // order the reader put them in.
        let event = events
            .iter()
            .find(|event| event.name == name)
            .unwrap_or_else(|| {
                panic!("the script reported an event the document does not queue: {name}")
            });
        let detect = event.detects.get(rank).unwrap_or_else(|| {
            panic!("{name} reported a record {rank} the document does not carry")
        });
        let reported: usize = line[line.find(" rec ").unwrap() + " rec ".len()..]
            .split(' ')
            .next()
            .unwrap_or_default()
            .parse()
            .unwrap_or_else(|error| panic!("a record index that is not a number: {error}"));
        assert_eq!(reported, rank, "{name} reported its records out of order");
        assert_eq!(
            record_field(line, " key "),
            detect.key,
            "{name} record {rank}'s key"
        );
        assert_eq!(
            record_field(line, " name "),
            detect.attr("name"),
            "{name} record {rank}'s name"
        );
        assert_eq!(
            record_field(line, " owner "),
            detect.attr("owner"),
            "{name} record {rank}'s owner"
        );
        assert_eq!(
            record_field(line, " type "),
            detect.attr("type"),
            "{name} record {rank}'s type"
        );
        assert_eq!(
            record_field(line, " link "),
            detect.attr("linkNum"),
            "{name} record {rank}'s link number"
        );
        // The four fields the five comparisons above do not reach, which are the same four values
        // the `qdetect` listing is asserted against above — `position`, `velocity`, the document's
        // `pos` as the grab, and `rotation` — rendered by the engine's own `ToString` at six
        // decimals. The recording carries all nine of them and the match compared five, so a
        // record line carrying a `grab` from somewhere other than the document would have
        // matched. The rendering is the document's values at six decimals and not the document's
        // text, which is why this compares against `lsl_rendered` and not against
        // `detect.attr` directly.
        for (marker, attribute) in [
            (" pos ", "position"),
            (" vel ", "velocity"),
            (" grab ", "pos"),
            (" rot ", "rotation"),
        ] {
            assert_eq!(
                record_field(line, marker),
                lsl_rendered(detect.attr(attribute)),
                "a record line's {marker} field is not the document's {attribute} rendered"
            );
        }
        rank += 1;
    }
    assert_eq!(
        ran, want_ran,
        "the events that ran are not the document's, in its order"
    );
    assert!(
        !ran.contains(&UNDELIVERED.to_owned()),
        "{UNDELIVERED} ran although the script has no handler for it"
    );
    assert_eq!(
        said.len(),
        said_lines,
        "the script spoke a different number of lines than the records it ran carry"
    );

    // Every line of the recording is classified, so a kind the row does not name cannot arrive.
    let mut want: BTreeMap<&str, usize> = BTreeMap::new();
    for (key, count) in [
        ("pin", 1),
        ("engine", 1),
        ("script", 1),
        ("section", 2),
        ("item", 2),
        ("asset", 2),
        ("requested", 2),
        ("held", 2),
        ("document", 2),
        ("state", 2),
        ("running", 2),
        ("state-entry", 2),
        ("dequeued", 2),
        ("queue", 2),
        ("qevent", events.len()),
        ("qparam", params),
        ("qdetect", detects),
        ("qtouch", 1),
        ("said-count", 1),
        ("said", said_lines),
    ] {
        *want.entry(key).or_default() += count;
    }
    let mut seen: BTreeMap<&str, usize> = BTreeMap::new();
    for line in text.lines() {
        let key = line
            .split(['\t', ' '])
            .next()
            .filter(|token| !token.is_empty())
            .unwrap_or_else(|| panic!("an empty recording line"));
        *seen.entry(key).or_default() += 1;
    }
    assert_eq!(
        seen, want,
        "the recording carries a line nothing classifies"
    );
}
