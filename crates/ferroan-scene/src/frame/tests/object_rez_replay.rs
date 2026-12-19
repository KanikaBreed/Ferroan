// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT

//! Q450c's `object_rez` delivery against the pin:
//! `fixtures/script-oracle/object-rez.txt`, written by `tools/script-oracle`
//! from a real Phlox engine on the Tranquillity pin, replayed here on the
//! Ferroan frame through the door the region's own rez placement uses —
//! [`TerrainFrame::post_object_rez`], which resolves the named prim and hands
//! it to `Scene::offer_object_rez`, the walk that posts the rezzed
//! root's key to every LSL item of that prim.
//!
//! That walk is the pin's, twice over. `PostObjectRez` posts the key to the
//! calling prim's local id (`LSLSystemAPI.cs` 6418-6423 at Pin10
//! `7dbaf74dd6`, the post at 6420, the call that rezzes the group and posts at
//! 6439-6445), and `PhloxEngine.PostObjectEvent` defers it to that prim's lane,
//! whose `DrainPrimLane` clones the prim's task inventory and hands the one
//! event to every item whose type is `AssetType.LSLText` or `10`
//! (`PhloxEngine.cs` 1968-2059, the walk at 2036-2044, the check at 2042). The
//! pin's doc states the reach in words: the event fires "in every running
//! script that has an object_rez handler, and also in the prim of the script
//! that called llRezObject or llRezAtRoot, but not in other linked prims"
//! (6413-6416). `PostObjectRez`'s second half, `OfferToOtherEngines`
//! (3101-3127), has no counterpart here: it offers the prim's script items to
//! the region's *other* script engines and returns without listing anything
//! when there are none (3107, over its doc at 3099), and a Ferroan region is
//! that Phlox-only region — it starts no YEngine script (D125).
//!
//! The recording posts through the engine's own door rather than through a rez:
//! `PostObjectEvent` with the pin's `EventParams("object_rez", new object[]
//! { rootKey }, new DetectParams[0])` (6420). That is what lets the key be a
//! pinned one. A recording taken through `llRezObject` could only hold that the
//! handler's key is not nil, because the rezzed root's ids are reset on the way
//! in — Q450d's `script-rez` set is where that limit lands. Here each handler
//! says `"a rez " + (string)id`, so the said line carries the posted key's text
//! and a post that carried the bytes in another order, or none, answers a
//! different line.
//!
//! Five sections, each its own harness over the pin's `Chat` config, each its
//! own scene and its own pinned key space:
//!
//! - `posting`: the one script of the prim with the handler takes the post, and
//!   its say carries the posted key's text — the payload in one line.
//! - `no-handler`: the post reaches a script whose state has no `object_rez`
//!   and the delivery drops it, as the pin's `FindEventHandler` null does
//!   (`PhloxExecutionScheduler.cs` 1811-1813). Ferroan's counterpart is the
//!   drive's [`HeadOutcome::Dropped`] and a trace with no line for it, since
//!   the pin's trace never runs a dropped event.
//! - `two-scripts`: every script of the prim takes it, the two handlers each
//!   saying its own marker beside the same key and the plain script's post
//!   dropping — the inventory's order is the order the says arrive in.
//! - `other-prim`: a prim the post did not name takes nothing. The lane is the
//!   prim's, which is the "not in other linked prims" half read against two
//!   separate groups.
//! - `sibling`: the same inside one linkset — the root's script takes the post
//!   and the child's takes nothing.
//!
//! The replay's frames hold stored groups, the layer `with_objects` admits, and
//! start every script through the frame's own rez door,
//! [`TerrainFrame::start_rez_script`] (Q450b). The recording starts its scripts
//! through the pin's singular `CreateScriptInstance` door with `postOnRez` false
//! (`SceneObjectPartInventory.cs` 649-657; the arguments are the ones
//! `SceneGraph.DuplicateObject` passes a duplicated group's plural door,
//! `SceneGraph.cs` 2266, and the state source `NewRez` 1 is at
//! `IScriptInstance.cs` 37-46), so the recording's load raises `state_entry` and
//! nothing else and an `ON_REZ` line in it would be Q450b's and not this row's.
//! The frame's door carries no such knob — its load carries `PostOnRez` — so the
//! replay's drive posts one the state has no handler for and the delivery drops
//! it, where the pin never posted it. The two read the same on every line this
//! replay compares: a drop leaves no trace entry and says nothing, so the trace
//! and the says match the recording line for line, and `replay_section` asserts
//! that the trace carries no `ON_REZ` rather than sweeping the difference.
//!
//! The last three tests leave the recording. One posts to a part the scene does
//! not hold, which the pin's `PostObjectEvent` answers false for
//! (`PhloxEngine.cs` 1970-1971). One posts through a region with no script
//! thread open, the state the pin's gone engine puts it in: `PostScriptEvent`
//! answers false for a gone scheduler (1779) and the lane ignores the answer
//! (2043), so the walk makes no post and answers 0 rather than the prim's item
//! count. The third is the row's end to end: a script's
//! `llRezObject` through [`TerrainFrame::script_rez`], the object asset the
//! pin's own oracle recorded back from the region's worker, and the placement's
//! post to the calling prim. There the key cannot be pinned — `ResetIDs`
//! randomises the rezzed root — so what it proves is the other half: the key
//! the call returns and the key the calling prim's scripts hear are one key,
//! and a neighbour prim's script, which has the handler, hears nothing.

use super::*;
use ferroan_scripting::{HeadOutcome, RegionDelay, RegionNote, RegionStart};

/// The pin the recording is of (REFERENCES.md, `OpenSim-Tranquillity`).
const OBJREZ_PIN: &str = "7dbaf74dd6d4c520d31875b7e37a31fade29323a";

/// The quiet window that proves a section's sink carries no more lines, the
/// same one `link_replay` holds open after a posted event. A section whose
/// drive is slower than the window fails on a missing line rather than hanging.
const OBJREZ_QUIET: Duration = Duration::from_millis(1500);

/// The bound on waiting for the frame thread to admit a script-rez call into
/// the worker's queue. The admission is the frame's to schedule and not the
/// test's to race, so the test waits; the bound is long enough for a loaded
/// machine and short enough that a call the frame never admits fails the test
/// instead of hanging it.
const OBJREZ_ADMIT: Duration = Duration::from_secs(10);

// ── The recording ────────────────────────────────────────────────────────────

/// One script of a recorded section: the tag the recording names it by, its
/// two pinned keys, the prim it is held by and the hash of its source.
struct Cast {
    tag: String,
    asset: Uuid,
    item: Uuid,
    prim: Uuid,
    script: String,
}

impl Cast {
    /// The source the recording hashed: the input file this tag names.
    fn source(&self) -> &'static str {
        objrez_source(&self.tag)
    }

    /// Whether the recorded hash covers that source.
    fn source_matches(&self) -> bool {
        objrez_sha256(self.source().as_bytes()) == self.script
    }
}

/// Whether the source a tag names declares an `object_rez` handler. The test is
/// the source's own text and not a table of tag names, so a section that renamed
/// its scripts still answers; the bare input says "no object_rez handler" in a
/// comment and carries no declaration, which is why this looks for the
/// declaration and not for the name.
fn has_handler_source(cast: &Cast) -> bool {
    cast.source().contains("object_rez(key id)")
}

