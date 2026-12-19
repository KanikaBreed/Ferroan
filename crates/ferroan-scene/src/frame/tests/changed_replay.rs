// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT

//! Q432d's need-5 worked example against the pin: the frame-to-script changed
//! channel (Q507's changed case). `fixtures/script-oracle/changed.txt`,
//! written by `tools/script-oracle` from a real Phlox engine on the
//! Tranquillity pin, replayed here on the Ferroan frame through the
//! region-start path — the entry the production region start runs and the
//! entry the bridge's part owner serves (D39: the frame owns the scene state,
//! and the script thread blocks for the answer while this frame thread
//! answers its own request loop).
//!
//! The section is one script with a `changed()` handler that says its entry
//! and writes its own scale with `llSetScale` inside `state_entry`. The pin's
//! order falls out of its scheduler's start-up posting
//! (`PhloxExecutionScheduler.cs`): `state_entry` is posted first (408), then
//! the arrival change the start brings — `ArrivalChange` answers
//! CHANGED_REGION_START (1024) for StateSource.RegionStart, posted only when
//! the state carries `changed()` (563-583) — and the script's `llSetScale`
//! runs inside `state_entry`, before the arrival change is delivered: the
//! part's Scale setter fires `TriggerScriptChangedEvent(Changed.SCALE)`
//! (`SceneObjectPart.cs` 1273, the enum's SCALE = 8 at 48-66), Phlox posts it
//! to the part's scripts (`PhloxEngine.cs` 1216-1224), and the post lands
//! behind the arrival change. The recorded says are the entry, `changed
//! 1024`, then `changed 8` — the start's own mask before the write's, the
//! order the frame's drive keeps (the start's changed rides the session and
//! runs before any posted head), and the recording carries the scale the
//! write left so a handler that posted a change over a write that landed
//! nowhere fails too.
//!
//! `changed.lsl` is the script the recording is of and the recording's
//! `script` line ties the two to the said lines; `changed.sha256` covers the
//! recording. The control half of need 5 (Q475's viewer-to-script control
//! events) is proven at the thread level (`ferroan-scripting`'s
//! `event_channel.rs`), not here: the viewer-to-frame wiring is Q475's own
//! row.

use super::*;
use ferroan_scripting::RegionNote;

/// The pin the recording is of (REFERENCES.md, `OpenSim-Tranquillity`).
const CHANGED_PIN: &str = "7dbaf74dd6d4c520d31875b7e37a31fade29323a";

/// The recorded part and item ids of the replay, Q432d's block's own.
const CHANGED_ROOT_UUID: u128 = 0x432d_0031;
const CHANGED_ITEM: u128 = 0x432d_0032;

/// The part's scale before the run and the scale the write leaves, as the
/// oracle sets them (`Changed.cs`: the part starts at <1, 2, 0.5> and the
/// script writes <9, 8, 7>). The recording carries the after; the compare
/// fails if the two drift.
const CHANGED_INIT_SCALE: [f32; 3] = [1.0, 2.0, 0.5];
const CHANGED_WRITTEN_SCALE: [f32; 3] = [9.0, 8.0, 7.0];

/// The recording: its three said lines in the pin's order, the scale the
/// write left, and the queue the run settled on.
struct ChangedRecording {
    script: &'static str,
    says: Vec<Vec<u8>>,
    scale_after: [f32; 3],
}

