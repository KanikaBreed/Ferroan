// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT

//! Q546's creation stamps and Pacific wall clock recording against the pin:
//! `fixtures/script-oracle/creation.txt`, written by `tools/script-oracle`
//! from a real Phlox engine on the Tranquillity pin, replayed here on the
//! Ferroan frame through the region-start path — the entry the production
//! region start runs and the entry the bridge's part owner serves (D39: the
//! frame owns the scene state, and the script thread blocks for the answer
//! while this frame thread answers its own request loop).
//!
//! The recording holds seven sections. `default` is the shipped stance, no
//! `[OSSL]` key at all, on which the pin's gate refuses the three creation
//! stamps — each body opens with `OsslCheck(TlLow, ...)` (`LSLSystemAPI.cs`
//! 11938, 11945, 11952) and the gate's own maximum is `VeryLow`
//! (`OsslGate.cs` 93-107) — and stops the script. `stamps` and `nostamps`
//! raise the maximum to `Low` so the calls reach their bodies, on a region
//! that carries a stamp and an id and on one that carries neither: the row's
//! "a region with stamps and one without". `allow-line` reads the
//! per-function `Allow_` line both ways. `wallclock` is `osGetPSTWallclock`,
//! which reaches neither the gate nor a helper that does
//! (`LSLSystemAPI.cs` 14144-14148) and so answers under the same stance that
//! refuses the stamps. `switch-off-stamps` and `switch-off-wallclock` are the
//! review round's stance, the master switch off (`AllowOSFunctions = false`):
//! the stamps die with the bare `Check()`'s text (`OsslGate.cs` 115-119, the
//! switch tested first at 121-123), and the wall clock answers — the pin's
//! side of the shape the binding marker's `gate=none` keeps Ferroan's side
//! of, the generated arm running no master-switch test the pin's body never
//! runs.
//!
//! # What the wall-clock section carries
//!
//! `osGetPSTWallclock()` takes no instant and reads `DateTime.UtcNow`, which
//! no recording can freeze — the pin's `Clock.SetSourceForTesting` moves the
//! engine's clock, not .NET's. So the section holds the three verdicts the
//! pin's own test asserts (`OsslReadOnlyTests.cs` 127, 142) where the clock's
//! value would be, and the row's "at a fixed clock across the daylight
//! change" as the pin's **own conversion** at twenty-five fixed instants:
//! `(float)TimeZoneInfo.ConvertTime(instant, OsslPstZone).TimeOfDay.TotalSeconds`,
//! the expression of `14147` with the clock fixed.
//! `the_wallclock_cases_match_the_pins_conversion` compares Ferroan's rule
//! against every one of them, and those instants are the non-circular
//! evidence: they come from the pinned runtime's zone database, not from
//! Ferroan's rule. The live reading is compared nowhere, because a value that
//! moves cannot be recorded;
//! `the_wallclock_is_ungated_where_the_stamps_are_refused` is the live half's
//! end-to-end, on the very frame configuration that refuses the stamps.
//!
//! The rules the recording cannot carry are tested beside the replay: the
//! gone part's refusal is Q432c's and is not repeated here, and the three
//! stamps read the region's settings rather than a part's, so the pin's
//! null-host and gone-part rules do not reach them.

use super::*;
use ferroan_scripting::{RegionNote, SceneArgs};

/// The pin the recording is of (REFERENCES.md, `OpenSim-Tranquillity`).
const CREATION_PIN: &str = "7dbaf74dd6d4c520d31875b7e37a31fade29323a";

/// The longest the replay waits for the frame's answer and its last note.
const CREATION_WAIT: Duration = Duration::from_secs(60);

/// The part and the item the replay drives. The oracle rezzes with the item
/// id its own harness draws, which the recording does not carry; the part's
/// UUID is what the region start's owner resolves to.
const CREATION_PART: u128 = 0x5460_0001;
const CREATION_ITEM: u128 = 0x5460_0011;

/// The asset keys the oracle rezzed each section with (Creation.cs
/// `CreationAsset`, one key per section and not one per set: the loader's
/// bytecode cache is a file keyed on the asset id, so a section that rezzed on
/// an earlier section's key would start the earlier section's compiled script
/// and never see its own source). All seven sections record theirs on an
/// `asset` line and the replay drives the recorded key, so a stop's shout
/// compares as bytes and not as a shape; the two wall-clock sections' keys
/// are tied to the pin's run the same way, though being ungated no shout
/// names them.
const CREATION_ASSET_PREFIX: &str = "00000000-0000-0000-0000-00000546";

/// The stamp and the id the `stamps` section installs (Creation.cs
/// `CreationStampSeconds`, `CreationStampId`): 2026-01-01T13:05:09Z, which is
/// the epoch's own reading the pin's stamp arithmetic renders.
const CREATION_STAMP_SECONDS: i32 = 1_767_272_709;
const CREATION_STAMP_ID: &str = "00000000-0000-0000-0000-000005460546";

/// The region ini the sections run on. `CREATION_SHIPPED_INI` carries no
/// `[OSSL]` key, which is the shipped stance: the gate's own maximum.
const CREATION_SHIPPED_INI: &str = "[Startup]\nphysics = Jolt\n";
const CREATION_LOW_INI: &str = "[Startup]\nphysics = Jolt\n[OSSL]\nOSFunctionThreatLevel = Low\n";
const CREATION_ALLOW_INI: &str = "[Startup]\nphysics = Jolt\n[OSSL]\n\
     Allow_osLoadedCreationID = true\nAllow_osLoadedCreationDate = false\n";

/// The review round's stance: the master switch off, the `[OSSL]` key the
/// pin's gate reads (`AllowOSFunctions`, `OsslGate.cs` 94) set to false.
/// Under it the stamps die with the switch's own text and the wall clock
/// answers, which the `switch-off-stamps` and `switch-off-wallclock`
/// sections record and the two tests below replay.
const CREATION_SWITCH_OFF_INI: &str =
    "[Startup]\nphysics = Jolt\n[OSSL]\nAllowOSFunctions = false\n";

/// The master switch's own stop text: the pin's bare `Check()` throws it
/// (`OsslGate.cs` 115-119), the upstream "funtions" typo and all, and the
/// switch-off stance's stamps die with it because `Check(level, function,
/// …)` tests the switch before the per-function test (`OsslGate.cs`
/// 121-123). Q530's inertia gate section carries the same text for
/// `osGetInertiaData`; this row's own stamp carries it here.
const CREATION_SWITCH_OFF_REFUSAL: &str =
    "OSSL Permission Error: All unsafe OSSL funtions disabled";

/// The gate's refusal of the first stamp at the shipped stance: `Test`'s
/// reason (`OsslGate.cs` 208-212) inside `Check`'s wrap (121-128), with the
/// reason's own two spaces after "denied".
const CREATION_SHIPPED_REFUSAL: &str = "OSSL Permission Error: osLoadedCreationDate \
     permission denied.  Allowed threat level is VeryLow but function threat level is Low";

/// 2007-01-01T00:00:00Z in Unix seconds. Every recorded instant is at or
/// after it: the rule Ferroan carries is the one in force from 2007, and
/// `osGetPSTWallclock` reads the present, so an earlier instant is outside
/// what the function can observe.
const CREATION_EARLIEST_EPOCH: i64 = 1_167_609_600;

/// One fixed instant the pin's own zone rendered: its name, the Unix seconds
/// of the UTC instant, and `(float)TimeOfDay.TotalSeconds` at it.
struct CreationCase {
    name: String,
    epoch: i64,
    seconds: f32,
}