/// One recorded section: the scripts it started, the post it made and every
/// line the pin's tap, the harness's say log and the run state read back.
struct Section {
    name: String,
    engine: Option<String>,
    /// The section's scripts, in the order the oracle started them — the order
    /// the prim's inventory holds them in, and the order the pin's lane walk
    /// hands the post to.
    casts: Vec<Cast>,
    /// The prim tag the post went to, and the rezzed root's key.
    post: (String, Uuid),
    /// The tap's completion lines, in order: the script's tag, the event and
    /// whether its handler ran.
    events: Vec<(String, String, bool)>,
    /// Each delivery's detect array, as the recording holds it: the count, or
    /// `null` where the post carried no array at all.
    detects: Vec<(String, String)>,
    /// Each handler's one argument, as the recording holds it.
    args: Vec<(String, String)>,
    /// Every channel-0 line the section said, in the order the scripts said
    /// them: the harness's own log, not one per script.
    says: Vec<(i32, Vec<u8>)>,
    states: Vec<(String, String)>,
    queues: Vec<(String, usize)>,
}

impl Section {
    /// The prim the post named.
    fn posted_prim(&self) -> Uuid {
        self.prim_of(&self.post.0)
    }

    /// The prim a tag names.
    fn prim_of(&self, tag: &str) -> Uuid {
        self.cast(tag).prim
    }

    /// One script by its tag.
    fn cast(&self, tag: &str) -> &Cast {
        self.casts
            .iter()
            .find(|cast| cast.tag == tag)
            .unwrap_or_else(|| panic!("the {} section records no {tag} script", self.name))
    }

    /// The scripts the post names: every script of the posted-to prim.
    fn posted_casts(&self) -> Vec<&Cast> {
        self.casts
            .iter()
            .filter(|cast| cast.prim == self.posted_prim())
            .collect()
    }

    /// The scripts whose state has an `object_rez` handler: the ones the
    /// recording holds an `OBJECT_REZ ran` line for.
    fn handlers(&self) -> Vec<&Cast> {
        self.casts
            .iter()
            .filter(|cast| {
                self.events
                    .iter()
                    .any(|(tag, what, ran)| tag == &cast.tag && what == "OBJECT_REZ" && *ran)
            })
            .collect()
    }

    /// This tag's recorded run state.
    fn state_of(&self, tag: &str) -> Option<&str> {
        self.states
            .iter()
            .find(|(other, _)| other == tag)
            .map(|(_, state)| state.as_str())
    }

    /// This tag's recorded queue depth.
    fn queue_of(&self, tag: &str) -> Option<usize> {
        self.queues
            .iter()
            .find(|(other, _)| other == tag)
            .map(|(_, count)| *count)
    }
}

/// The recording, its digest and its three input files, every tie checked: the
/// digest over the recording's bytes and the pin the recording is of.
fn objrez_recording() -> Vec<Section> {
    let text = include_str!("../../../../../fixtures/script-oracle/object-rez.txt");
    let digest = include_str!("../../../../../fixtures/script-oracle/object-rez.sha256");
    assert_eq!(
        objrez_sha256(text.as_bytes()),
        digest.trim(),
        "the digest does not cover the recording"
    );

    let mut sections: Vec<Section> = Vec::new();
    for line in text.lines() {
        let (key, rest) = line
            .split_once(' ')
            .unwrap_or_else(|| panic!("an object-rez.txt line has no key: {line}"));
        match key {
            "pin" => assert_eq!(rest, OBJREZ_PIN, "object-rez.txt is not at the pin"),
            "section" => sections.push(Section {
                name: rest.to_owned(),
                engine: None,
                casts: Vec::new(),
                post: (String::new(), Uuid::nil()),
                events: Vec::new(),
                detects: Vec::new(),
                args: Vec::new(),
                says: Vec::new(),
                states: Vec::new(),
                queues: Vec::new(),
            }),
            "engine" => {
                assert_eq!(
                    rest, "InWorldz.Phlox",
                    "object-rez.txt was not recorded on the pinned Phlox engine"
                );
                current(&mut sections).engine = Some(rest.to_owned());
            }
            "script" | "asset" | "item" | "prim" => {
                let (tag, value) = two_words(key, rest, line);
                let cast = cast_of(&mut sections, tag);
                match key {
                    "script" => cast.script = value.to_owned(),
                    "asset" => cast.asset = objrez_uuid(value, line),
                    "item" => cast.item = objrez_uuid(value, line),
                    _ => cast.prim = objrez_uuid(value, line),
                }
            }
            "post" => {
                let (tag, value) = two_words(key, rest, line);
                let section = current(&mut sections);
                // The tag must be one the section already recorded, or the post
                // names a prim no script of this section is held by.
                assert!(
                    section.casts.iter().any(|cast| cast.tag == tag),
                    "the {} section posts to a tag it records no script for: {line}",
                    section.name
                );
                section.post = (tag.to_owned(), objrez_uuid(value, line));
            }
            "event" => {
                let (tag, what, verdict) = three_words(key, rest, line);
                let ran = match verdict {
                    "ran" => true,
                    "dropped" => false,
                    other => panic!("an event line's verdict is neither ran nor dropped: {other}"),
                };
                current(&mut sections)
                    .events
                    .push((tag.to_owned(), what.to_owned(), ran));
            }
            "detect" | "args" => {
                let (tag, event, value) = three_words(key, rest, line);
                assert_eq!(
                    event, "OBJECT_REZ",
                    "a {key} line is not for the event this row is about: {line}"
                );
                let list = if key == "detect" {
                    &mut current(&mut sections).detects
                } else {
                    &mut current(&mut sections).args
                };
                list.push((tag.to_owned(), value.to_owned()));
            }
            "said" => {
                let (channel, hex) = two_words(key, rest, line);
                let channel: i32 = channel
                    .parse()
                    .unwrap_or_else(|error| panic!("the said channel is not a number: {error}"));
                current(&mut sections).says.push((channel, objrez_hex(hex)));
            }
            "state" => {
                let (tag, value) = two_words(key, rest, line);
                current(&mut sections)
                    .states
                    .push((tag.to_owned(), value.to_owned()));
            }
            "queue" => {
                let (tag, value) = two_words(key, rest, line);
                let count: usize = value
                    .parse()
                    .unwrap_or_else(|error| panic!("the queue count is not a number: {error}"));
                current(&mut sections).queues.push((tag.to_owned(), count));
            }
            other => panic!("object-rez.txt holds an unrecognised {other} line: {line}"),
        }
    }
    sections
}

/// The section the lines after a `section` line belong to.
fn current(sections: &mut [Section]) -> &mut Section {
    sections
        .last_mut()
        .expect("an object-rez.txt line before any section")
}

/// A `<tag> <value>` line's two halves, borrowed from the line they came off.
fn two_words<'a>(key: &'a str, rest: &'a str, line: &'a str) -> (&'a str, &'a str) {
    let (tag, value) = rest
        .split_once(' ')
        .unwrap_or_else(|| panic!("a {key} line has no value: {line}"));
    assert!(!value.contains(' '), "a {key} line has extra words: {line}");
    (tag, value)
}

