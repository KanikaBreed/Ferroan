// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! Q387's fixture replay.
//!
//! `tools/viewer-cache-oracle` recorded the pinned C# sender's decisions and
//! the datagrams each step queued, for one region and two viewers. This module
//! runs the same script in Ferroan and compares every row: the eligibility and
//! the exclusions, the stored revision, the handshake each viewer answers with,
//! the range and the in-view set, and whether a step left a probe, a full
//! update or a kill. A step's events are compared per send path, because the
//! harness records a kill and an update in two lists and concatenates them
//! ([`split_by_path`]).
//!
//! Two C# actions are not both modelled here. `SendEntityUpdate(part,
//! FullUpdate)` and `RequestPrim` both reach the same entity queue, so the
//! replay queues `FULL_UPDATE` for either; what decides the packet is the
//! dequeue, which is what this row owns. `SelectPrim` and `DeselectPrim` also
//! carry property and selection traffic that is not the cache's, so those two
//! steps compare the group rows only. The client flags word, the packet length,
//! the region handle and the dilation belong to the permission model and the
//! packet writer of other rows; they are recorded and not compared.

use std::collections::HashMap;
use std::sync::Arc;

use serde_json::Value;
use uuid::Uuid;

use crate::culling::CullSettings;
use crate::entity_queue::FULL_UPDATE;
use crate::prioritizer::PriorityViewer;
use crate::stored_scene::{PhysicsScaleLimits, StoredScene};
use crate::terse::{AvatarBoard, ViewerFeed, ViewerUpdate};
use crate::{ObjectGroup, PrimFlagEdit, xml};

const FIXTURE: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../../fixtures/viewer-cache/");
const PIN: &str = "7dbaf74dd6d4c520d31875b7e37a31fade29323a";

const PHYSICS: u32 = 1;
const TEMPORARY_ON_REZ: u32 = 0x2000_0000;

/// The revision the oracle stores before it admits a group, `7200 + stored`.
/// The replay compares the *wire* revision, which is this value revised by the
/// same schedule, because `ObjectPart.pseudo_crc` stays the stored startup
/// value until persistence writes it.
const CRC_SEED: i32 = 7200;

/// The pinned clock for the whole replay. The eligibility reads
/// `now - timeLastChanged`, so a step that stands on the boundary sets the
/// stored stamp against this value and reads it back at it.
const NOW: i64 = 639_000_000_000_000_000;

/// The presence draw distance both viewers keep, and the spawn they log in at.
/// The spawn is out of range of every group, as the C# circuit's is.
const DRAW: f32 = 32.0;
const SPAWN: [f32; 3] = [0.0, 0.0, 25.0];

const OWNER: Uuid = Uuid::from_u128(0xaa);
const OTHER: Uuid = Uuid::from_u128(0xca);

/// `71000000-0000-4000-8000-000000000100` and the parts admitted after it.
const UUID_BASE: u128 = 0x7100_0000_0000_4000_8000_0000_0000_0100;

/// One group a run admits, in admission order.
struct Spec {
    name: &'static str,
    index: u128,
    x: f32,
    physics: bool,
    temporary: bool,
    attached: bool,
}

const CULLING: [Spec; 2] = [
    Spec {
        name: "cold",
        index: 0,
        x: 64.0,
        physics: false,
        temporary: false,
        attached: false,
    },
    Spec {
        name: "physical",
        index: 1,
        x: 192.0,
        physics: true,
        temporary: false,
        attached: false,
    },
];

const ELIGIBILITY: [Spec; 4] = [
    Spec {
        name: "cold",
        index: 0,
        x: 64.0,
        physics: false,
        temporary: false,
        attached: false,
    },
    Spec {
        name: "physical",
        index: 1,
        x: 96.0,
        physics: true,
        temporary: false,
        attached: false,
    },
    Spec {
        name: "temporary",
        index: 2,
        x: 128.0,
        physics: false,
        temporary: true,
        attached: false,
    },
    Spec {
        name: "attached",
        index: 3,
        x: 160.0,
        physics: false,
        temporary: false,
        attached: true,
    },
];

/// A group row, from either side.
#[derive(Debug, PartialEq)]
struct Fact {
    name: String,
    crc: i32,
    cachable: bool,
    selected: bool,
    physics: bool,
    temporary: bool,
    attachment: bool,
    mesh: bool,
    keyframe: bool,
    stamped: bool,
}