/// One recorded section. Every field is `Option` because the sections do not
/// all carry the same lines, and `the_creation_recording_is_what_the_row_names`
/// asserts which ones each must hold.
struct CreationSection {
    name: String,
    engine: Option<String>,
    ossl: Vec<String>,
    stamp_datetime: Option<String>,
    stamp_id: Option<String>,
    script: Option<String>,
    asset: Option<String>,
    says: Vec<(i32, Vec<u8>)>,
    state: Option<String>,
    status: Option<String>,
    on_run_queue: Option<String>,
    queue: Option<usize>,
    zone: Option<String>,
    base_offset: Option<i32>,
    dst: Option<String>,
    live: Vec<(String, String)>,
    cases: Vec<CreationCase>,
}

impl CreationSection {
    /// The recorded `terminated=` text of a stop, as the pin's status record
    /// carries it (`SchedulerHarness.StatusOf`).
    fn terminated(&self) -> Option<&str> {
        self.status
            .as_deref()?
            .split_once(" terminated=")
            .map(|(_, text)| text)
    }

    /// The asset key the oracle rezzed this section with, which the replay's
    /// own item carries so the two runs' stops name the same key.
    fn asset_key(&self) -> &str {
        self.asset
            .as_deref()
            .unwrap_or_else(|| panic!("the {} section records no asset key", self.name))
    }
}

/// The recording, its digest and its two input files, every tie checked: the
/// digest over the recording, the pin, the engine, and the shape — seven
/// sections in the order the oracle runs them.
struct CreationRecording {
    sections: Vec<CreationSection>,
    /// The stamp cases `creation-cases.txt` names, by name and expression.
    stamp_cases: Vec<(String, String)>,
    /// The wall-clock instants `creation-cases.txt` names, by name and epoch.
    wall_epochs: Vec<(String, i64)>,
}

impl CreationRecording {
    fn section(&self, name: &str) -> &CreationSection {
        self.sections
            .iter()
            .find(|section| section.name == name)
            .unwrap_or_else(|| panic!("the recording holds no {name} section"))
    }

    /// One fixed instant's recorded reading, by its name in the case list.
    fn case(&self, name: &str) -> &CreationCase {
        self.section("wallclock")
            .cases
            .iter()
            .find(|case| case.name == name)
            .unwrap_or_else(|| panic!("the recording holds no {name} wall-clock case"))
    }
}

fn new_section() -> CreationSection {
    CreationSection {
        name: String::new(),
        engine: None,
        ossl: Vec::new(),
        stamp_datetime: None,
        stamp_id: None,
        script: None,
        asset: None,
        says: Vec::new(),
        state: None,
        status: None,
        on_run_queue: None,
        queue: None,
        zone: None,
        base_offset: None,
        dst: None,
        live: Vec::new(),
        cases: Vec::new(),
    }
}

fn creation_recording() -> CreationRecording {
    let text = include_str!("../../../../../fixtures/script-oracle/creation.txt");
    let digest = include_str!("../../../../../fixtures/script-oracle/creation.sha256");
    assert_eq!(
        creation_sha256(text.as_bytes()),
        digest.trim(),
        "the digest does not cover the recording"
    );

    let mut sections: Vec<CreationSection> = Vec::new();
    for line in text.lines() {
        let (key, rest) = line
            .split_once(' ')
            .unwrap_or_else(|| panic!("a creation.txt line has no key: {line}"));
        match key {
            "pin" => assert_eq!(rest, CREATION_PIN, "creation.txt is not at the pin"),
            "section" => {
                sections.push(new_section());
                sections.last_mut().expect("a section was just pushed").name = rest.to_owned();
            }
            "engine" => {
                assert_eq!(
                    rest, "InWorldz.Phlox",
                    "creation.txt was not recorded on the pinned Phlox engine"
                );
                current(&mut sections).engine = Some(rest.to_owned());
            }
            "ossl" => current(&mut sections).ossl.push(rest.to_owned()),
            "stamp-datetime" => current(&mut sections).stamp_datetime = Some(rest.to_owned()),
            "stamp-id" => current(&mut sections).stamp_id = Some(rest.to_owned()),
            "script" => current(&mut sections).script = Some(rest.to_owned()),
            "asset" => current(&mut sections).asset = Some(rest.to_owned()),
            "said" => {
                let (channel, hex) = rest
                    .split_once(' ')
                    .unwrap_or_else(|| panic!("a said line has no hex: {line}"));
                let channel: i32 = channel
                    .parse()
                    .unwrap_or_else(|error| panic!("the said channel is not a number: {error}"));
                current(&mut sections).says.push((channel, hex_decode(hex)));
            }
            "state" => current(&mut sections).state = Some(rest.to_owned()),
            "status" => current(&mut sections).status = Some(rest.to_owned()),
            "on-run-queue" => current(&mut sections).on_run_queue = Some(rest.to_owned()),
            "queue" => {
                let count: usize = rest
                    .parse()
                    .unwrap_or_else(|error| panic!("the queue count is not a number: {error}"));
                current(&mut sections).queue = Some(count);
            }
            "wallclock-zone" => current(&mut sections).zone = Some(rest.to_owned()),
            "wallclock-base-offset" => {
                let seconds: i32 = rest
                    .parse()
                    .unwrap_or_else(|error| panic!("the base offset is not a number: {error}"));
                current(&mut sections).base_offset = Some(seconds);
            }
            "wallclock-dst" => current(&mut sections).dst = Some(rest.to_owned()),
            "wallclock-live-range" | "wallclock-live-pacific" | "wallclock-live-not-local" => {
                current(&mut sections)
                    .live
                    .push((key.to_owned(), rest.to_owned()));
            }
            "wallclock-case" => {
                let mut words = rest.split(' ');
                let name = words.next().expect("a case has no name").to_owned();
                let epoch: i64 = words
                    .next()
                    .unwrap_or_else(|| panic!("the case {name} has no epoch"))
                    .parse()
                    .unwrap_or_else(|error| {
                        panic!("the case {name} epoch is not a number: {error}")
                    });
                let seconds: f32 = words
                    .next()
                    .unwrap_or_else(|| panic!("the case {name} has no reading"))
                    .parse()
                    .unwrap_or_else(|error| {
                        panic!("the case {name} reading is not a number: {error}")
                    });
                assert!(
                    words.next().is_none(),
                    "the case {name} line has extra words: {line}"
                );
                current(&mut sections).cases.push(CreationCase {
                    name,
                    epoch,
                    seconds,
                });
            }
            other => panic!("creation.txt holds an unrecognised {other} line: {line}"),
        }
    }

    let cases_text = include_str!("../../../../../fixtures/script-oracle/creation-cases.txt");
    let mut stamp_cases = Vec::new();
    let mut wall_epochs = Vec::new();
    for line in cases_text.lines() {
        let (name, value) = line
            .split_once('\t')
            .unwrap_or_else(|| panic!("a case line has no tab: {line}"));
        match value.parse::<i64>() {
            Ok(epoch) => wall_epochs.push((name.to_owned(), epoch)),
            Err(_) => stamp_cases.push((name.to_owned(), value.to_owned())),
        }
    }
    assert_eq!(
        stamp_cases.len(),
        3,
        "the case list does not name three stamps"
    );
    // The exact count, as a literal and not as a constant this file also reads:
    // `creation-cases.txt` and `creation.txt` are both generated from the one
    // `CreationWallCases` array in `Creation.cs`, so a floor — this was
    // `!is_empty()` here and `>= 20` at the recording's own side — lets a
    // regeneration that dropped instants shrink both sides together and still
    // pass. Twenty-five is the number `Creation.cs` 45, 137 and 399, this file's
    // own header at 32 and both READMEs state.
    assert_eq!(
        wall_epochs.len(),
        25,
        "creation-cases.txt names {} wall-clock instants, not the twenty-five the docs name",
        wall_epochs.len()
    );

    CreationRecording {
        sections,
        stamp_cases,
        wall_epochs,
    }
}