/// A `<tag> <event> <value>` line's three parts.
fn three_words<'a>(key: &'a str, rest: &'a str, line: &'a str) -> (&'a str, &'a str, &'a str) {
    let (tag, event, value) = rest
        .split_once(' ')
        .and_then(|(tag, tail)| {
            tail.split_once(' ')
                .map(|(event, value)| (tag, event, value))
        })
        .unwrap_or_else(|| panic!("a {key} line has no value: {line}"));
    assert!(!value.contains(' '), "a {key} line has extra words: {line}");
    (tag, event, value)
}

/// The script a tag names, pushed onto the section when it is first seen. The
/// recording writes `script`, `asset`, `item` and `prim` for one script in four
/// lines, and the first of them is what pushes the row.
fn cast_of<'a>(sections: &'a mut [Section], tag: &str) -> &'a mut Cast {
    let section = sections
        .last_mut()
        .expect("an object-rez.txt script line before any section");
    if !section.casts.iter().any(|cast| cast.tag == tag) {
        section.casts.push(Cast {
            tag: tag.to_owned(),
            asset: Uuid::nil(),
            item: Uuid::nil(),
            prim: Uuid::nil(),
            script: String::new(),
        });
    }
    section
        .casts
        .iter_mut()
        .find(|cast| cast.tag == tag)
        .expect("the cast was just pushed")
}

/// The source of one tag: the input file the set writes, which the recording
/// hashes and this replay runs.
fn objrez_source(tag: &str) -> &'static str {
    match tag {
        "first" => include_str!("../../../../../fixtures/script-oracle/object-rez-first.lsl"),
        "second" => include_str!("../../../../../fixtures/script-oracle/object-rez-second.lsl"),
        "bare" => include_str!("../../../../../fixtures/script-oracle/object-rez-bare.lsl"),
        other => panic!("the replay knows no source for {other}"),
    }
}

fn objrez_uuid(text: &str, line: &str) -> Uuid {
    Uuid::parse_str(text)
        .unwrap_or_else(|error| panic!("{line}: the recorded key is not a uuid: {error}"))
}

fn objrez_hex(text: &str) -> Vec<u8> {
    assert!(
        text.len().is_multiple_of(2),
        "the hex in the recording has a half byte"
    );
    (0..text.len() / 2)
        .map(|i| u8::from_str_radix(&text[2 * i..2 * i + 2], 16).expect("the hex is hex"))
        .collect()
}