/// The recording and its script, every tie checked: the digest over the
/// recording, the pin, the engine, the script hash, and the shape — one
/// section, three says on channel 0 in the order the pin ran them, the
/// scale-after line, and an empty queue.
fn changed_recording() -> ChangedRecording {
    let text = include_str!("../../../../../fixtures/script-oracle/changed.txt");
    let digest = include_str!("../../../../../fixtures/script-oracle/changed.sha256");
    assert_eq!(
        changed_sha256(text.as_bytes()),
        digest.trim(),
        "the digest does not cover the recording"
    );
    let script = include_str!("../../../../../fixtures/script-oracle/changed.lsl");
    let script_hash = changed_sha256(script.as_bytes());

    let mut says: Vec<Vec<u8>> = Vec::new();
    let mut sections = 0;
    let mut scale_after: Option<[f32; 3]> = None;
    let mut queue: Option<usize> = None;
    for line in text.lines() {
        let mut words = line.split(' ');
        match words.next() {
            Some("pin") => {
                assert_eq!(
                    words.next(),
                    Some(CHANGED_PIN),
                    "changed.txt is not the recording at the pin"
                );
                assert!(words.next().is_none(), "a pin line has extra words");
            }
            Some("section") => {
                let name = words
                    .next()
                    .unwrap_or_else(|| panic!("a section line has no name"));
                assert_eq!(
                    name, "scale-write",
                    "changed.txt's section is not the scale write"
                );
                assert!(words.next().is_none(), "a section line has extra words");
                sections += 1;
            }
            Some("engine") => {
                assert_eq!(
                    words.next(),
                    Some("InWorldz.Phlox"),
                    "changed.txt was not recorded on the pinned Phlox engine"
                );
                assert!(words.next().is_none(), "an engine line has extra words");
            }
            Some("script") => {
                let hash = words
                    .next()
                    .unwrap_or_else(|| panic!("a script line has no hash"));
                assert_eq!(
                    hash, script_hash,
                    "changed.txt is not the recording of changed.lsl"
                );
                assert!(words.next().is_none(), "a script line has extra words");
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
                says.push(bytes);
            }
            Some("scale") => {
                let when = words.next().expect("a scale line has no before or after");
                assert_eq!(when, "after", "the scale is recorded once, after");
                let mut scale = [0f32; 3];
                for (index, slot) in scale.iter_mut().enumerate() {
                    let word = words
                        .next()
                        .unwrap_or_else(|| panic!("a scale line has no value {index}"));
                    *slot = word.parse().unwrap_or_else(|error| {
                        panic!("a scale value is not a number: {word}: {error}")
                    });
                }
                assert!(words.next().is_none(), "a scale line has extra words");
                scale_after = Some(scale);
            }
            Some("queue") => {
                let count: usize = words
                    .next()
                    .expect("a queue line has no count")
                    .parse()
                    .expect("the queue count is a number");
                assert!(words.next().is_none(), "a queue line has extra words");
                queue = Some(count);
            }
            _ => panic!("unknown line in changed.txt: {line}"),
        }
    }

    assert_eq!(sections, 1, "changed.txt holds {} sections", sections);
    assert_eq!(
        says.len(),
        3,
        "changed.txt recorded {} says, not the entry and the two changes",
        says.len()
    );
    let want_scale = scale_after.expect("changed.txt records the scale the write left");
    assert_eq!(queue, Some(0), "changed.txt's run left events in the queue");
    ChangedRecording {
        script,
        says,
        scale_after: want_scale,
    }
}

/// One stored part for the replay: a blank part with the given uuid and
/// scale, holding one running LSL item when it names one.
fn changed_part(uuid: Uuid, scale: [f32; 3], item: Option<u128>) -> ObjectPart {
    let mut part = crate::xml::blank_part();
    part.uuid = uuid;
    part.shape.scale = scale;
    if let Some(item) = item {
        let mut row = crate::xml::blank_item(1);
        row.item_id = Uuid::from_u128(item);
        row.inv_type = INV_TYPE_LSL;
        row.running = true;
        part.items.push(row);
    }
    part
}