/// The section the lines after a `section` line belong to.
fn current(sections: &mut [CreationSection]) -> &mut CreationSection {
    sections
        .last_mut()
        .expect("a creation.txt line before any section")
}

// ── The frame the replay drives ──────────────────────────────────────────────

/// The replay's one part, holding one stored running LSL item.
fn creation_part() -> ObjectPart {
    let mut part = crate::xml::blank_part();
    part.uuid = Uuid::from_u128(CREATION_PART);
    let mut row = crate::xml::blank_item(1);
    row.item_id = Uuid::from_u128(CREATION_ITEM);
    row.inv_type = INV_TYPE_LSL;
    row.running = true;
    part.items.push(row);
    part
}

/// A frame holding that part, opened on the region ini the section's gate
/// reads. `open_scene` builds the gate from this same config
/// (`PhloxEngine.Initialise`, `PhloxEngine.cs` 248-251), so the ini is the
/// section's `[OSSL]` keys and nothing else.
fn creation_frame(ini: &str) -> TerrainFrame {
    TerrainFrame::with_object_settings(
        None,
        None,
        Arc::new(vec![ObjectGroup {
            from_item_id: Uuid::nil(),
            rez_parameter: None,
            parts: vec![creation_part()],
        }]),
        None,
        crate::PhysicsScaleLimits::default(),
        true,
        true,
        String::new(),
        Config::parse(ini).expect("the region ini parses"),
    )
    .expect("the frame opens")
}

/// Install the region's settings: a stamp and an id, or the fresh pair a
/// region whose store gave nothing carries — the C# field initializers
/// (`RegionSettings.cs` 425 and 452), which is what
/// [`crate::region_info::RegionInfoModel::default`] holds and what the pin's
/// `nostamps` section asserts before it runs.
fn install_settings(frame: &TerrainFrame, seconds: i32, id: &str) {
    let mut model = crate::region_info::RegionInfoModel::default();
    model.settings.loaded_creation_datetime = seconds;
    model.settings.loaded_creation_id = id.to_owned();
    frame
        .set_region_info_model(model)
        .expect("the frame is running")
        .blocking_wait()
        .expect("the settings install");
}

/// The region start of the replay's item through the frame, as the production
/// region start runs it, with the notes the sink carried until it went quiet.
/// `asset` is the key the section the caller replays recorded, so a stop's shout
/// names the key the pin's run named.
fn start_creation(
    frame: &TerrainFrame,
    asset: &str,
    source: &str,
) -> (RegionScriptOutcome, Vec<RegionNote>) {
    let item = RegionScriptItem {
        item_id: Uuid::from_u128(CREATION_ITEM),
        part_id: Uuid::from_u128(CREATION_PART),
        asset_id: Uuid::parse_str(asset).expect("the recorded asset is a key"),
    };
    let (tx, rx) = mpsc::channel();
    let sink: RegionSink = Box::new(move |note| {
        let _ = tx.send(note);
    });
    let outcome = frame
        .start_region_script(item, source.as_bytes(), true, sink, shipped_layout())
        .expect("the frame is running")
        .blocking_wait()
        .expect("the frame answered");
    let mut notes = Vec::new();
    let mut wait = CREATION_WAIT;
    while let Ok(note) = rx.recv_timeout(wait) {
        notes.push(note);
        wait = Duration::from_millis(250);
    }
    (outcome, notes)
}

/// The say lines the sink carried, in order. The pin's kill shout rides here
/// too, as the say it is: one chat message on `DEBUG_CHANNEL`.
fn sink_says(notes: &[RegionNote]) -> Vec<HostSay> {
    notes
        .iter()
        .flat_map(|note| match note {
            RegionNote::Says(says) => says.clone(),
            _ => Vec::new(),
        })
        .collect()
}

/// Every said line against the recording's, byte for byte, channel and all.
fn assert_says(what: &str, got: &[HostSay], recorded: &CreationSection) {
    assert_eq!(
        got.len(),
        recorded.says.len(),
        "the {what} section said {} lines, the pin recorded {}",
        got.len(),
        recorded.says.len()
    );
    for (index, (got, want)) in got.iter().zip(&recorded.says).enumerate() {
        assert_eq!(
            got.channel, want.0,
            "the {what} section's line {index} is on channel {}, the pin recorded {}",
            got.channel, want.0
        );
        assert_eq!(
            &got.message,
            &want.1,
            "the {what} section's line {index}: Ferroan says {:?}, the pin recorded {:?}",
            String::from_utf8_lossy(&got.message),
            String::from_utf8_lossy(&want.1)
        );
    }
}

/// The recording is of the source this test drives, and the stop the pin
/// recorded is the gate's — a named function refused for a named reason, or
/// under the review round's switch-off stance the master switch's own text —
/// with the script killed and off the run queue.
fn assert_stop(section: &CreationSection, source: &str, refusal: &str) -> String {
    assert_eq!(
        section.script.as_deref(),
        Some(creation_sha256(source.as_bytes()).as_str()),
        "the {} section is not the recording of this source",
        section.name
    );
    let terminated = section
        .terminated()
        .unwrap_or_else(|| panic!("the {} section records no stop", section.name))
        .to_owned();
    assert_eq!(
        terminated, refusal,
        "the {} section's stop is not the gate's refusal",
        section.name
    );
    let status = section
        .status
        .as_deref()
        .unwrap_or_else(|| panic!("the {} section records no status", section.name));
    assert!(
        status.contains("RunState=Killed") && status.contains("GeneralEnable=False"),
        "the {} section's script is not killed: {status}",
        section.name
    );
    assert_eq!(
        section.on_run_queue.as_deref(),
        Some("false"),
        "the {} section's script is still on the run queue",
        section.name
    );
    terminated
}

/// One scene call driven straight at the frame's handler, the way the bridge
/// drives it (D181): the frame answers from its own request loop.
fn scene_call_answer(frame: &TerrainFrame, func: i32) -> SceneAnswer {
    let (tx, rx) = mpsc::channel();
    frame
        .request(Request::ScriptScene {
            call: SceneCall {
                func,
                owner: SceneOwner::Part(Uuid::from_u128(CREATION_PART)),
                session: ferroan_scripting::SessionId::Item(Uuid::nil()),
                item: None,
                args: SceneArgs::default(),
            },
            reply: tx,
        })
        .expect("the frame is running");
    rx.recv_timeout(CREATION_WAIT)
        .expect("the frame did not answer")
}

/// The `[OSSL]` section's keys of one region ini, in order, each as
/// `name = value` — the same reading `OsslGate::new` makes, written out so the
/// recording's `ossl` lines and the Rust config can be compared. An ini with no
/// `[OSSL]` section is the shipped stance, which is what the oracle records as
/// `(shipped)` and not as an empty list.
fn ossl_keys(ini: &str) -> Vec<String> {
    let mut in_ossl = false;
    let mut keys = Vec::new();
    for line in ini.lines() {
        let line = line.trim();
        if line.starts_with('[') {
            in_ossl = line == "[OSSL]";
            continue;
        }
        if in_ossl && let Some((name, value)) = line.split_once('=') {
            keys.push(format!("{} = {}", name.trim(), value.trim()));
        }
    }
    if keys.is_empty() {
        keys.push("(shipped)".to_owned());
    }
    keys
}