fn objrez_sha256(bytes: &[u8]) -> String {
    use sha2::{Digest, Sha256};
    Sha256::digest(bytes)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

// ── The frame the replay drives ──────────────────────────────────────────────

/// One stored part of a section: a blank part at the recording's uuid and link
/// number, holding the section's LSL items for that prim in the recording's
/// order. A stored script row carries both type columns — the pin's own rigs
/// write `Type = (int)AssetType.LSLText, InvType = (int)InventoryType.LSL`
/// (`JoltTestCommands.cs` 1418 at Pin10) — and the walk's filter reads the
/// asset-type column the pin's `DrainPrimLane` reads (`PhloxEngine.cs` 2042).
fn objrez_part(prim: Uuid, link_num: i32, held: &[&Cast]) -> ObjectPart {
    let mut part = crate::xml::blank_part();
    part.uuid = prim;
    part.link_num = link_num;
    for cast in held {
        let mut row = crate::xml::blank_item(1);
        row.item_id = cast.item;
        row.asset_id = cast.asset;
        row.inv_type = INV_TYPE_LSL;
        row.asset_type = ASSET_TYPE_LSL_TEXT;
        row.running = true;
        part.items.push(row);
    }
    part
}

/// The section's groups. The recording names a prim per script and does not say
/// which prims share a linkset, so the replay declares the two shapes it
/// recorded: `sibling`'s two prims are the one linkset the oracle linked
/// (`root.ParentGroup.LinkToGroup(child.ParentGroup)`, the child taking link
/// 2), with the posted-to prim as its root, and every other section's prims are
/// separate groups of one part each.
fn objrez_groups(section: &Section) -> Vec<ObjectGroup> {
    let mut prims: Vec<Uuid> = Vec::new();
    for cast in &section.casts {
        if !prims.contains(&cast.prim) {
            prims.push(cast.prim);
        }
    }
    let root = section.posted_prim();
    let groups: Vec<Vec<Uuid>> = if section.name == "sibling" {
        let mut one = vec![root];
        one.extend(prims.iter().copied().filter(|prim| *prim != root));
        vec![one]
    } else {
        // One group per prim, which is what the oracle built: every section but
        // `sibling` adds its parts as separate objects, and a prim holding
        // several scripts is one group of one part carrying several LSL items.
        // `two-scripts` is exactly that — three scripts on the one prim the post
        // names — so the group's part count and the section's script count are
        // different numbers here and the replay reads the items off the part.
        prims.into_iter().map(|prim| vec![prim]).collect()
    };
    groups
        .into_iter()
        .map(|members| ObjectGroup {
            from_item_id: Uuid::nil(),
            rez_parameter: None,
            parts: members
                .into_iter()
                .enumerate()
                .map(|(index, prim)| {
                    let held: Vec<&Cast> = section
                        .casts
                        .iter()
                        .filter(|cast| cast.prim == prim)
                        .collect();
                    objrez_part(prim, (index + 1) as i32, &held)
                })
                .collect(),
        })
        .collect()
}

fn objrez_frame(section: &Section) -> TerrainFrame {
    TerrainFrame::with_objects(None, Arc::new(objrez_groups(section)), None)
        .expect("the frame opens")
}

/// What one section's drive produced: the number of posts the walk offered, the
/// notes the shared sink carried and the script thread's own read of the
/// sessions.
struct Driven {
    offered: usize,
    notes: Vec<RegionNote>,
    thread: Arc<ScriptThread>,
}

/// Drive one recorded section: every script started through the frame's rez
/// door on one shared sink, so their notes arrive in the order the drives ran
/// them, then the post through the frame's own door.
fn drive_section(section: &Section) -> Driven {
    let frame = objrez_frame(section);
    let (tx, rx) = mpsc::channel::<RegionNote>();
    for cast in &section.casts {
        assert!(
            cast.source_matches(),
            "the {} section's {} source is not the recording's hash",
            section.name,
            cast.tag
        );
        let sink: RegionSink = Box::new({
            let tx = tx.clone();
            move |note| {
                let _ = tx.send(note);
            }
        });
        let outcome = frame
            .start_rez_script(
                RegionScriptItem {
                    item_id: cast.item,
                    part_id: cast.prim,
                    asset_id: cast.asset,
                },
                cast.source().as_bytes(),
                true,
                sink,
                shipped_layout(),
                0,
            )
            .expect("the frame is running")
            .blocking_wait()
            .expect("the frame answered");
        match &outcome {
            RegionScriptOutcome::Started {
                ran_state_entry,
                finished,
                ..
            } => {
                assert!(
                    *ran_state_entry,
                    "the {} section's {} script ran no state_entry",
                    section.name, cast.tag
                );
                assert!(
                    *finished,
                    "the {} section's {} script did not finish its start",
                    section.name, cast.tag
                );
            }
            other => panic!(
                "the {} section's {} script did not start: {other:?}",
                section.name, cast.tag
            ),
        }
    }

    let offered = frame
        .post_object_rez(section.posted_prim(), section.post.1)
        .expect("the frame is running")
        .blocking_wait()
        .expect("the frame answered");

    let thread = script_thread(&frame);
    Driven {
        offered,
        notes: objrez_drain(&rx),
        thread,
    }
}

/// The frame's script thread, as the replay reads the sessions from it.
fn script_thread(frame: &TerrainFrame) -> Arc<ScriptThread> {
    frame
        .script_thread_handle()
        .expect("the frame's worker")
        .blocking_wait()
        .expect("the worker handle")
        .expect("the frame's worker started no script thread")
}

/// Every note a sink has, up to the quiet window that proves none more comes.
fn objrez_drain(rx: &mpsc::Receiver<RegionNote>) -> Vec<RegionNote> {
    let mut notes = Vec::new();
    loop {
        match rx.recv_timeout(OBJREZ_QUIET) {
            Ok(note) => notes.push(note),
            Err(RecvTimeoutError::Timeout) | Err(RecvTimeoutError::Disconnected) => return notes,
        }
    }
}

/// The region's worker's job, waited for on the test's own thread. The frame
/// thread takes the call and admits it into the queue `script_rez_inbox` handed
/// this test, so the test *is* the worker; how long the admission takes is the
/// frame's to schedule, and a `try_recv` straight after the call races it. The
/// wait is bounded by [`OBJREZ_ADMIT`], and a queue that closes first is the
/// frame's own stopped path rather than an empty one.
fn objrez_job(inbox: &mut ScriptRezQueue) -> ScriptRezSlot {
    let until = std::time::Instant::now() + OBJREZ_ADMIT;
    loop {
        match inbox.try_recv() {
            Ok(slot) => return slot,
            Err(tokio::sync::mpsc::error::TryRecvError::Disconnected) => {
                panic!("the frame closed the script-rez queue before it admitted the call")
            }
            Err(tokio::sync::mpsc::error::TryRecvError::Empty) => {
                assert!(
                    std::time::Instant::now() < until,
                    "the frame admitted no script-rez call into the worker's queue within \
                     {} ms: either the call was refused, which the pending answer carries, or \
                     the frame never ran it",
                    OBJREZ_ADMIT.as_millis()
                );
                std::thread::sleep(Duration::from_millis(2));
            }
        }
    }
}

/// The say lines the sink carried, in order.
fn objrez_says(notes: &[RegionNote]) -> Vec<HostSay> {
    notes
        .iter()
        .flat_map(|note| match note {
            RegionNote::Says(says) => says.clone(),
            _ => Vec::new(),
        })
        .collect()
}

/// One script's readout, as the recording reads the pin's: the trace log, the
/// session's own run state and posted-queue phrase, the held window and what
/// the session's last drive did with the head it was handed.
struct Readout {
    /// The trace log's lines that ran, in completion order.
    trace: Vec<String>,
    /// The session's run state, spelled as the pin spells it.
    runstate: &'static str,
    /// The posted queue's phrase: the kinds waiting, in order.
    queue: Vec<&'static str>,
    /// Whether the session is waiting: on neither the run queue nor the sleep
    /// heap, so no post is queued for it.
    waiting: bool,
    /// What the session's held window holds.
    held: usize,
    /// What the session's last drive did with the head it was handed.
    outcome: HeadOutcome,
}

fn readout(thread: &Arc<ScriptThread>, item: Uuid, section: &Section, tag: &str) -> Readout {
    let delay: RegionDelay = thread
        .region_delay(item)
        .expect("the session reads")
        .unwrap_or_else(|| panic!("the {} section's {tag} session is gone", section.name));
    let start: RegionStart = thread
        .region_state(item)
        .expect("the session reads")
        .unwrap_or_else(|| panic!("the {} section's {tag} start record is gone", section.name));
    let state = thread
        .session_state(item)
        .expect("the session reads")
        .unwrap_or_else(|| panic!("the {} section's {tag} session is gone", section.name));
    Readout {
        // The trace log's names resolve at this readout from the ran-event
        // vocabulary (`RanEvent`'s `Display`), so the replay compares them
        // against the recording's `event` lines whole: an event the recording
        // has no line for fails the equality below rather than being skipped.
        trace: delay
            .events
            .iter()
            .filter(|(_, ran)| *ran)
            .map(|(name, _)| name.clone())
            .collect(),
        runstate: state.runstate.name(),
        queue: state.queue,
        waiting: delay.waiting,
        held: delay.held.len(),
        outcome: start.head_outcome,
    }
}

/// Replay one recorded section against the frame: the walk offered exactly the
/// posted-to prim's LSL items, the says match byte for byte in order and every
/// handler's line carries the posted key, each script's trace matches the
/// recording's ran lines for it in order, each dropped line reads as the
/// drive's own drop, and the run state and the queue match.
fn replay_section(section: &Section) {
    let Driven {
        offered,
        notes,
        thread,
    } = drive_section(section);

    // The walk's own answer: every LSL item of the named prim and no other.
    let held = section.posted_casts().len();
    assert_eq!(
        offered, held,
        "the {} section offered {offered} posts, the named prim holds {held} LSL items",
        section.name
    );

    // The says, byte for byte, in order.
    let got = objrez_says(&notes);
    assert_eq!(
        got.len(),
        section.says.len(),
        "the {} section said {} lines, the pin recorded {}",
        section.name,
        got.len(),
        section.says.len()
    );
    for (index, (got, want)) in got.iter().zip(&section.says).enumerate() {
        assert_eq!(
            got.channel, want.0,
            "the {} section's line {index} is on channel {}",
            section.name, got.channel
        );
        assert_eq!(
            &got.message,
            &want.1,
            "the {} section's line {index}: Ferroan says {:?}, the pin recorded {:?}",
            section.name,
            String::from_utf8_lossy(&got.message),
            String::from_utf8_lossy(&want.1)
        );
    }
    for note in &notes {
        assert!(
            !matches!(note, RegionNote::Fault(_) | RegionNote::Killed { .. }),
            "the {} section faulted: {note:?}",
            section.name
        );
    }

    // The payload's own proof in the says: every handler's line carries the
    // posted key's text, and no other line does. The engine interns the post's
    // argument as a key and `(string)id` prints what it holds, so this reads
    // the bytes back through the handler rather than through the drive.
    let key_text = section.post.1.to_string();
    let carrying = got
        .iter()
        .filter(|say| String::from_utf8_lossy(&say.message).contains(&key_text))
        .count();
    assert_eq!(
        carrying,
        section.handlers().len(),
        "the {} section's {} lines carry the posted key and {} scripts have the handler",
        section.name,
        carrying,
        section.handlers().len()
    );
    for (tag, arg) in &section.args {
        assert_eq!(
            arg, &key_text,
            "the {} section's {tag} handler read {arg}, the post carried {key_text}",
            section.name
        );
    }
    for (tag, detect) in &section.detects {
        assert_eq!(
            detect, "0",
            "the {} section's {tag} delivery carries a detect array the pin's call does not build (`new DetectParams[0]`, 6420)",
            section.name
        );
    }

    let readouts: Vec<(&Cast, Readout)> = section
        .casts
        .iter()
        .map(|cast| (cast, readout(&thread, cast.item, section, &cast.tag)))
        .collect();

    for (cast, got) in &readouts {
        let tag = &cast.tag;
        let want: Vec<String> = section
            .events
            .iter()
            .filter(|(other, _, ran)| other == tag && *ran)
            .map(|(_, what, _)| what.clone())
            .collect();
        assert_eq!(
            got.trace, want,
            "the {} section's {tag} trace is not the recording's order",
            section.name
        );
        // The dropped lines. The pin's trace never runs a dropped event and
        // neither does this one, so the drop reads as the trace's missing entry
        // beside the drive's own outcome: the head was offered and the state
        // had no handler for it.
        for (other, what, ran) in &section.events {
            if other != tag || *ran {
                continue;
            }
            assert!(
                !got.trace.contains(what),
                "the {} section's {tag} trace ran {what}, the recording dropped it",
                section.name
            );
            assert_eq!(
                got.outcome,
                HeadOutcome::Dropped,
                "the {} section's {tag} post neither ran nor dropped",
                section.name
            );
        }
        // A script the post did not name was never handed a head at all: the
        // lane is the prim's, so its last drive is still the start's.
        if cast.prim != section.posted_prim() {
            assert_eq!(
                got.outcome,
                HeadOutcome::Stays,
                "the {} section's {tag} is not the posted-to prim and was handed a head",
                section.name
            );
            assert!(
                !got.trace.iter().any(|what| what == "OBJECT_REZ"),
                "the {} section's {tag} ran an object_rez the post did not name it for",
                section.name
            );
        }
        // The run state and the queue, against the recording's own read-backs
        // and not against a constant: `state <tag>` is the pin's `RunState` and
        // `queue <tag>` its `Tap.Queue().Count`, and the frame's counterparts
        // are the session's own run state and posted-queue phrase. A section
        // whose post was never taken answers the second with a queue holding
        // `OBJECT_REZ`, which is the shape a delivery that never ran would
        // leave.
        assert_eq!(
            section.state_of(tag),
            Some(got.runstate),
            "the {} section's {tag} reads {} where the pin recorded {:?}",
            section.name,
            got.runstate,
            section.state_of(tag)
        );
        assert_eq!(
            section.queue_of(tag),
            Some(got.queue.len()),
            "the {} section's {tag} queue holds {:?} where the pin recorded {:?}",
            section.name,
            got.queue,
            section.queue_of(tag)
        );
        // The two read the same fact from the session's other side, and both
        // are held: a session with a post still queued is on the run queue and
        // its window holds the event the delivery took.
        assert!(
            got.waiting,
            "the {} section's {tag} session is not waiting: a queued post would hold it",
            section.name
        );
        assert_eq!(
            got.held, 0,
            "the {} section's {tag} window holds an event the delivery took",
            section.name
        );
        // The one difference the two doors carry, named rather than swept: the
        // frame's rez door posts `on_rez` unconditionally where the recording's
        // `CreateScriptInstance(item, 0, false, engine, 1)` does not, and these
        // scripts have no `on_rez` handler, so the post drops. A drop leaves no
        // trace entry, which is why the trace above still matches the pin's.
        assert!(
            !got.trace.iter().any(|what| what == "ON_REZ"),
            "the {} section's {tag} ran an on_rez the recording never posted",
            section.name
        );
    }
}

// ── The tests ────────────────────────────────────────────────────────────────

/// What the row names, on the recording's side: the five sections in the
/// oracle's order, the engine, every source hash against its input file, the
/// key space distinct across the whole recording, the post's prim among the
/// section's, and the two lines that carry the payload.
#[test]
fn the_object_rez_recording_is_what_the_row_names() {
    let sections = objrez_recording();
    let names: Vec<&str> = sections
        .iter()
        .map(|section| section.name.as_str())
        .collect();
    assert_eq!(
        names,
        [
            "posting",
            "no-handler",
            "two-scripts",
            "other-prim",
            "sibling"
        ],
        "the recording's sections are not the row's five"
    );

    let mut assets = Vec::new();
    let mut items = Vec::new();
    // Every script's part, as a `(section, prim)` pair: a part's key is not one
    // per script, so the parts are counted per section below and not here.
    let mut parts = Vec::new();
    for section in &sections {
        assert_eq!(section.engine.as_deref(), Some("InWorldz.Phlox"));
        assert!(!section.casts.is_empty());
        for cast in &section.casts {
            assert!(
                cast.source_matches(),
                "the {} section's {} source is not its input file",
                section.name,
                cast.tag
            );
            assets.push(cast.asset.to_string());
            items.push(cast.item.to_string());
            parts.push((section.name.clone(), cast.prim.to_string()));
            assert_eq!(
                section.state_of(&cast.tag),
                Some("Waiting"),
                "the {} section's {} is not waiting in the recording",
                section.name,
                cast.tag
            );
            assert_eq!(section.queue_of(&cast.tag), Some(0));
        }
        // The post names a prim the section holds, and the key is not nil.
        assert!(
            section
                .casts
                .iter()
                .any(|cast| cast.prim == section.posted_prim()),
            "the {} section posts to a prim it holds no script in",
            section.name
        );
        assert_ne!(
            section.post.1,
            Uuid::nil(),
            "the {} section posts nil",
            section.name
        );
        // Which scripts ran, from the recording's side, and what each ran one
        // carries. The ran lines name exactly the handler sources of the
        // posted-to prim and no other script: `no-handler` is the contrast, its
        // one script declaring no handler, so nothing in it ran and the section
        // holds a dropped line instead. An `assert!(!handlers.is_empty())` here
        // would be false for that section and not for the others, so the count
        // is read per script against its own source and its own prim.
        let handlers = section.handlers();
        for cast in &section.casts {
            let declared = has_handler_source(cast);
            let reached = cast.prim == section.posted_prim();
            let ran = handlers.iter().any(|other| other.tag == cast.tag);
            assert_eq!(
                ran,
                declared && reached,
                "the {} section's {} {} a OBJECT_REZ ran line: its source {} a handler and its prim {} the posted-to one",
                section.name,
                cast.tag,
                if ran { "has" } else { "has no" },
                if declared { "declares" } else { "declares no" },
                if reached { "is" } else { "is not" }
            );
        }
        // Every handler that ran carries one argument line holding the posted
        // key and one detect line.
        for cast in handlers {
            assert_eq!(cast.prim, section.posted_prim());
            assert_eq!(
                section
                    .args
                    .iter()
                    .filter(|(tag, _)| *tag == cast.tag)
                    .count(),
                1,
                "the {} section's {} has no argument line",
                section.name,
                cast.tag
            );
            assert_eq!(
                section
                    .detects
                    .iter()
                    .filter(|(tag, _)| *tag == cast.tag)
                    .count(),
                1,
                "the {} section's {} has no detect line",
                section.name,
                cast.tag
            );
        }
        // The scripts the post did not name have no `OBJECT_REZ` line and no
        // `detect` or `args` line at all: the pin's lane is the prim's, so an
        // untargeted script is not dropped, it is never offered. Its own
        // `STATE_ENTRY ran` line is there and belongs to the start and not to
        // the post, which is why the event check reads the post's kind and not
        // every line the section holds.
        for cast in &section.casts {
            if cast.prim == section.posted_prim() {
                continue;
            }
            let rez_events: Vec<(String, String)> = section
                .events
                .iter()
                .filter(|(_, what, _)| what == "OBJECT_REZ")
                .map(|(tag, what, _)| (tag.clone(), what.clone()))
                .collect();
            for (what, list) in [
                ("OBJECT_REZ event", &rez_events),
                ("detect", &section.detects),
                ("args", &section.args),
            ] {
                assert!(
                    !list.iter().any(|(tag, ..)| *tag == cast.tag),
                    "the {} section's {} is not the posted-to prim and has a {what} line",
                    section.name,
                    cast.tag
                );
            }
        }
    }
    // One asset key and one item key per script and not one per set, for the
    // reason the creation set records: the loader's bytecode cache is a file
    // keyed on the asset id under a folder every harness of the assembly shares,
    // so two scripts of one set holding a single asset would share its cache.
    for (what, list) in [("asset", &assets), ("item", &items)] {
        let mut distinct: Vec<&String> = list.iter().collect();
        distinct.sort();
        distinct.dedup();
        assert_eq!(
            distinct.len(),
            list.len(),
            "two scripts share a {what} key: {list:?}"
        );
    }
    // One part key per part, and no part shared between two sections. A part's
    // key is not one per script — `two-scripts` holds three scripts on the one
    // prim, which is that section's proof — so the parts are counted within a
    // section and compared across sections, where a repeat would be two harnesses
    // holding the same uuid.
    for section in &sections {
        let mut prims: Vec<String> = section
            .casts
            .iter()
            .map(|cast| cast.prim.to_string())
            .collect();
        prims.sort();
        prims.dedup();
        for (owner, prim) in &parts {
            if *owner == section.name {
                continue;
            }
            assert!(
                !prims.contains(prim),
                "the {} and {} sections share the part {prim}",
                section.name,
                owner
            );
        }
        // The grouping the replay declares for this section, checked against the
        // shape its name carries: `sibling`'s two prims are the one linkset the
        // oracle linked, its root the prim the post names, and every other
        // section's prims are separate objects of one part each. The prims the
        // groups carry are then the recording's own, once each — a section
        // grouped wrong, a prim dropped or a foreign one carried answers here
        // rather than in a replay whose post went to a prim the recording never
        // named.
        let groups = objrez_groups(section);
        let want = if section.name == "sibling" {
            1
        } else {
            prims.len()
        };
        assert_eq!(
            groups.len(),
            want,
            "the {} section's {} distinct prims built {} groups and the replay knows {}",
            section.name,
            prims.len(),
            groups.len(),
            want
        );
        if section.name == "sibling" {
            assert_eq!(
                groups
                    .first()
                    .and_then(|group| group.parts.first())
                    .map(|part| part.uuid),
                Some(section.posted_prim()),
                "the {} section's linkset root is not the prim the post names",
                section.name
            );
        }
        let mut carried: Vec<String> = Vec::new();
        for group in &groups {
            for part in &group.parts {
                assert!(
                    prims.contains(&part.uuid.to_string()),
                    "the {} section's group holds {}, a prim the recording names no script in",
                    section.name,
                    part.uuid
                );
                carried.push(part.uuid.to_string());
            }
        }
        carried.sort();
        carried.dedup();
        assert_eq!(
            carried,
            prims,
            "the {} section's {} groups carry these prims and the recording names these",
            section.name,
            groups.len()
        );
    }
    // The two shapes the row's reach is about, on the recording's side: one prim
    // holding three scripts, and two prims each holding one.
    let two = sections
        .iter()
        .find(|section| section.name == "two-scripts")
        .expect("the two-scripts section");
    assert_eq!(
        two.casts.len(),
        3,
        "two-scripts holds {} scripts",
        two.casts.len()
    );
    assert!(
        two.casts.iter().all(|cast| cast.prim == two.posted_prim()),
        "two-scripts' three scripts are not all on the prim the post named"
    );
    for name in ["other-prim", "sibling"] {
        let section = sections
            .iter()
            .find(|candidate| candidate.name == name)
            .unwrap_or_else(|| panic!("the {name} section"));
        let mut prims: Vec<Uuid> = section.casts.iter().map(|cast| cast.prim).collect();
        let held = prims.len();
        prims.sort();
        prims.dedup();
        assert_eq!(
            prims.len(),
            held,
            "the {name} section's {held} scripts are not on {held} prims"
        );
        assert_eq!(held, 2, "the {name} section holds {held} prims, not two");
    }
}

#[test]
fn the_posting_section_replays() {
    let sections = objrez_recording();
    replay_section(
        sections
            .iter()
            .find(|section| section.name == "posting")
            .expect("the posting section"),
    );
}

#[test]
fn the_no_handler_section_replays() {
    let sections = objrez_recording();
    replay_section(
        sections
            .iter()
            .find(|section| section.name == "no-handler")
            .expect("the no-handler section"),
    );
}

#[test]
fn the_two_scripts_section_replays() {
    let sections = objrez_recording();
    replay_section(
        sections
            .iter()
            .find(|section| section.name == "two-scripts")
            .expect("the two-scripts section"),
    );
}

#[test]
fn the_other_prim_section_replays() {
    let sections = objrez_recording();
    replay_section(
        sections
            .iter()
            .find(|section| section.name == "other-prim")
            .expect("the other-prim section"),
    );
}

#[test]
fn the_sibling_section_replays() {
    let sections = objrez_recording();
    replay_section(
        sections
            .iter()
            .find(|section| section.name == "sibling")
            .expect("the sibling section"),
    );
}

#[test]
fn a_post_to_a_prim_the_scene_does_not_hold_offers_nothing() {
    // The pin's `PostObjectEvent` answers false for a part the world does not
    // have (`PhloxEngine.cs` 1970-1971), and the frame's walk answers 0 for a
    // part `local_of_uuid` does not resolve. Nothing runs and nothing faults.
    let sections = objrez_recording();
    let section = sections
        .iter()
        .find(|section| section.name == "posting")
        .expect("the posting section");
    let frame = objrez_frame(section);
    let cast = section.cast("first");
    let (tx, rx) = mpsc::channel::<RegionNote>();
    let sink: RegionSink = Box::new(move |note| {
        let _ = tx.send(note);
    });
    frame
        .start_rez_script(
            RegionScriptItem {
                item_id: cast.item,
                part_id: cast.prim,
                asset_id: cast.asset,
            },
            cast.source().as_bytes(),
            true,
            sink,
            shipped_layout(),
            0,
        )
        .expect("the frame is running")
        .blocking_wait()
        .expect("the frame answered");

    let absent = Uuid::from_u128(0x4514_ffff);
    let offered = frame
        .post_object_rez(absent, section.post.1)
        .expect("the frame is running")
        .blocking_wait()
        .expect("the frame answered");
    assert_eq!(offered, 0, "a part the scene does not hold takes no post");

    let thread = script_thread(&frame);
    let notes = objrez_drain(&rx);
    assert!(
        objrez_says(&notes)
            .iter()
            .all(|say| !String::from_utf8_lossy(&say.message).contains(&section.post.1.to_string())),
        "the post to no part reached a script: {notes:?}"
    );
    let got = readout(&thread, cast.item, section, "first");
    assert_eq!(
        got.outcome,
        HeadOutcome::Stays,
        "the post to a part the scene does not hold was handed to a session"
    );
    assert_eq!(got.trace, ["STATE_ENTRY"]);
}

#[test]
fn a_region_with_no_script_thread_open_offers_nothing() {
    // The pin posts nothing at all when its engine cannot take the event:
    // `PostScriptEvent` answers false for a gone scheduler (`PhloxEngine.cs`
    // 1779) and `DrainPrimLane` ignores the answer (2043). Ferroan's
    // counterpart of the gone engine is a frame whose script thread never
    // opened — the worker's start is the only writer of
    // `script_clock.thread`, and a `ScriptThread::start` failure leaves it at
    // `None` (the frame's worker start, `frame.rs`) — so the walk's reply counts
    // the posts the region made and not the prim's items.
    //
    // The case needs a scene rather than a frame, because no frame reaches the
    // branch from outside: the worker installs the thread at its start and no
    // door takes it back. A hand-built scene holds the state directly —
    // `object_scene` gives the scene `FrameScriptClock::idle()`, whose thread is
    // `None` — and drives the same `Scene::offer_object_rez` the frame's
    // request handler and the rez placement both call.
    //
    // The prim holds LSL items, so the count a walk answering `items.len()` on
    // both branches gives here is not zero: that walk passes every other test in
    // this module and fails this one. The second half pins the other side, so a
    // walk answering `0` always fails here too — and the count is the posts made
    // and not the events delivered, no session holding the item, which is the
    // pin's `PostScriptEvent` answering true after enqueuing it (1795-1797) and
    // its lane ignoring the answer.
    let sections = objrez_recording();
    let section = sections
        .iter()
        .find(|section| section.name == "posting")
        .expect("the posting section");
    let scene = object_scene(
        objrez_groups(section),
        crate::culling::settings(true, true, 5000.0, 32.0),
    );
    assert!(
        scene.script_clock.thread.is_none(),
        "the hand-built scene installed a script thread, so the first half proves nothing"
    );
    let prim = section.posted_prim();
    let local_id = scene
        .objects
        .local_of_uuid(prim)
        .expect("the admitted scene holds the posted prim");
    let held = section.posted_casts().len();
    assert!(
        held > 0,
        "the posting section's prim holds no LSL item, so neither half has a count to answer"
    );

    let offered = scene.offer_object_rez(local_id, section.post.1);
    assert_eq!(
        offered, 0,
        "a region with no script thread open answered {offered} posts, the prim holds {held} LSL items and the pin posted none of them"
    );

    let mut scene = scene;
    scene.script_clock.thread = Some(Arc::new(
        ScriptThread::start().expect("the script thread started"),
    ));
    let offered = scene.offer_object_rez(local_id, section.post.1);
    assert_eq!(
        offered, held,
        "an open script thread answered {offered} posts, the prim holds {held} LSL items"
    );
}

// ── The row's end to end: a script's rez, the pin's asset, the placement's post ──

/// The end-to-end test's key space, outside every other row's: the calling
/// prim, the neighbour prim, the owner, the object item and its asset, and the
/// three script items and their assets.
const E2E_HOST: u128 = 0x4514_0001;
const E2E_NEIGHBOUR: u128 = 0x4514_0002;
const E2E_OWNER: u128 = 0x4514_0003;
const E2E_ITEM: u128 = 0x4514_0011;
const E2E_ASSET: u128 = 0x4514_0012;
const E2E_FIRST: u128 = 0x4514_0021;
const E2E_BARE: u128 = 0x4514_0022;
const E2E_SECOND: u128 = 0x4514_0023;
const E2E_FIRST_ASSET: u128 = 0x4514_0031;
const E2E_BARE_ASSET: u128 = 0x4514_0032;
const E2E_SECOND_ASSET: u128 = 0x4514_0033;

/// Where the calling prim stands and where the call asks for the object, the
/// same pair Q450d's queue tests use: the 10 m rule measures the calling part's
/// absolute position (`SceneObjectPart.cs` 1367-1374), so a call at the prim's
/// own position is inside it.
const E2E_AT: [f32; 3] = [128.0, 128.0, 25.0];

/// The bytes the pin's own oracle recorded for one of Q73's cases, the way
/// `script_rez_queue.rs` reads them: the `xml` the C# rez wrote, with the NUL
/// `Utils.StringToBytes` terminates it with when the recording flags one. The
/// helper is this module's own rather than Q450d's, which is private to its own
/// test file, and the case is named rather than keyed by its SHA-256.
fn e2e_recorded_asset(name: &str) -> Vec<u8> {
    let fixture: serde_json::Value =
        serde_json::from_str(include_str!("../../../../../fixtures/rez/cases.json"))
            .expect("the rez fixture is JSON");
    let recorded = fixture["cases"]
        .as_array()
        .expect("the fixture holds a case list")
        .iter()
        .find(|entry| entry["input"]["name"].as_str() == Some(name))
        .unwrap_or_else(|| panic!("the fixture holds no {name} case"));
    let key = recorded["expected"]["asset"]
        .as_str()
        .unwrap_or_else(|| panic!("{name} recorded no asset key"));
    let asset = &fixture["assets"][key];
    let mut data = asset["xml"]
        .as_str()
        .unwrap_or_else(|| panic!("{key}: the asset holds no xml"))
        .to_owned()
        .into_bytes();
    if asset["nul"].as_bool().expect("the asset's nul flag") {
        data.push(0);
    }
    data
}

/// One LSL row of the calling prim or its neighbour.
fn e2e_script_item(item: u128, asset: u128, owner: u128) -> crate::objects::InventoryItem {
    crate::objects::InventoryItem {
        item_id: Uuid::from_u128(item),
        asset_id: Uuid::from_u128(asset),
        inv_type: INV_TYPE_LSL,
        asset_type: ASSET_TYPE_LSL_TEXT,
        name: "script".to_owned(),
        owner_id: Uuid::from_u128(owner),
        running: true,
        ..crate::xml::blank_item(1)
    }
}

/// The object item the calling prim holds: an `InventoryType.Object` row named
/// `box`, copyable, which is what `RezChecked`'s lookup and type check admit.
fn e2e_object_item(owner: u128) -> crate::objects::InventoryItem {
    crate::objects::InventoryItem {
        item_id: Uuid::from_u128(E2E_ITEM),
        asset_id: Uuid::from_u128(E2E_ASSET),
        inv_type: crate::INV_TYPE_OBJECT,
        asset_type: crate::take::ASSET_TYPE_OBJECT,
        name: "box".to_owned(),
        owner_id: Uuid::from_u128(owner),
        current_permissions: ferroan_types::PERM_ALL_EFFECTIVE,
        next_permissions: ferroan_types::PERM_ALL_EFFECTIVE,
        everyone_permissions: ferroan_types::PERM_ALL_EFFECTIVE,
        group_permissions: ferroan_types::PERM_ALL_EFFECTIVE,
        running: true,
        ..crate::xml::blank_item(1)
    }
}

/// A frame holding the calling prim and a neighbour prim, each with its own
/// group and its own scripts, and the parcel the placement needs.
///
/// The calling prim holds the object item and two scripts, one with the
/// handler and one without; the neighbour holds a script with the handler, so a
/// post that reached past the calling prim would say a line this test does not
/// expect.
fn e2e_frame() -> TerrainFrame {
    let owner = Uuid::from_u128(E2E_OWNER);
    let mut host = crate::xml::blank_part();
    host.uuid = Uuid::from_u128(E2E_HOST);
    host.group_position = E2E_AT;
    host.shape.pcode = 9;
    host.shape.scale = [1.0, 1.0, 1.0];
    host.name = "Prim".to_owned();
    host.owner_id = owner;
    host.items = vec![
        e2e_object_item(E2E_OWNER),
        e2e_script_item(E2E_FIRST, E2E_FIRST_ASSET, E2E_OWNER),
        e2e_script_item(E2E_BARE, E2E_BARE_ASSET, E2E_OWNER),
    ];
    let mut neighbour = crate::xml::blank_part();
    neighbour.uuid = Uuid::from_u128(E2E_NEIGHBOUR);
    neighbour.group_position = [140.0, 140.0, 25.0];
    neighbour.shape.pcode = 9;
    neighbour.shape.scale = [1.0, 1.0, 1.0];
    neighbour.name = "Neighbour".to_owned();
    neighbour.owner_id = owner;
    neighbour.items = vec![e2e_script_item(E2E_SECOND, E2E_SECOND_ASSET, E2E_OWNER)];
    TerrainFrame::with_object_settings(
        None,
        Some(crate::parcels::test_parcel_cover(owner, 0)),
        Arc::new(vec![
            ObjectGroup {
                from_item_id: Uuid::nil(),
                rez_parameter: None,
                parts: vec![host],
            },
            ObjectGroup {
                from_item_id: Uuid::nil(),
                rez_parameter: None,
                parts: vec![neighbour],
            },
        ]),
        None,
        crate::PhysicsScaleLimits::default(),
        true,
        true,
        String::new(),
        Config::parse("[Startup]\nphysics = Jolt\n").expect("the region ini parses"),
    )
    .expect("the frame opens")
}

/// A script's `llRezObject` through the frame's own doors: the call admitted,
/// the object asset the pin's oracle recorded handed back by the region's
/// worker, and the placement's post to the calling prim.
///
/// The rezzed root's ids are reset on the way in, so the key cannot be pinned
/// the way the recording's is. What this proves is the link the recording
/// cannot: the key the call returns and the key the calling prim's scripts hear
/// are one key, the calling prim's scripts are the ones offered, and the
/// neighbour's script — which has the handler — hears nothing.
#[test]
fn a_script_rez_offers_the_key_to_the_calling_prims_scripts() {
    let frame = e2e_frame();
    let mut inbox = frame
        .script_rez_inbox()
        .expect("the frame wires the rez worker");
    frame.objects.set_bypass_permissions(false);

    let (tx, rx) = mpsc::channel::<RegionNote>();
    for (item, asset, source) in [
        (
            E2E_FIRST,
            E2E_FIRST_ASSET,
            include_str!("../../../../../fixtures/script-oracle/object-rez-first.lsl"),
        ),
        (
            E2E_BARE,
            E2E_BARE_ASSET,
            include_str!("../../../../../fixtures/script-oracle/object-rez-bare.lsl"),
        ),
    ] {
        let sink: RegionSink = Box::new({
            let tx = tx.clone();
            move |note| {
                let _ = tx.send(note);
            }
        });
        frame
            .start_rez_script(
                RegionScriptItem {
                    item_id: Uuid::from_u128(item),
                    part_id: Uuid::from_u128(E2E_HOST),
                    asset_id: Uuid::from_u128(asset),
                },
                source.as_bytes(),
                true,
                sink,
                shipped_layout(),
                0,
            )
            .expect("the frame is running")
            .blocking_wait()
            .expect("the frame answered");
    }
    let neighbour_sink: RegionSink = Box::new({
        let tx = tx.clone();
        move |note| {
            let _ = tx.send(note);
        }
    });
    frame
        .start_rez_script(
            RegionScriptItem {
                item_id: Uuid::from_u128(E2E_SECOND),
                part_id: Uuid::from_u128(E2E_NEIGHBOUR),
                asset_id: Uuid::from_u128(E2E_SECOND_ASSET),
            },
            include_str!("../../../../../fixtures/script-oracle/object-rez-second.lsl").as_bytes(),
            true,
            neighbour_sink,
            shipped_layout(),
            0,
        )
        .expect("the frame is running")
        .blocking_wait()
        .expect("the frame answered");

    // The call, the worker's asset and the placement's answer.
    let pending = frame
        .script_rez(crate::script_rez::ScriptRezRequest {
            caller: SceneOwner::Part(Uuid::from_u128(E2E_HOST)),
            item: "box".to_owned(),
            position: E2E_AT,
            velocity: [0.0; 3],
            rotation: [0.0, 0.0, 0.0, 1.0],
            parameter: 7,
            at_root: false,
        })
        .expect("the frame is running");
    let (job, reply) = objrez_job(&mut inbox);
    assert_eq!(job.source_part, Uuid::from_u128(E2E_HOST));
    frame
        .script_rez_asset(
            job,
            reply,
            crate::inventory_rez::RezAsset::Data(e2e_recorded_asset("took-single")),
        )
        .expect("the frame is running");
    let placed = pending
        .blocking_wait()
        .expect("the worker answers the caller");
    assert!(placed.rezzed(), "the call rezzed nothing: {placed:?}");
    assert_eq!(placed.roots.len(), 1, "the one-part rez rezzed one group");
    let key = placed.roots[0];
    assert_ne!(key, Uuid::nil(), "the rezzed root's key is nil");

    // The traces: the calling prim's handler ran the event, its plain script's
    // post dropped, and the neighbour's never heard a post at all.
    let thread = script_thread(&frame);
    let notes = objrez_drain(&rx);
    let says = objrez_says(&notes);
    let key_text = key.to_string();
    let texts: Vec<String> = says
        .iter()
        .map(|say| {
            assert_eq!(say.channel, 0, "the script said on a channel other than 0");
            String::from_utf8_lossy(&say.message).to_string()
        })
        .collect();
    assert_eq!(
        texts.iter().filter(|line| *line == "entered").count(),
        3,
        "the three scripts did not each say their entry line: {texts:?}"
    );
    let carrying: Vec<&String> = texts
        .iter()
        .filter(|line| line.contains(&key_text))
        .collect();
    assert_eq!(
        carrying.len(),
        1,
        "the {} lines carry the rezzed root's key, and only the calling prim's handler script has one: {texts:?}",
        carrying.len()
    );
    assert_eq!(
        carrying[0].as_str(),
        format!("a rez {key_text}").as_str(),
        "the handler's line is not the marker beside the key the call returned"
    );

    let names = |item: u128| -> Vec<String> {
        thread
            .region_delay(Uuid::from_u128(item))
            .expect("the session reads")
            .unwrap_or_else(|| panic!("the {item:x} session is gone"))
            .events
            .iter()
            .map(|(event, _)| event.to_string())
            .collect()
    };
    assert_eq!(
        names(E2E_FIRST),
        ["STATE_ENTRY", "OBJECT_REZ"],
        "the calling prim's handler did not run the post"
    );
    assert_eq!(
        names(E2E_BARE),
        ["STATE_ENTRY"],
        "the plain script's dropped post left a trace line"
    );
    assert_eq!(
        names(E2E_SECOND),
        ["STATE_ENTRY"],
        "the neighbour prim's script heard a post the call did not make to it"
    );
}