/// A frame holding one group with the given parts.
fn changed_frame(parts: Vec<ObjectPart>) -> TerrainFrame {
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

/// Every note the sink has already handed over: a synchronous drive leaves
/// its notes in the channel before its reply (the scale replay's harness
/// reads them the same way), so a drain after one is complete.
fn drain_ready_notes(rx: &mpsc::Receiver<RegionNote>) -> Vec<HostSay> {
    let mut says = Vec::new();
    while let Ok(note) = rx.try_recv() {
        match note {
            RegionNote::Says(batch) => says.extend(batch),
            RegionNote::Ran(_) => {}
            other => panic!("the sink got {other:?}"),
        }
    }
    says
}

/// The replay's read of the part's scale, through the frame: the stored
/// scene's own read, on the frame thread, after the run's write landed.
fn read_scale(frame: &TerrainFrame, uuid: Uuid) -> [f32; 3] {
    let local = frame
        .objects
        .local_id_of_uuid(uuid)
        .unwrap_or_else(|| panic!("no live part carries {uuid}"));
    frame
        .part_scale(local)
        .unwrap()
        .blocking_wait()
        .unwrap()
        .unwrap_or_else(|| panic!("the part {uuid} is not live"))
}

/// The one section: the script's entry, the start's own changed mask, and
/// the write's changed mask, in the pin's order, beside the scale the write
/// left. The start carries the entry and the arrival change; the write's
/// change is delivered by the same drive or the pump after it, and the
/// compare takes the session's whole say stream so a change delivered late
/// still lands in order. A handler that pushed the start's mask for the
/// write says 1024 twice, and one that dropped the write's says one line
/// short.
#[test]
fn the_scale_write_section_matches_the_phlox_recording() {
    let recording = changed_recording();
    let root = Uuid::from_u128(CHANGED_ROOT_UUID);
    let frame = changed_frame(vec![changed_part(
        root,
        CHANGED_INIT_SCALE,
        Some(CHANGED_ITEM),
    )]);

    let item = RegionScriptItem {
        item_id: Uuid::from_u128(CHANGED_ITEM),
        part_id: root,
        asset_id: Uuid::nil(),
    };
    let (tx, rx) = mpsc::channel();
    let sink: RegionSink = Box::new(move |note| {
        let _ = tx.send(note);
    });
    let outcome = frame
        .start_region_script(
            item,
            recording.script.as_bytes(),
            true,
            sink,
            shipped_layout(),
        )
        .unwrap()
        .blocking_wait()
        .unwrap();
    // The first drive's own readout, bound and not asserted here: the eight
    // slices of work the drive budgets (Q630a) can leave it parked, so
    // `ran_state_entry` is false for a run that did happen. The run is
    // judged on the whole say stream below, which every drive hands to the
    // sink — the accommodation `start_ta_script` and `start_li_script` make
    // for the same budget.
    let ran_state_entry = match outcome {
        RegionScriptOutcome::Started {
            ran_state_entry, ..
        } => ran_state_entry,
        other => panic!("the section did not start: {other:?}"),
    };

    // The session's whole say stream: what the start handed over, then the
    // pump for any change the start left queued, so the compare does not rest
    // on which drive delivered the write's change.
    let thread = frame
        .script_thread_handle()
        .unwrap()
        .blocking_wait()
        .unwrap()
        .expect("the frame's worker started no script thread");
    let mut all = drain_ready_notes(&rx);
    let report = thread.set_region_clock(None).unwrap();
    assert!(
        !report.capped,
        "the drain hit a cap after {} passes and {} drives",
        report.passes, report.drives
    );
    all.extend(drain_ready_notes(&rx));

    assert!(
        ran_state_entry || !all.is_empty(),
        "state_entry did not run: the first drive left it unrun and the run said nothing"
    );
    assert_eq!(
        all.len(),
        recording.says.len(),
        "the section said {} lines, the pin recorded {}",
        all.len(),
        recording.says.len()
    );
    let names = ["entry", "start's own changed mask", "write's changed mask"];
    for ((name, say), want) in names.iter().zip(&all).zip(&recording.says) {
        assert_eq!(say.channel, 0, "the {name} did not say on channel 0");
        assert_eq!(
            &say.message,
            want,
            "the {name}: Ferroan says {:?}, the pin recorded {:?}",
            String::from_utf8_lossy(&say.message),
            String::from_utf8_lossy(want)
        );
    }

    // The write the change rode: the part's scale after the run, through the
    // frame, against the recording's own after.
    let after = read_scale(&frame, root);
    assert!(
        same_scale(after, recording.scale_after),
        "the part's scale after the run is {}, the recording's is {}",
        scale_v_text(after),
        scale_v_text(recording.scale_after)
    );
    assert!(
        same_scale(after, CHANGED_WRITTEN_SCALE),
        "the write did not land on the part"
    );
}

/// Bit equality of two scales, every NaN equal to every NaN: the recording's
/// text cannot tell one NaN from another.
fn same_scale(got: [f32; 3], want: [f32; 3]) -> bool {
    got.into_iter().zip(want).all(|(g, w)| same_float(g, w))
}

fn same_float(left: f32, right: f32) -> bool {
    (left.is_nan() && right.is_nan()) || left.to_bits() == right.to_bits()
}

/// A scale as the recording's V text names it, for a failure message.
fn scale_v_text(scale: [f32; 3]) -> String {
    format!("<{}, {}, {}>", scale[0], scale[1], scale[2])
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

fn changed_sha256(bytes: &[u8]) -> String {
    use sha2::{Digest, Sha256};
    Sha256::digest(bytes)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}