fn hex_decode(text: &str) -> Vec<u8> {
    assert!(
        text.len().is_multiple_of(2),
        "the hex in the recording has a half byte"
    );
    (0..text.len() / 2)
        .map(|i| u8::from_str_radix(&text[2 * i..2 * i + 2], 16).expect("the hex is hex"))
        .collect()
}

fn creation_sha256(bytes: &[u8]) -> String {
    use sha2::{Digest, Sha256};
    Sha256::digest(bytes)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

// ── The recording's own shape ────────────────────────────────────────────────

/// What the row names, on the recording's side: the seven sections in the
/// oracle's order, the asset key and the engine every rezzed section carries,
/// the stamp and the id the stamp sections set, the zone the pin resolved,
/// and — the row's own distinction — that the region with stamps and the
/// region without are recorded as **different** text, not as the same text
/// twice.
#[test]
fn the_creation_recording_is_what_the_row_names() {
    let recording = creation_recording();
    let names: Vec<&str> = recording
        .sections
        .iter()
        .map(|section| section.name.as_str())
        .collect();
    assert_eq!(
        names,
        [
            "default",
            "stamps",
            "nostamps",
            "allow-line",
            "wallclock",
            "switch-off-stamps",
            "switch-off-wallclock",
        ],
        "the recording's sections are not the row's seven"
    );

    // One asset key per section, in the oracle's order and all distinct. The
    // keys are the loader's bytecode-cache key, so two sections on one key
    // would run the first section's compiled script under the second, which is
    // what the oracle's first generate run recorded before the keys were split.
    let mut assets = Vec::new();
    for (index, name) in [
        "default",
        "stamps",
        "nostamps",
        "allow-line",
        "wallclock",
        "switch-off-stamps",
        "switch-off-wallclock",
    ]
    .iter()
    .enumerate()
    {
        let section = recording.section(name);
        let want = format!("{CREATION_ASSET_PREFIX}{:04}", index + 1);
        assert_eq!(
            section.asset.as_deref(),
            Some(want.as_str()),
            "the {name} section's asset is not the key the oracle gives section {}",
            index + 1
        );
        assets.push(section.asset_key().to_owned());
        assert!(
            section.script.is_some(),
            "the {name} section records no script hash"
        );
        assert_eq!(
            section.engine.as_deref(),
            Some("InWorldz.Phlox"),
            "the {name} section was not recorded on Phlox"
        );
    }
    for (index, asset) in assets.iter().enumerate() {
        for other in &assets[index + 1..] {
            assert_ne!(
                asset, other,
                "two sections carry one asset key, so the oracle's bytecode cache would run one section's script under the other"
            );
        }
    }

    // The `[OSSL]` keys each section ran under, against the region ini the
    // replay opens for it. The recording's lines and the Rust config are the
    // same gate read two ways, and a drift between them would let a section
    // pass on one side's configuration and fail on the other's.
    for (name, ini) in [
        ("default", CREATION_SHIPPED_INI),
        ("stamps", CREATION_LOW_INI),
        ("nostamps", CREATION_LOW_INI),
        ("allow-line", CREATION_ALLOW_INI),
        ("wallclock", CREATION_SHIPPED_INI),
        ("switch-off-stamps", CREATION_SWITCH_OFF_INI),
        ("switch-off-wallclock", CREATION_SWITCH_OFF_INI),
    ] {
        let recorded: Vec<&str> = recording
            .section(name)
            .ossl
            .iter()
            .map(String::as_str)
            .collect();
        assert_eq!(
            recorded,
            ossl_keys(ini),
            "the {name} section's recorded [OSSL] lines are not the keys the replay's ini sets"
        );
    }

    let stamps = recording.section("stamps");
    // The sections whose script calls a stamp all ran on the one the replay
    // installs. `default`, `allow-line` and `switch-off-stamps` are refused
    // before their bodies read it, so a stamp on the region is what proves the
    // refusal is the gate's and not a region with nothing to answer.
    for name in ["default", "stamps", "allow-line", "switch-off-stamps"] {
        let section = recording.section(name);
        assert_eq!(
            section.stamp_datetime.as_deref(),
            Some(CREATION_STAMP_SECONDS.to_string().as_str()),
            "the {name} section's stamp is not the one the replay installs"
        );
        assert_eq!(
            section.stamp_id.as_deref(),
            Some(CREATION_STAMP_ID),
            "the {name} section's id is not the one the replay installs"
        );
    }
    let nostamps = recording.section("nostamps");
    assert_eq!(
        nostamps.stamp_datetime.as_deref(),
        Some("0"),
        "the no-stamps section carries a stamp"
    );
    assert_eq!(
        nostamps.stamp_id.as_deref(),
        Some(""),
        "the no-stamps section carries an id"
    );

    assert_ne!(
        stamps.says, nostamps.says,
        "the region with stamps and the region without are recorded the same, so \
         the recording cannot tell the row's two apart"
    );

    let wall = recording.section("wallclock");
    assert_eq!(
        wall.base_offset,
        Some(-8 * 3600),
        "the pin's zone is not UTC-8 in the standard"
    );
    assert_eq!(
        wall.dst.as_deref(),
        Some("true"),
        "the pin's zone has no daylight"
    );
    let zone = wall.zone.as_deref().expect("the recording names no zone");
    assert!(
        zone == "Pacific Standard Time" || zone == "America/Los_Angeles",
        "the pin's FindPst resolved {zone}, which is neither id it tries"
    );
    assert_eq!(
        wall.live.len(),
        3,
        "the wall-clock section holds {} verdicts, not the pin's three",
        wall.live.len()
    );
    // The recording's own side of the same count, pinned to the same literal as
    // the fixture's: the two are generated from one array, so each has to carry
    // the number on its own or a regeneration that dropped instants moves them
    // together past any floor between them and the docs.
    assert_eq!(
        wall.cases.len(),
        25,
        "the wall-clock section holds {} instants, not the twenty-five the docs name",
        wall.cases.len()
    );

    // Every instant the case list names is one the recording rendered at the
    // same epoch, and every one is 2007 or later — the era the rule Ferroan
    // carries covers, and the era `osGetPSTWallclock` can observe because it
    // reads the present.
    assert_eq!(
        wall.cases.len(),
        recording.wall_epochs.len(),
        "the case list and the recording name a different number of instants"
    );
    for (name, epoch) in &recording.wall_epochs {
        let case = recording.case(name);
        assert_eq!(
            &case.epoch, epoch,
            "the case {name} is recorded at two epochs"
        );
        assert!(
            case.epoch >= CREATION_EARLIEST_EPOCH,
            "the case {name} is at {}, before 2007-01-01, which the rule does not cover",
            case.epoch
        );
    }
    for (name, expr) in &recording.stamp_cases {
        assert!(
            expr.starts_with("osLoadedCreation"),
            "the case {name} is not one of the row's three stamps: {expr}"
        );
    }
}

// ── Every figure the recording carries ───────────────────────────────────────

/// One `status` record's fields, in the order the pin writes them
/// (`SchedulerHarness.StatusOf`): `Found`, `RunState`, `Enabled`,
/// `GeneralEnable`, `LocalDisable`, `queued` and `terminated`. The terminated
/// text carries spaces of its own, so it is split off before the rest is split
/// on the space between fields.
fn status_fields(status: &str) -> Vec<(&str, &str)> {
    let (head, terminated) = status
        .split_once(" terminated=")
        .unwrap_or_else(|| panic!("the status record carries no terminated field: {status}"));
    let mut fields: Vec<(&str, &str)> = head
        .split(' ')
        .map(|word| {
            let (name, value) = word
                .split_once('=')
                .unwrap_or_else(|| panic!("the status field {word} has no ="));
            (name, value)
        })
        .collect();
    fields.push(("terminated", terminated));
    fields
}

/// The whole run record of all seven sections: every field of the `status` line,
/// and the `state`, `on-run-queue` and `queue` lines beside it. `assert_stop`
/// reads two of the status record's seven fields and the stopped sections'
/// `state` is read nowhere, so a figure the C# side recorded and Ferroan never
/// answered to would pass — the review rule's "keep every return value the C#
/// side records". The wall-clock section records no `status` and no
/// `on-run-queue` line, because a run that answers is not stopped and the
/// harness writes those two for a stop alone; that absence is asserted rather
/// than assumed, so a section that grew one cannot slip past unread.
#[test]
fn every_recorded_run_figure_is_compared() {
    let recording = creation_recording();

    let running: Vec<(&str, &str)> = vec![
        ("Found", "True"),
        ("RunState", "Waiting"),
        ("Enabled", "True"),
        ("GeneralEnable", "True"),
        ("LocalDisable", "None"),
        ("queued", "0"),
        ("terminated", "-"),
    ];
    for name in ["stamps", "nostamps"] {
        let section = recording.section(name);
        let status = section
            .status
            .as_deref()
            .unwrap_or_else(|| panic!("the {name} section records no status"));
        assert_eq!(
            status_fields(status),
            running,
            "the {name} section's status record is not what a running script leaves: {status}"
        );
        assert_eq!(
            section.state.as_deref(),
            Some("Waiting"),
            "the {name} section's state is not the pin's"
        );
        assert_eq!(
            section.on_run_queue.as_deref(),
            Some("false"),
            "the {name} section's run-queue line is not the pin's"
        );
        assert_eq!(
            section.queue,
            Some(0),
            "the {name} section left events queued"
        );
    }

    let stopped: Vec<(&str, &str)> = vec![
        ("Found", "True"),
        ("RunState", "Killed"),
        ("Enabled", "False"),
        ("GeneralEnable", "False"),
        ("LocalDisable", "None"),
        ("queued", "0"),
    ];
    for (name, terminated) in [
        ("default", CREATION_SHIPPED_REFUSAL),
        (
            "allow-line",
            "OSSL Permission Error: osLoadedCreationDate disabled in region configuration",
        ),
        ("switch-off-stamps", CREATION_SWITCH_OFF_REFUSAL),
    ] {
        let section = recording.section(name);
        let status = section
            .status
            .as_deref()
            .unwrap_or_else(|| panic!("the {name} section records no status"));
        let mut want = stopped.clone();
        want.push(("terminated", terminated));
        assert_eq!(
            status_fields(status),
            want,
            "the {name} section's status record is not what the gate's stop leaves: {status}"
        );
        assert_eq!(
            section.state.as_deref(),
            Some("Killed"),
            "the {name} section's state is not the pin's"
        );
        assert_eq!(
            section.on_run_queue.as_deref(),
            Some("false"),
            "the {name} section's run-queue line is not the pin's"
        );
        assert_eq!(
            section.queue,
            Some(0),
            "the {name} section left events queued"
        );
    }

    for name in ["wallclock", "switch-off-wallclock"] {
        let wall = recording.section(name);
        assert!(
            wall.status.is_none(),
            "the {name} section records a status: {:?}",
            wall.status
        );
        assert!(
            wall.on_run_queue.is_none(),
            "the {name} section records a run-queue line: {:?}",
            wall.on_run_queue
        );
        assert_eq!(
            wall.state.as_deref(),
            Some("Waiting"),
            "the {name} section's state is not the pin's"
        );
        assert_eq!(wall.queue, Some(0), "the {name} section left events queued");
    }
}

// ── The gate ─────────────────────────────────────────────────────────────────

/// The shipped stance: no `[OSSL]` key, so the gate's own maximum is `VeryLow`
/// and each stamp's `OsslCheck(TlLow, ...)` is refused. The script says
/// "before", its `osLoadedCreationDate()` call stops it, and the stop's shout
/// carries the asset key on DEBUG_CHANNEL with the recorded bytes. This section
/// installs the stamp, so a refusal that came from a missing stamp instead of
/// the gate would say something else and fail.
#[test]
fn the_shipped_stance_refuses_the_creation_stamps() {
    let recording = creation_recording();
    let section = recording.section("default");
    let source = include_str!("../../../../../fixtures/script-oracle/creation-gated.lsl");
    let stop = assert_stop(section, source, CREATION_SHIPPED_REFUSAL);

    let frame = creation_frame(CREATION_SHIPPED_INI);
    install_settings(&frame, CREATION_STAMP_SECONDS, CREATION_STAMP_ID);
    let (outcome, notes) = start_creation(&frame, section.asset_key(), source);
    assert_eq!(
        outcome,
        RegionScriptOutcome::Refused(stop.clone()),
        "the shipped stance did not stop the script with the gate's text"
    );
    assert!(
        matches!(notes.last(), Some(RegionNote::Killed { message }) if message == &stop),
        "the last note is not the pin's stop: {notes:?}"
    );
    assert_says("default", &sink_says(&notes), section);
    assert_eq!(section.queue, Some(0), "the pin's run left events queued");
}

/// The per-function `Allow_` line, both ways, at the gate's own maximum.
/// `Allow_osLoadedCreationID = true` allows that call whatever the threat
/// level, so the script says its id line and goes on;
/// `Allow_osLoadedCreationDate = false` refuses the next with the pin's
/// `disabled in region configuration` text (`OsslGate.cs` 213-215). A binding
/// that ignored the line, read the master switch instead, or read the wrong
/// function's line all fail here, and the id line that ran before the refusal
/// is the proof that `true` beat the threat level.
#[test]
fn the_allow_line_is_read_per_function() {
    let recording = creation_recording();
    let section = recording.section("allow-line");
    let source = include_str!("../../../../../fixtures/script-oracle/creation-allow.lsl");
    let stop = assert_stop(
        section,
        source,
        "OSSL Permission Error: osLoadedCreationDate disabled in region configuration",
    );

    let frame = creation_frame(CREATION_ALLOW_INI);
    install_settings(&frame, CREATION_STAMP_SECONDS, CREATION_STAMP_ID);
    let (outcome, notes) = start_creation(&frame, section.asset_key(), source);
    assert_eq!(
        outcome,
        RegionScriptOutcome::Refused(stop),
        "the `false` line did not stop the script with the gate's text"
    );
    let says = sink_says(&notes);
    assert_says("allow-line", &says, section);
    assert_eq!(
        says.first().map(|say| say.message.clone()),
        Some(format!("id {CREATION_STAMP_ID}").into_bytes()),
        "the allowed call did not say the id's line before the refusal"
    );
    assert_eq!(section.queue, Some(0));
}

// ── The stamps ───────────────────────────────────────────────────────────────

/// A region that carries a stamp and an id. The three answers are the pin's
/// own text: `RegionSettings.LoadedCreationDate` and `.LoadedCreationTime`
/// render `new DateTime(1970, 1, 1) + new TimeSpan(0, 0,
/// LoadedCreationDateTime)` under en-US (`RegionSettings.cs` 432-450) — Unix
/// **seconds**, the unit that constructor takes, and the epoch's own reading,
/// not a local conversion — and `.LoadedCreationID` is the stored string
/// (452-457).
#[test]
fn the_stamps_section_matches_the_phlox_recording() {
    let recording = creation_recording();
    let section = recording.section("stamps");
    let source = include_str!("../../../../../fixtures/script-oracle/creation-stamps.lsl");
    assert_eq!(
        section.script.as_deref(),
        Some(creation_sha256(source.as_bytes()).as_str()),
        "the stamps section is not the recording of creation-stamps.lsl"
    );

    let frame = creation_frame(CREATION_LOW_INI);
    install_settings(&frame, CREATION_STAMP_SECONDS, CREATION_STAMP_ID);
    let (outcome, notes) = start_creation(&frame, section.asset_key(), source);
    // The variant and the drained says, the shape the no-stamps test below
    // already asserts. `ran_state_entry` and `finished` are one drive's
    // readouts of a work-bounded window (Q630a) — a start the scheduler has
    // not finished is driven on by the scheduler loop (`executor.rs`
    // 497-498, `region_start.rs` 257-258) — and `outcome.says` is that same
    // drive's outbox, so neither is a property of the start. The sink is
    // handed every drive's says (`region_start.rs` 252-253) and the drain
    // waits `CREATION_WAIT` for the first note, so what it carries holds
    // whatever the drives did between them.
    assert!(
        matches!(outcome, RegionScriptOutcome::Started { .. }),
        "the stamps section did not start: {outcome:?}"
    );
    assert_says("stamps", &sink_says(&notes), section);
    assert_eq!(section.state.as_deref(), Some("Waiting"));
    assert_eq!(section.queue, Some(0));

    let says = sink_says(&notes);
    assert_eq!(
        says.len(),
        3,
        "the stamps section said {} lines",
        says.len()
    );
    assert_eq!(
        String::from_utf8_lossy(&says[0].message),
        "date Thursday, January 1, 2026",
        "the stamp's long date is not the epoch's own reading"
    );
    assert_long_time(&says[1].message, "time 1:05:09", "PM");
    assert_eq!(
        says[2].message,
        format!("id {CREATION_STAMP_ID}").into_bytes(),
        "the stored id is not the one the section set"
    );
}

/// A region that carries neither: the C# field initializers, which render the
/// epoch's long date and long time and the empty id. This is the row's "one
/// without", and the compare against the `stamps` section's says is what makes
/// the two sections prove what the row names.
#[test]
fn the_nostamps_section_matches_the_phlox_recording() {
    let recording = creation_recording();
    let section = recording.section("nostamps");
    let source = include_str!("../../../../../fixtures/script-oracle/creation-stamps.lsl");
    assert_eq!(
        section.script.as_deref(),
        Some(creation_sha256(source.as_bytes()).as_str()),
        "the no-stamps section is not the recording of creation-stamps.lsl"
    );

    // The fresh model is what the frame opens with, and it is the C# field
    // initializers: `RegionInfoModel`'s own doc names it "a region whose store
    // gave nothing".
    let fresh = crate::region_info::RegionInfoModel::default();
    assert_eq!(fresh.settings.loaded_creation_datetime, 0);
    assert!(fresh.settings.loaded_creation_id.is_empty());

    let frame = creation_frame(CREATION_LOW_INI);
    let (outcome, notes) = start_creation(&frame, section.asset_key(), source);
    assert!(
        matches!(outcome, RegionScriptOutcome::Started { .. }),
        "the no-stamps section did not start: {outcome:?}"
    );
    assert_says("nostamps", &sink_says(&notes), section);
    assert_eq!(section.state.as_deref(), Some("Waiting"));

    let says = sink_says(&notes);
    assert_eq!(
        says.len(),
        3,
        "the no-stamps section said {} lines",
        says.len()
    );
    assert_eq!(
        String::from_utf8_lossy(&says[0].message),
        "date Thursday, January 1, 1970",
        "the no-stamps region's long date is not the epoch's"
    );
    assert_long_time(&says[1].message, "time 12:00:00", "AM");
    assert_eq!(
        says[2].message,
        b"id ".to_vec(),
        "the no-stamps region's id is not the empty string"
    );
}

/// A long time as the pin's culture renders one: the hour, the minutes and
/// the seconds, the designator, and the one character between them. That
/// character is the narrow no-break space the CLDR data .NET 10 renders from
/// (`local_time.rs`'s `DESIGNATOR_SEP`, probed), and it is asserted here as a
/// width rather than written out, so the compare against the recording stays
/// the authority on its bytes.
fn assert_long_time(message: &[u8], prefix: &str, designator: &str) {
    let text = String::from_utf8_lossy(message).into_owned();
    assert!(
        text.starts_with(prefix),
        "the long time does not open with {prefix}: [{text}]"
    );
    assert!(
        text.ends_with(designator),
        "the long time does not end with {designator}: [{text}]"
    );
    assert_eq!(
        text.chars().count(),
        prefix.chars().count() + designator.chars().count() + 1,
        "the long time's designator separator is not one character: [{text}]"
    );
}

/// The four calls at the frame's own handler, through the bridge's request:
/// the three stamps' text and the clock's float on a frame whose gate allows
/// them, and the three stamps' refusal on one whose gate does not, beside the
/// clock's answer on that same frame. This is the wiring the region-start
/// sections reach through a script, read one call at a time, so a handler that
/// answered another function's value fails by name.
#[test]
fn the_frame_answers_the_four_calls_through_the_bridge() {
    let recording = creation_recording();
    let stamps = recording.section("stamps");

    let frame = creation_frame(CREATION_LOW_INI);
    install_settings(&frame, CREATION_STAMP_SECONDS, CREATION_STAMP_ID);

    assert_eq!(
        scene_call_answer(&frame, SCENE_LOADED_CREATION_DATE),
        SceneAnswer::Value(SceneValue::Text(b"Thursday, January 1, 2026".to_vec())),
        "osLoadedCreationDate is not the stamp's long date"
    );
    assert_eq!(
        scene_call_answer(&frame, SCENE_LOADED_CREATION_ID),
        SceneAnswer::Value(SceneValue::Text(CREATION_STAMP_ID.as_bytes().to_vec())),
        "osLoadedCreationID is not the stored id"
    );
    // The time's answer is the recording's own bytes less the script's prefix,
    // which ties the handler to the pin without writing the separator out.
    let recorded = &stamps.says[1].1;
    let prefix = b"time ";
    assert!(
        recorded.starts_with(prefix),
        "the recorded time line does not carry the script's prefix: {recorded:?}"
    );
    assert_eq!(
        scene_call_answer(&frame, SCENE_LOADED_CREATION_TIME),
        SceneAnswer::Value(SceneValue::Text(recorded[prefix.len()..].to_vec())),
        "osLoadedCreationTime is not the pin's long time"
    );
    // The clock source, not merely a number inside the day: the two instants
    // bracket the call and the reading must be the rule at one of them.
    let before = unix_now();
    let live = scene_call_answer(&frame, SCENE_GET_PST_WALLCLOCK);
    let after = unix_now();
    assert_live_reading_is_the_pacific_rule(
        live_float(live, "osGetPSTWallclock"),
        before,
        after,
        "osGetPSTWallclock",
    );

    // The shipped stance: the three stamps are refused and the clock answers.
    let shipped = creation_frame(CREATION_SHIPPED_INI);
    install_settings(&shipped, CREATION_STAMP_SECONDS, CREATION_STAMP_ID);
    for (func, name) in [
        (SCENE_LOADED_CREATION_DATE, "osLoadedCreationDate"),
        (SCENE_LOADED_CREATION_TIME, "osLoadedCreationTime"),
        (SCENE_LOADED_CREATION_ID, "osLoadedCreationID"),
    ] {
        let answer = scene_call_answer(&shipped, func);
        match answer {
            SceneAnswer::Failed(text) => assert!(
                text.contains(name) && text.starts_with("OSSL Permission Error: "),
                "the shipped stance refused {name} with the wrong text: {text}"
            ),
            other => panic!("the shipped stance answered {name} instead of refusing it: {other:?}"),
        }
    }
    assert!(
        matches!(
            scene_call_answer(&shipped, SCENE_GET_PST_WALLCLOCK),
            SceneAnswer::Value(SceneValue::Float(_))
        ),
        "the wall clock was gated at the shipped stance"
    );
}

// ── The wall clock ───────────────────────────────────────────────────────────

/// The row's "at a fixed clock across the daylight change", against the pin's
/// own conversion at every recorded instant. Both 2026 transitions' both
/// sides, the ambiguous fall-back hour's two instants, the day boundary, and
/// 2007 — the first year of the rule — 2025 and 2027, whose transitions are
/// not the eighth of March and the first of November.
///
/// The readings asserted below are the arithmetic's own, written as literals
/// rather than derived from a Ferroan constant, so a rule that moved with the
/// constant could not pass by agreeing with itself.
#[test]
fn the_wallclock_cases_match_the_pins_conversion() {
    let recording = creation_recording();
    let section = recording.section("wallclock");
    assert_eq!(section.cases.len(), recording.wall_epochs.len());

    for case in &section.cases {
        let got = ferroan_scripting::pst_wallclock_at(case.epoch);
        assert_eq!(
            got.to_bits(),
            case.seconds.to_bits(),
            "the case {}: Ferroan answers {}, the pin's zone converted {}",
            case.name,
            got,
            case.seconds
        );
    }

    // The 2026 spring switch: 01:59:59 PST, then 03:00:00 PDT — the hour that
    // does not exist.
    assert_eq!(recording.case("2026-spring-before").seconds, 7_199.0);
    assert_eq!(recording.case("2026-spring-at").seconds, 10_800.0);
    assert_eq!(recording.case("2026-spring-after").seconds, 10_801.0);
    // The 2026 fall switch: 01:59:59 PDT, then 01:00:00 PST — the hour that
    // happens twice, whose two instants read the same.
    assert_eq!(recording.case("2026-fall-before").seconds, 7_199.0);
    assert_eq!(recording.case("2026-fall-at").seconds, 3_600.0);
    assert_eq!(
        recording.case("2026-fall-ambiguous-before").seconds,
        recording.case("2026-fall-ambiguous-after").seconds,
        "the ambiguous hour's two instants do not read the same"
    );
    // The day boundary, and the two offsets' own middays.
    assert_eq!(recording.case("2026-midnight-before").seconds, 86_399.0);
    assert_eq!(recording.case("2026-midnight").seconds, 0.0);
    assert_eq!(recording.case("2026-winter").seconds, 36_000.0);
    assert_eq!(recording.case("2026-summer").seconds, 39_600.0);
    assert_eq!(recording.case("2026-year-before").seconds, 86_399.0);
    // The weekday rule moves: 2007's, 2025's and 2027's switches are not
    // 2026's dates, and each still answers the same local hour.
    assert_eq!(recording.case("2007-spring-at").seconds, 10_800.0);
    assert_eq!(recording.case("2007-fall-at").seconds, 3_600.0);
    assert_eq!(recording.case("2025-spring-at").seconds, 10_800.0);
    assert_eq!(recording.case("2027-spring-at").seconds, 10_800.0);
}

/// A reading of the time of day's own day, in seconds: what the wall clock
/// wraps at, and the span `wallclock_gap` measures round.
const CREATION_DAY: f32 = 86_400.0;

/// The host clock's Unix seconds, truncated the way a timestamp is.
/// `ferroan-scene` does not depend on chrono, so the replay reads the same
/// clock through `SystemTime`, which `frame.rs` already imports and `use
/// super::*` brings here.
fn unix_now() -> i64 {
    let since = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_else(|error| panic!("the host clock is before the epoch: {error}"));
    i64::try_from(since.as_secs())
        .unwrap_or_else(|error| panic!("the host clock's seconds do not fit an i64: {error}"))
}

/// The scene answer's float, or the panic naming what answered something else.
fn live_float(answer: SceneAnswer, what: &str) -> f32 {
    match answer {
        SceneAnswer::Value(SceneValue::Float(seconds)) => seconds,
        other => panic!("{what} did not answer a float: {other:?}"),
    }
}

/// The circular distance between two readings of the time of day, in seconds:
/// the shorter way round the midnight the wall clock wraps at.
fn wallclock_gap(a: f32, b: f32) -> f32 {
    let d = (a - b).abs();
    d.min(CREATION_DAY - d)
}

/// The live reading is the Pacific rule at the host clock, and not the host
/// clock.
///
/// [`ferroan_scripting::pst_wallclock_at`] is pinned bit for bit against the
/// recording's twenty-five cases by `the_wallclock_cases_match_the_pins_conversion`,
/// and those numbers come from the pin's zone database and not from Ferroan's
/// rule, so requiring the production handler's reading to be the rule at an
/// instant this test captured ties the handler's clock source to the pin. "A
/// number inside the day" — all the range assertion proved — is answered by
/// every clock source there is: raw UTC, the host's local time, a bare second
/// count. A `pst_wallclock_now` reading any of them fails here.
///
/// Every instant between the two captures is tried rather than only the ends,
/// because a daylight transition inside the span moves the rule by an hour and
/// a span ending on one would otherwise redden a correct run. The slack is the
/// reading's own sub-second fraction, which `pst_wallclock_at` cannot carry,
/// plus room for an `f32` rounding.
///
/// **What this does not prove.** On a host whose local zone *is* Pacific the
/// zone's conversion and the host's own time of day are the same number, so a
/// `pst_wallclock_now` that read the local clock would answer correctly there
/// and no reading tells the two apart; the pin's own `wallclock-live-not-local`
/// verdict (`tools/script-oracle/Sets/Creation.cs` 446-447) has the same hole.
/// This host's zone is `US/Eastern`, where the two differ by three or four
/// hours and that mutation goes red.
fn assert_live_reading_is_the_pacific_rule(reading: f32, before: i64, after: i64, what: &str) {
    assert!(
        (0.0..CREATION_DAY).contains(&reading),
        "{what} answered {reading}, outside the day"
    );
    let low = before.min(after);
    let high = before.max(after);
    for instant in low..=high {
        if wallclock_gap(reading, ferroan_scripting::pst_wallclock_at(instant)) <= 2.0 {
            return;
        }
    }
    panic!(
        "{what} answered {reading}, which is the Pacific rule at no instant between {low} and {high}: \
         the rule answers {} at the first and {} at the second, and the host's own clock or a bare UTC \
         second count would answer something else",
        ferroan_scripting::pst_wallclock_at(low),
        ferroan_scripting::pst_wallclock_at(high)
    );
}

/// The live half's end-to-end: `osGetPSTWallclock` reaches neither the gate
/// nor a helper that does (`LSLSystemAPI.cs` 14144-14148), so on the very
/// frame configuration that refuses the three stamps in `default` it answers.
/// A binding that gated it, or gated it at the wrong level, is stopped here and
/// says nothing.
///
/// The reading cannot be compared to a recorded number, because it is the host
/// clock's and the recording is the pin's; the pin's three verdicts sit beside
/// it and this test asserts the pin did record all three as true. What the
/// reading *is* compared against is the rule: `assert_live_reading_is_the_pacific_rule`
/// requires it to be `pst_wallclock_at` at an instant captured around the run,
/// and that function is itself pinned bit for bit against the recording's
/// twenty-five cases, so a handler reading the host's own clock or a bare UTC
/// second count fails here and not only in the unit tests.
#[test]
fn the_wallclock_is_ungated_where_the_stamps_are_refused() {
    let recording = creation_recording();
    let section = recording.section("wallclock");
    for (name, verdict) in &section.live {
        assert_eq!(
            verdict, "true",
            "the pin's {name} verdict is not true, so the recording carries no live proof"
        );
    }

    let frame = creation_frame(CREATION_SHIPPED_INI);
    install_settings(&frame, CREATION_STAMP_SECONDS, CREATION_STAMP_ID);
    let source = include_str!("../../../../../fixtures/script-oracle/creation-wall.lsl");
    assert_eq!(
        section.script.as_deref(),
        Some(creation_sha256(source.as_bytes()).as_str()),
        "the wall-clock section is not the recording of creation-wall.lsl"
    );
    // The two instants bracket the whole region start, so the travel the
    // assertion allows is the run's own duration and not a guess at it.
    let before = unix_now();
    let (outcome, notes) = start_creation(&frame, section.asset_key(), source);
    let after = unix_now();
    assert!(
        !notes
            .iter()
            .any(|note| matches!(note, RegionNote::Killed { .. })),
        "the ungated call was stopped: {notes:?}"
    );
    // The variant, as the no-stamps test asserts it: `ran_state_entry` and
    // `finished` are one drive's readouts of a work-bounded window (Q630a),
    // and a start the scheduler has not finished is driven on by the
    // scheduler loop (`executor.rs` 497-498, `region_start.rs` 257-258), so
    // neither says the start happened. The `pst ` line this test compares is
    // read from the drain below rather than from that drive's outbox, which
    // is why the reading is the recording's counterpart and not the drive's.
    assert!(
        matches!(outcome, RegionScriptOutcome::Started { .. }),
        "the wall-clock section did not start: {outcome:?}"
    );
    let says = sink_says(&notes);
    assert_eq!(
        says.len(),
        1,
        "the wall-clock run said {} lines",
        says.len()
    );
    assert_eq!(says[0].channel, 0, "the reading is not on channel 0");
    let text = String::from_utf8_lossy(&says[0].message).into_owned();
    let value: f32 = text
        .strip_prefix("pst ")
        .unwrap_or_else(|| panic!("the wall-clock line is [{text}]"))
        .trim()
        .parse()
        .unwrap_or_else(|error| panic!("the wall-clock reading [{text}] is not a number: {error}"));
    // The reading is the Pacific rule at the host clock, not the host clock:
    // this is the end-to-end half of the clock source's proof, the script's own
    // `pst ` line having come through the bridge and the gate's refusal path.
    assert_live_reading_is_the_pacific_rule(
        value,
        before,
        after,
        "the wall-clock section's pst line",
    );
    assert_eq!(section.state.as_deref(), Some("Waiting"));
    assert_eq!(section.queue, Some(0));
}

/// The review round's stance, the stamps' side: the master switch off
/// (`AllowOSFunctions = false`), the pin's `Check(level, function, …)`
/// testing the switch before the per-function test (`OsslGate.cs`
/// 121-123), so the first stamp call dies with the bare `Check()`'s text —
/// "OSSL Permission Error: All unsafe OSSL funtions disabled", the upstream
/// typo and all (`OsslGate.cs` 115-119) — and the script stops the way the
/// `default` section's does, the shout naming this section's own asset key.
/// The section installs the stamp, as `default` does, so a refusal that came
/// from a region with nothing to answer instead of from the switch would say
/// something else and fail. A binding that skipped the master switch, or ran
/// the per-function test first and threw a different text, is stopped here.
#[test]
fn the_switch_off_stamps_die_with_the_master_switch_text() {
    let recording = creation_recording();
    let section = recording.section("switch-off-stamps");
    let source = include_str!("../../../../../fixtures/script-oracle/creation-gated.lsl");
    let stop = assert_stop(section, source, CREATION_SWITCH_OFF_REFUSAL);

    let frame = creation_frame(CREATION_SWITCH_OFF_INI);
    install_settings(&frame, CREATION_STAMP_SECONDS, CREATION_STAMP_ID);
    let (outcome, notes) = start_creation(&frame, section.asset_key(), source);
    assert_eq!(
        outcome,
        RegionScriptOutcome::Refused(stop.clone()),
        "the switch-off stance did not stop the script with the master switch's text"
    );
    assert!(
        matches!(notes.last(), Some(RegionNote::Killed { message }) if message == &stop),
        "the last note is not the pin's stop: {notes:?}"
    );
    assert_says("switch-off-stamps", &sink_says(&notes), section);
    assert_eq!(section.queue, Some(0), "the pin's run left events queued");
}

/// The review round's stance, the wall clock's side: the same
/// `AllowOSFunctions = false` on which the stamps section above dies, and
/// `osGetPSTWallclock` answers — its body reaches neither the gate nor a
/// helper that does (`LSLSystemAPI.cs` 14144-14148), which the binding
/// marker's `gate=none` keeps the generated arm free of. This is the finding
/// the review round fixed: before it the arm ran the master-switch test and
/// killed the script with the switch's text where the pin answered. The
/// pin's three verdicts sit beside the run and this test asserts the pin
/// recorded all three as true; the reading itself is compared against the
/// rule the way the `wallclock` section's is, `pst_wallclock_at` being
/// pinned bit for bit against the recording's twenty-five cases. The frame
/// runs without installed stamps, as the pin's section runs: the wall clock
/// reads no scene state, and a stamp on the region is not what proves the
/// answer — the rule comparison is.
#[test]
fn the_switch_off_wallclock_answers_where_the_stamps_die() {
    let recording = creation_recording();
    let section = recording.section("switch-off-wallclock");
    for (name, verdict) in &section.live {
        assert_eq!(
            verdict, "true",
            "the pin's {name} verdict is not true, so the recording carries no live proof"
        );
    }
    assert_eq!(
        section.live.len(),
        3,
        "the switch-off wall-clock section holds {} verdicts, not the pin's three",
        section.live.len()
    );

    let frame = creation_frame(CREATION_SWITCH_OFF_INI);
    let source = include_str!("../../../../../fixtures/script-oracle/creation-wall.lsl");
    assert_eq!(
        section.script.as_deref(),
        Some(creation_sha256(source.as_bytes()).as_str()),
        "the switch-off wall-clock section is not the recording of creation-wall.lsl"
    );
    // The two instants bracket the whole region start, so the travel the
    // assertion allows is the run's own duration and not a guess at it.
    let before = unix_now();
    let (outcome, notes) = start_creation(&frame, section.asset_key(), source);
    let after = unix_now();
    assert!(
        !notes
            .iter()
            .any(|note| matches!(note, RegionNote::Killed { .. })),
        "the ungated call was stopped under the switch-off stance: {notes:?}"
    );
    assert!(
        matches!(outcome, RegionScriptOutcome::Started { .. }),
        "the switch-off wall-clock section did not start: {outcome:?}"
    );
    let says = sink_says(&notes);
    assert_eq!(
        says.len(),
        1,
        "the switch-off wall-clock run said {} lines",
        says.len()
    );
    assert_eq!(says[0].channel, 0, "the reading is not on channel 0");
    let text = String::from_utf8_lossy(&says[0].message).into_owned();
    let value: f32 = text
        .strip_prefix("pst ")
        .unwrap_or_else(|| panic!("the wall-clock line is [{text}]"))
        .trim()
        .parse()
        .unwrap_or_else(|error| panic!("the wall-clock reading [{text}] is not a number: {error}"));
    assert_live_reading_is_the_pacific_rule(
        value,
        before,
        after,
        "the switch-off section's pst line",
    );
    assert_eq!(section.state.as_deref(), Some("Waiting"));
    assert_eq!(section.queue, Some(0));
}
