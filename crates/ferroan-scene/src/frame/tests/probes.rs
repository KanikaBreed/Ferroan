// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT

//! Arrival probes follow `ScenePresence.SendInitialData` with culling off.
//! `cacheEmpty = (flags & 2) != 0`. A cachable group is `UpdateProbe`. A
//! later `RequestPrim` queues the part's full flags, unless a probe is still
//! waiting (`EntityUpdates.UpdateFromNew` keeps that bit).

use std::sync::Arc;
use std::sync::atomic::Ordering;

use ferroan_config::Config;
use ferroan_types::PERM_ALL_EFFECTIVE;
use uuid::Uuid;

use super::{attach, login, pose_at, reuse, wait_frames};
use crate::entity_queue::{FULL_UPDATE, UPDATE_PROBE};

use crate::terse::{ViewerFeed, ViewerUpdate};
use crate::{ObjectGroup, PhysicsScaleLimits, TerrainFrame};

/// The bot's `0x7`: self appearance, send all cacheable objects, empty cache.
const EMPTY_CACHE: u32 = 0x4 | 0x1 | crate::frame::CACHE_EMPTY;
/// `0x7` with the empty-cache bit clear. This is not a captured Firestorm mask.
const FILLED_CACHE: u32 = 0x4 | 0x1;

fn linkset() -> ObjectGroup {
    let fixture: serde_json::Value = serde_json::from_str(include_str!(
        "../../../../../fixtures/regionstore/objects-xml.json"
    ))
    .unwrap();
    let mut group = crate::from_xml2(fixture["groups"][1]["xml2"].as_str().unwrap()).unwrap();
    assert_eq!(group.parts.len(), 2);
    group.parts[0].pseudo_crc = Some(6510);
    group.parts[0].base_mask = PERM_ALL_EFFECTIVE;
    group.parts[0].owner_mask = PERM_ALL_EFFECTIVE;
    group.parts[1].pseudo_crc = Some(6509);
    group
}

fn cache_off() -> Config {
    Config::parse(
        "[Startup]\nphysics = Jolt\n\n[ClientStack.LindenUDP]\nSupportViewerObjectsCache = false\n",
    )
    .unwrap()
}

fn offered(group: ObjectGroup, flags: u32, cache: bool) -> (TerrainFrame, Uuid, Arc<ViewerFeed>) {
    let groups = Arc::new(vec![group]);
    let frame = if cache {
        TerrainFrame::with_objects(None, groups, None).unwrap()
    } else {
        TerrainFrame::with_object_settings(
            None,
            None,
            groups,
            None,
            PhysicsScaleLimits::default(),
            true,
            false,
            String::new(),
            cache_off(),
        )
        .unwrap()
    };
    let agent = Uuid::from_u128(70);
    let (_id, feed, seeds) = attach(&frame, agent);
    login(&frame, agent, pose_at([128.0, 128.0, 25.0]));
    reuse(&frame, agent);
    frame.handshake_reply(agent, flags).unwrap();
    seeds.store(true, Ordering::Release);
    wait_frames(&frame, 7);
    (frame, agent, feed)
}

#[test]
fn a_filled_cache_probes_cachable_parts_with_the_revised_crc() {
    let (frame, agent, feed) = offered(linkset(), FILLED_CACHE, true);
    feed.begin_update_pass();
    let mut seen = Vec::new();
    while let Some(update) = feed.take_update() {
        match update {
            ViewerUpdate::Probe {
                local_id,
                crc,
                flags,
            } => {
                let view = frame.objects.view(local_id).unwrap();
                let block = view.update.as_ref().as_ref().unwrap().block_for(agent);
                assert_eq!(flags, block.update_flags);
                let revised = block.crc;
                seen.push((local_id, crc, revised));
            }
            ViewerUpdate::Full { .. } => panic!("cachable part was sent in full"),
            ViewerUpdate::Kill { .. } => panic!("a probe arrival does not kill"),
            ViewerUpdate::Terse(_) | ViewerUpdate::PrimTerse(_) => {}
        }
    }
    seen.sort_by_key(|row| row.1);
    assert_eq!(seen.len(), 2);
    // The child keeps 6509. The root's probe uses the same revised CRC as its
    // compressed block, 6511.
    assert_eq!(seen[0].1, 6509);
    assert_eq!(seen[0].2, 6509);
    assert_eq!(seen[1].1, 6511);
    assert_eq!(seen[1].2, 6511);
    let ids = vec![seen[0].0, seen[1].0];
    frame
        .request_objects(agent, ids)
        .unwrap()
        .blocking_wait()
        .unwrap();
    assert_eq!(kinds(&feed), ["full", "full"]);
}

#[test]
fn an_empty_cache_bit_or_a_disabled_region_cache_sends_full_updates() {
    let (_frame, _agent, feed) = offered(linkset(), EMPTY_CACHE, true);
    assert_eq!(kinds(&feed), ["full", "full"]);
    let (_frame, _agent, feed) = offered(linkset(), FILLED_CACHE, false);
    assert_eq!(kinds(&feed), ["full", "full"]);
}

#[test]
fn a_physical_root_stays_full_when_probes_are_on() {
    let mut group = linkset();
    group.parts[0].flags |= 1;
    let (_frame, _agent, feed) = offered(group, FILLED_CACHE, true);
    assert_eq!(kinds(&feed), ["full", "full"]);
}

#[test]
fn a_full_request_while_a_probe_is_queued_stays_a_probe() {
    let frame = TerrainFrame::with_objects(None, Arc::new(vec![linkset()]), None).unwrap();
    let root = frame.stored_groups()[0].parts[0].local_id;
    let feed = frame.new_feed();
    assert!(feed.enqueue_flags(4, root, UPDATE_PROBE));
    assert!(feed.enqueue_flags(4, root, FULL_UPDATE));
    assert!(matches!(
        feed.take_update(),
        Some(ViewerUpdate::Probe { .. })
    ));
    assert!(feed.take_update().is_none());
    assert!(feed.enqueue_flags(4, root, FULL_UPDATE));
    assert!(matches!(
        feed.take_update(),
        Some(ViewerUpdate::Full { .. })
    ));
}

fn kinds(feed: &ViewerFeed) -> Vec<&'static str> {
    let mut out = Vec::new();
    while let Some(update) = feed.take_update() {
        out.push(match update {
            ViewerUpdate::Full { .. } => "full",
            ViewerUpdate::Probe { .. } => "probe",
            ViewerUpdate::Kill { .. } => "kill",
            ViewerUpdate::Terse(_) | ViewerUpdate::PrimTerse(_) => continue,
        });
    }
    out
}