/// A queued datagram, from either side.
#[derive(Debug, Clone, PartialEq)]
struct Event {
    name: String,
    kind: &'static str,
    crc: Option<u32>,
    /// A full update: whether the sender compressed it, which is whether the
    /// group was cachable (`LLClientView.cs` 5206–5207).
    compress: Option<bool>,
}

/// One run: the stored groups, the two feeds and the names both sides share.
struct Replay {
    objects: Arc<StoredScene>,
    owner: Arc<ViewerFeed>,
    other: Arc<ViewerFeed>,
    roots: Vec<(String, u32)>,
    culling: bool,
    cache: bool,
    /// `RootReprioritizationDistance`, the range term the last step set.
    distance: std::cell::Cell<f32>,
}

fn part_uuid(index: u128) -> Uuid {
    Uuid::from_u128(UUID_BASE + index)
}

fn group_of(spec: &Spec) -> ObjectGroup {
    let mut part = xml::blank_part();
    part.uuid = part_uuid(spec.index);
    part.group_position = [spec.x, 64.0, 25.0];
    part.shape.pcode = 9;
    part.shape.scale = [1.0, 1.0, 1.0];
    part.shape.state = u8::from(spec.attached);
    if spec.physics {
        part.flags |= PHYSICS;
    }
    if spec.temporary {
        part.flags |= TEMPORARY_ON_REZ;
    }
    // The oracle seeds `SceneObjectPart.PseudoCRC` before it stores, so the
    // stored row and the first packet carry the same revision.
    part.pseudo_crc = Some(CRC_SEED + spec.index as i32);
    ObjectGroup {
        from_item_id: Uuid::nil(),
        rez_parameter: None,
        parts: vec![part],
    }
}

fn replay(
    specs: &[Spec],
    culling: bool,
    cache: bool,
    owner: u32,
    other: u32,
    distance: f32,
) -> Replay {
    let mut next = 1u32;
    let stored = StoredScene::admit(
        Arc::new(specs.iter().map(group_of).collect()),
        None,
        PhysicsScaleLimits::default(),
        true,
        cache,
        || {
            let id = next;
            next += 1;
            id
        },
    );
    stored.pin_clock_ticks(NOW);
    let objects = Arc::new(stored);
    let mut roots = Vec::new();
    for spec in specs {
        let root = objects
            .root_of_uuid(part_uuid(spec.index))
            .unwrap_or_else(|| panic!("the scene has no group {}", spec.name));
        roots.push((spec.name.to_owned(), root));
    }
    let feed_of = |agent: Uuid, handshake: u32| {
        let feed = ViewerFeed::with_objects(AvatarBoard::default(), Arc::clone(&objects));
        feed.set_viewer(agent);
        feed.set_handshake_flags(handshake);
        feed
    };
    let world = Replay {
        owner: Arc::new(feed_of(OWNER, owner)),
        other: Arc::new(feed_of(OTHER, other)),
        objects,
        roots,
        culling,
        cache,
        distance: std::cell::Cell::new(distance),
    };
    world.configure(distance);
    // The login arrival, drained before the first step as the oracle drains it.
    for feed in [&world.owner, &world.other] {
        feed.publish_pose(SPAWN, DRAW);
        feed.offer_stored_parts(&looker(SPAWN), false);
        drain(&world, feed);
    }
    world
}

fn looker(position: [f32; 3]) -> PriorityViewer {
    PriorityViewer {
        agent_id: Uuid::nil(),
        position: Some(position),
        sitting_on: None,
    }
}

impl Replay {
    fn root(&self, name: &str) -> u32 {
        *self
            .roots
            .iter()
            .find(|(known, _)| known == name)
            .map(|(_, root)| root)
            .unwrap_or_else(|| panic!("the replay has no group {name}"))
    }

    fn name_of(&self, local_id: u32) -> String {
        self.roots
            .iter()
            .find(|(_, root)| *root == local_id)
            .map(|(name, _)| name.clone())
            .unwrap_or_else(|| format!("#{}", local_id))
    }

    fn feed(&self, viewer: &str) -> &ViewerFeed {
        match viewer {
            "owner" => &self.owner,
            "other" => &self.other,
            other => panic!("unknown viewer {other}"),
        }
    }

    fn configure(&self, distance: f32) {
        self.distance.set(distance);
        for feed in [&self.owner, &self.other] {
            feed.configure_culling(self.settings(distance));
        }
    }

    fn settings(&self, distance: f32) -> CullSettings {
        CullSettings {
            enabled: self.culling,
            interval_ms: 5000.0,
            distance,
            region_x: 256,
            region_y: 256,
            viewer_cache: self.cache,
        }
    }

    /// Move a viewer and run `CheckGroupsInView` for it (5856–5972).
    fn move_to(&self, viewer: &str, x: f32, distance: f32) {
        let feed = self.feed(viewer);
        self.configure(distance);
        let position = [x, 64.0, 25.0];
        feed.publish_pose(position, DRAW);
        feed.check_groups_in_view(&looker(position), 0, DRAW);
    }

    /// `SendEntityUpdate(part, FullUpdate)` or `RequestPrim`: one full update
    /// for one part, queued for the pass that follows.
    fn send(&self, viewer: &str, name: &str) {
        let feed = self.feed(viewer);
        assert!(
            feed.enqueue_flags(4, self.root(name), FULL_UPDATE),
            "the queue refused {name} for {viewer}"
        );
    }

    /// `SceneObjectGroup.timeLastChanged` at an age, as the oracle sets it.
    fn stamp(&self, name: &str, age: i64) {
        self.objects
            .set_changed_ticks_for_test(self.root(name), NOW - age);
    }

    fn toggle_physics(&self, name: &str, on: bool) {
        self.objects.apply_flag_edit(&PrimFlagEdit::Flags {
            local_id: self.root(name),
            use_physics: on,
            temporary: false,
            phantom: false,
            extra: None,
        });
    }

    fn select(&self, name: &str, selected: bool) {
        assert!(
            self.objects.set_selected(self.root(name), selected),
            "the selection of {name} was refused"
        );
    }
}

fn sha256_hex(bytes: &[u8]) -> String {
    use sha2::{Digest, Sha256};
    Sha256::digest(bytes)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

fn read(name: &str) -> String {
    std::fs::read_to_string(format!("{FIXTURE}{name}"))
        .unwrap_or_else(|error| panic!("the viewer-cache fixture {name}: {error}"))
}

#[test]
fn the_viewer_cache_fixture_matches_the_pinned_sender() {
    let text = read("states.json");
    let digest = sha256_hex(text.as_bytes());
    assert_eq!(
        digest,
        read("digest.txt").trim(),
        "states.json is not the digest the pinned sender wrote"
    );
    let fixture: Value = serde_json::from_str(&text).expect("states.json is JSON");
    assert_eq!(fixture["revision"].as_str(), Some(PIN), "the fixture pin");
    let clear = fixture["clear_ticks"].as_i64().expect("clear_ticks");
    let margin = fixture["margin_ticks"].as_i64().expect("margin_ticks");
    let filled = fixture["filled_cache"].as_u64().expect("filled_cache") as u32;
    let empty = fixture["empty_cache"].as_u64().expect("empty_cache") as u32;
    let near = fixture["near_reprioritization"].as_f64().expect("near") as f32;
    let exit = fixture["exit_reprioritization"].as_f64().expect("exit") as f32;
    assert_eq!(clear, 3_000_000_000, "the five-minute constant");
    assert_eq!(filled, 0x5, "the filled-cache handshake");
    assert_eq!(empty, 0x7, "the empty-cache handshake");

    let steps = fixture["steps"].as_array().expect("steps");
    let culling: Vec<&Value> = steps
        .iter()
        .filter(|step| step["Scene"].as_str() == Some("viewer-cache-culling"))
        .collect();
    let eligibility: Vec<&Value> = steps
        .iter()
        .filter(|step| step["Scene"].as_str() == Some("viewer-cache-eligibility"))
        .collect();
    assert_eq!(
        culling.len() + eligibility.len(),
        steps.len(),
        "a step names another scene"
    );

    replay_culling(&culling, filled, empty, near, exit);
    replay_eligibility(&eligibility, filled, empty, clear, margin);
}

fn replay_culling(steps: &[&Value], filled: u32, empty: u32, near: f32, exit: f32) {
    let world = replay(&CULLING, true, true, filled, empty, near);
    // Where the oracle stands both viewers and the range term it sets. The
    // cache miss is a request, not a move, so the viewers stay where they are.
    let script: [(&str, f32, f32); 6] = [
        ("stand-on-cold", 64.0, near),
        ("miss-in-view", 64.0, near),
        ("exit-to-midpoint", 128.0, exit),
        ("re-enter-cold", 64.0, near),
        ("re-enter-physical", 192.0, near),
        ("exit-again", 128.0, exit),
    ];
    assert_eq!(steps.len(), script.len(), "the culling script grew");
    for (step, (name, x, distance)) in steps.iter().zip(script) {
        assert_eq!(step["Name"].as_str(), Some(name), "the step order");
        if name == "miss-in-view" {
            world.send("owner", "cold");
        } else {
            world.move_to("owner", x, distance);
            world.move_to("other", x, distance);
        }
        compare(
            name,
            step,
            &world,
            &[
                ("owner", drain(&world, &world.owner)),
                ("other", drain(&world, &world.other)),
            ],
            true,
        );
    }
}

fn replay_eligibility(steps: &[&Value], filled: u32, empty: u32, clear: i64, margin: i64) {
    let world = replay(&ELIGIBILITY, false, true, filled, empty, DRAW);
    assert_eq!(steps.len(), 20, "the eligibility script grew");
    let young = clear - margin;
    let old = clear + margin;
    for step in steps {
        let name = step["Name"].as_str().expect("a step name");
        // `SelectPrim` and `DeselectPrim` carry their own property traffic, so
        // those two steps compare the group rows only.
        let mut selection = false;
        // The oracle's `Send` is `SendEntityUpdate` then `FlushPrimUpdates`, so a
        // step that sends twice records two datagrams. Ferroan's entity queue
        // holds one slot per object and would merge the two, so the replay
        // drains between them exactly where the oracle flushed (`changed-again`).
        let mut owner = Vec::new();
        let mut other = Vec::new();
        match name {
            "unstamped" => world.send("owner", "cold"),
            "stamped-fresh" => {
                world.stamp("cold", 0);
                world.send("owner", "cold");
            }
            "stamped-just-before" => {
                world.stamp("cold", young);
                world.send("owner", "cold");
            }
            "stamped-just-after" => {
                world.stamp("cold", old);
                world.send("owner", "cold");
            }
            "changed-again" => {
                world.send("owner", "cold");
                owner.extend(drain(&world, &world.owner));
                world.stamp("cold", 0);
                world.send("owner", "cold");
            }
            "toggle-physical-on" => world.toggle_physics("cold", true),
            "toggle-physical-off" => world.toggle_physics("cold", false),
            "toggle-off-aged" => {
                world.stamp("cold", old);
                world.send("owner", "cold");
            }
            "select" => {
                world.select("cold", true);
                selection = true;
            }
            "deselect" => {
                world.select("cold", false);
                selection = true;
            }
            "selected-sends" | "deselected-sends" => world.send("owner", "cold"),
            "excluded-physical" => world.send("owner", "physical"),
            "excluded-temporary" => world.send("owner", "temporary"),
            "excluded-attached" => world.send("owner", "attached"),
            "miss-cold" => world.send("owner", "cold"),
            "miss-physical" => world.send("owner", "physical"),
            "miss-attached" => world.send("other", "attached"),
            "second-viewer-cold" | "second-viewer-miss" => world.send("other", "cold"),
            other => panic!("the fixture has a step this script does not: {other}"),
        }
        if !selection {
            owner.extend(drain(&world, &world.owner));
            other.extend(drain(&world, &world.other));
        }
        compare(
            name,
            step,
            &world,
            &[("owner", owner), ("other", other)],
            !selection,
        );
    }
}

/// Drain one feed the way the packet writer does: a pass, then the wave the
/// pass queued (`finish_update_pass` is `LLClientView.cs` 5795–5807).
fn drain(world: &Replay, feed: &ViewerFeed) -> Vec<Event> {
    let mut out = Vec::new();
    feed.begin_update_pass();
    out.extend(wave(world, feed));
    feed.finish_update_pass();
    out.extend(wave(world, feed));
    out
}

fn wave(world: &Replay, feed: &ViewerFeed) -> Vec<Event> {
    let mut out = Vec::new();
    while let Some(update) = feed.take_update() {
        match update {
            ViewerUpdate::Probe { local_id, crc, .. } => out.push(Event {
                name: world.name_of(local_id),
                kind: "probe",
                crc: Some(crc),
                compress: None,
            }),
            ViewerUpdate::Full {
                part,
                update,
                cachable,
                ..
            } => {
                let crc = match update.as_ref() {
                    Ok(stored) => stored.crc(),
                    Err(_) => panic!("the full update of {} has no revision", part.local_id),
                };
                out.push(Event {
                    name: world.name_of(part.local_id),
                    kind: "full",
                    crc: Some(crc),
                    compress: Some(cachable),
                });
            }
            ViewerUpdate::Kill { local_id } => out.push(Event {
                name: world.name_of(local_id),
                kind: "kill",
                crc: None,
                compress: None,
            }),
            ViewerUpdate::Terse(_) | ViewerUpdate::PrimTerse(_) => {}
        }
    }
    out
}

fn compare(name: &str, step: &Value, world: &Replay, viewers: &[(&str, Vec<Event>)], events: bool) {
    let facts = step["Facts"].as_array().expect("Facts");
    assert_eq!(facts.len(), world.roots.len(), "{name}: the group count");
    let mut want = Vec::new();
    let mut ids = HashMap::new();
    for row in facts {
        let local_id = row["local_id"].as_u64().expect("local_id") as u32;
        let group = row["name"].as_str().expect("a name").to_owned();
        ids.insert(local_id, group.clone());
        want.push(Fact {
            name: group,
            crc: row["pseudo_crc"].as_i64().expect("pseudo_crc") as i32,
            cachable: row["cachable"].as_bool().expect("cachable"),
            selected: row["selected"].as_bool().expect("selected"),
            physics: row["physics"].as_bool().expect("physics"),
            temporary: row["temporary"].as_bool().expect("temporary"),
            attachment: row["attachment_check"].as_bool().expect("attachment_check"),
            mesh: row["mesh"].as_bool().expect("mesh"),
            keyframe: row["keyframe"].as_bool().expect("keyframe"),
            stamped: row["stamped"].as_bool().expect("stamped"),
        });
    }
    let mut got = Vec::new();
    for (known, root) in &world.roots {
        let view = world
            .objects
            .view(*root)
            .unwrap_or_else(|| panic!("{name}: no view of {known}"));
        let part = &view.part;
        let crc = match view.update.as_ref() {
            Ok(stored) => i64::from(stored.crc()) as i32,
            Err(_) => -1,
        };
        got.push(Fact {
            name: known.clone(),
            crc,
            cachable: world.objects.viewer_cachable(*root, NOW),
            selected: world.objects.group_selected_for_test(*root),
            physics: part.flags & PHYSICS != 0,
            temporary: part.flags & TEMPORARY_ON_REZ != 0,
            attachment: part.shape.pcode == 9 && part.shape.state != 0,
            mesh: world.objects.root_has_mesh_flags(*root),
            keyframe: part.keyframe.is_some(),
            stamped: world.objects.changed_ticks_for_test(*root) != 0,
        });
    }
    want.sort_by(|a, b| a.name.cmp(&b.name));
    got.sort_by(|a, b| a.name.cmp(&b.name));
    assert_eq!(got, want, "{name}: the group rows");

    let rows = step["Viewers"].as_array().expect("Viewers");
    for (viewer, sent) in viewers {
        let row = rows
            .iter()
            .find(|entry| entry["Viewer"].as_str() == Some(viewer))
            .unwrap_or_else(|| panic!("{name}: no {viewer} row"));
        let feed = world.feed(viewer);
        assert_eq!(
            feed.handshake_flags(),
            row["Handshake"].as_u64().expect("Handshake") as u32,
            "{name}: the {viewer} handshake"
        );
        let range = row["Range"].as_f64().expect("Range") as f32;
        let distance = world.distance.get();
        assert!(
            (range - (DRAW + distance + 16.0)).abs() < 1.0e-4,
            "{name}: the {viewer} range is {range}, Ferroan culls at {}",
            DRAW + distance + 16.0
        );
        // `GroupsInView` (5923) as the step left it. The recording holds group
        // names and Ferroan holds the root local ids, so both sides are
        // compared by name. This is the set a re-entry reads to decide whether
        // a group is already seen: a Ferroan set left populated hides a
        // missing kill as a group the range still covers, and no event shows
        // it.
        let mut want_in_view: Vec<String> = row["InView"]
            .as_array()
            .expect("InView")
            .iter()
            .map(|name| name.as_str().expect("an in-view name").to_owned())
            .collect();
        let mut got_in_view: Vec<String> = feed
            .in_view_roots()
            .iter()
            .map(|root| world.name_of(*root))
            .collect();
        want_in_view.sort_unstable();
        got_in_view.sort_unstable();
        assert_eq!(
            got_in_view, want_in_view,
            "{name}: the {viewer} holds {got_in_view:?} in view, the C# sender holds {want_in_view:?}"
        );
        if !events {
            continue;
        }
        let expected = csharp_events(row, &ids);
        let (sent_updates, sent_kills) = split_by_path(sent);
        let (cs_updates, cs_kills) = split_by_path(&expected);
        assert_eq!(
            sent_updates,
            cs_updates,
            "{name}: the {viewer} sent {:?}, the C# sender sent {:?}",
            names(&sent_updates),
            names(&cs_updates),
        );
        assert_eq!(
            sent_kills,
            cs_kills,
            "{name}: the {viewer} killed {:?}, the C# sender killed {:?}",
            names(&sent_kills),
            names(&cs_kills),
        );
    }
}

/// Sort one side's queue into the two send paths the pin uses. A kill leaves by
/// `SendKillObject`'s `OutPacket` (2401, 2415–2418) and an update by
/// `SendUDPPacket` (5521, 5582, 5597); `TestLLUDPServer.SendPacket` records the
/// first in `PacketsSent` and does not call the base, while `SendUDPPacket`
/// records and calls it, so the fixture's list is every update followed by every
/// kill. That join is an artifact of the capture and not of the wire, so the two
/// paths are compared in their own order and not across the join.
fn split_by_path(events: &[Event]) -> (Vec<Event>, Vec<Event>) {
    let updates = events
        .iter()
        .filter(|event| event.kind != "kill")
        .cloned()
        .collect();
    let kills = events
        .iter()
        .filter(|event| event.kind == "kill")
        .cloned()
        .collect();
    (updates, kills)
}

fn names(events: &[Event]) -> Vec<(&'static str, &str, Option<u32>)> {
    events
        .iter()
        .map(|event| (event.kind, event.name.as_str(), event.crc))
        .collect()
}

/// The datagrams the C# sender queued, with each local id resolved to the group
/// name the fixture's own rows carry. An unrecognised message id is recorded by
/// the oracle and skipped here, as the module comment says.
fn csharp_events(row: &Value, ids: &HashMap<u32, String>) -> Vec<Event> {
    let mut out = Vec::new();
    for event in row["Events"].as_array().expect("Events") {
        let name_of = |local_id: u32| {
            ids.get(&local_id)
                .cloned()
                .unwrap_or_else(|| format!("#{}", local_id))
        };
        match event["id"].as_u64() {
            Some(14) => {
                for record in event["records"].as_array().expect("records") {
                    out.push(Event {
                        name: name_of(record["local_id"].as_u64().expect("local_id") as u32),
                        kind: "probe",
                        crc: Some(record["crc"].as_u64().expect("crc") as u32),
                        compress: None,
                    });
                }
            }
            Some(13) | Some(12) => {
                let compress = event["id"].as_u64() == Some(13);
                for block in event["blocks"].as_array().expect("blocks") {
                    out.push(Event {
                        name: name_of(block["local_id"].as_u64().expect("local_id") as u32),
                        kind: "full",
                        crc: Some(block["crc"].as_u64().expect("crc") as u32),
                        compress: Some(compress),
                    });
                }
            }
            Some(16) => {
                for id in event["ids"].as_array().expect("ids") {
                    out.push(Event {
                        name: name_of(id.as_u64().expect("an id") as u32),
                        kind: "kill",
                        crc: None,
                        compress: None,
                    });
                }
            }
            _ => {}
        }
    }
    out
}
