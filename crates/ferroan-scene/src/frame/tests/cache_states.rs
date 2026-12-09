// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! Q387: the shared cache, the selection and the stored revision.
//!
//! The eligibility age is driven by a pinned clock, so the five-minute
//! boundary is reached without waiting for it, and the live physical-flag
//! toggle is read through the same predicate the compressed and cached paths
//! use (`SceneObjectGroup.cs` 199–210, `SceneObjectPart.cs` 5024). The
//! handshake reply reaches the feed, which is what decides a re-entry
//! (`LLClientView.cs` 9311–9323, 5945–5969).

use std::sync::Arc;

use uuid::Uuid;

use super::{Inbound, answer, apply, cube, object_scene, open_stored_viewer, pending, pose_at};
use crate::PrimFlagEdit;
use crate::culling;
use crate::terse::ViewerFeed;
use crate::terse::ViewerUpdate;
use crate::viewer_cache::CACHE_CLEAR_TICKS;

/// A base far past the epoch, so an unstamped group is already eligible.
const BASE: i64 = 700_000_000_000;

fn scene_of(group: crate::ObjectGroup) -> super::Scene {
    object_scene(vec![group], culling::settings(true, true, 5000.0, 32.0))
}

fn flags(local_id: u32, use_physics: bool) -> PrimFlagEdit {
    PrimFlagEdit::Flags {
        local_id,
        use_physics,
        temporary: false,
        phantom: false,
        extra: None,
    }
}

/// What the packet writer emits, in arrival order.
fn emitted(feed: &ViewerFeed) -> Vec<(u32, &'static str)> {
    let mut out = Vec::new();
    while let Some(update) = feed.take_update() {
        match update {
            ViewerUpdate::Probe { local_id, .. } => out.push((local_id, "probe")),
            ViewerUpdate::Full { part, .. } => out.push((part.local_id, "full")),
            ViewerUpdate::Kill { local_id } => out.push((local_id, "kill")),
            ViewerUpdate::Terse(_) | ViewerUpdate::PrimTerse(_) => {}
        }
    }
    out
}

#[test]
fn a_pinned_clock_drives_the_five_minute_eligibility() {
    let scene = scene_of(cube(1, [128.0, 128.0, 25.0]));
    let root = scene.objects.root_of_uuid(Uuid::from_u128(1)).unwrap();
    let objects: Arc<crate::stored_scene::StoredScene> = Arc::clone(&scene.objects);
    objects.pin_clock_ticks(BASE);

    // An unedited group has `timeLastChanged` 0, so its age is the whole
    // epoch and it is cachable.
    assert_eq!(objects.changed_ticks_for_test(root), 0);
    assert!(objects.viewer_cachable(root, BASE));

    // The toggle stamps the group at the pinned ticks, not at the wall clock.
    objects.apply_flag_edit(&flags(root, true));
    assert_eq!(objects.changed_ticks_for_test(root), BASE);
    assert!(!objects.viewer_cachable(root, BASE));

    // Just before, at and after the five-minute eligibility. The comparison is
    // strict `>`, so exactly five minutes is still not cachable.
    objects.apply_flag_edit(&flags(root, false));
    assert!(!objects.viewer_cachable(root, BASE + CACHE_CLEAR_TICKS - 1));
    assert!(!objects.viewer_cachable(root, BASE + CACHE_CLEAR_TICKS));
    assert!(objects.viewer_cachable(root, BASE + CACHE_CLEAR_TICKS + 1));
}

#[test]
fn the_live_physical_toggle_leaves_the_group_ineligible_until_the_age_passes() {
    let scene = scene_of(cube(1, [128.0, 128.0, 25.0]));
    let root = scene.objects.root_of_uuid(Uuid::from_u128(1)).unwrap();
    let objects = Arc::clone(&scene.objects);
    objects.pin_clock_ticks(BASE);
    assert!(objects.viewer_cachable(root, BASE));

    // Turning physics on excludes the group at once: `UsesPhysics` is one of
    // the exclusions, and the call also stamps `HasGroupChanged`.
    objects.apply_flag_edit(&flags(root, true));
    assert_eq!(objects.changed_ticks_for_test(root), BASE);
    assert!(!objects.viewer_cachable(root, BASE + CACHE_CLEAR_TICKS + 1));

    // Time passes, then the flag goes back off. That call stamps the group
    // again, so it stays ineligible for another five minutes.
    let later = BASE + CACHE_CLEAR_TICKS + 10;
    objects.pin_clock_ticks(later);
    objects.apply_flag_edit(&flags(root, false));
    assert_eq!(objects.changed_ticks_for_test(root), later);
    assert!(!objects.viewer_cachable(root, later + CACHE_CLEAR_TICKS));
    assert!(objects.viewer_cachable(root, later + CACHE_CLEAR_TICKS + 1));
}

#[test]
fn a_filled_cache_arrival_probes_and_an_empty_cache_arrival_sends_a_full_update() {
    let mut scene = scene_of(cube(1, [128.0, 128.0, 25.0]));
    let root = scene.objects.root_of_uuid(Uuid::from_u128(1)).unwrap();
    Arc::clone(&scene.objects).pin_clock_ticks(BASE);

    let owner = Uuid::from_u128(0xaa);
    let other = Uuid::from_u128(0xca);
    let owner_feed = open_stored_viewer(&mut scene, owner);
    let other_feed = open_stored_viewer(&mut scene, other);

    // `HandlerRegionHandshakeReply` (LLClientView.cs 9311–9323): the region
    // keeps its flags while the object cache is on, and the feed reads them.
    apply(
        Inbound::HandshakeReply {
            agent: owner,
            flags: 0x5,
        },
        &mut scene,
    );
    apply(
        Inbound::HandshakeReply {
            agent: other,
            flags: 0x7,
        },
        &mut scene,
    );
    assert_eq!(owner_feed.handshake_flags(), 0x5);
    assert_eq!(other_feed.handshake_flags(), 0x7);

    let here = pose_at([128.0, 128.0, 25.0]);
    for agent in [owner, other] {
        let (reply, stored) = pending();
        assert!(answer(
            super::Request::Pose {
                agent,
                pose: here,
                owner: Uuid::nil(),
                reply,
            },
            &mut scene,
            None,
            &[],
            0,
            super::no_physics(),
        ));
        stored.blocking_wait().unwrap();
    }

    // Culling on, so `SendInitialData` runs `CheckGroupsInView` and the group
    // enters view. The owner's empty-cache bit is clear, so a cachable group
    // is a probe; the other viewer's is set, so it gets the full update and
    // clears the bit for the next re-entry (5945–5969).
    scene.send_initial_data(owner);
    scene.send_initial_data(other);
    assert_eq!(emitted(&owner_feed), vec![(root, "probe")]);
    assert_eq!(emitted(&other_feed), vec![(root, "full")]);
    assert_eq!(other_feed.handshake_flags(), 0x5);
    assert_eq!(owner_feed.handshake_flags(), 0x5);
}

#[test]
fn the_handshake_reply_stores_nothing_while_the_object_cache_is_off() {
    // `HandlerRegionHandshakeReply` (LLClientView.cs 9316–9319): the field
    // takes `RegionInfo.Flags` only while `m_supportViewerCache` is on and is
    // set to 0 when it is off. A feed no reply has touched holds the `0x7`
    // default, so the 0 after the reply says the reply reached it and stored
    // nothing — which is also what makes `sendProbes` false at 5947 for a
    // region that runs without the cache.
    let mut scene = object_scene(
        vec![cube(1, [128.0, 128.0, 25.0])],
        culling::settings(true, false, 5000.0, 32.0),
    );
    let owner = Uuid::from_u128(0xaa);
    let feed = open_stored_viewer(&mut scene, owner);
    assert_eq!(
        feed.handshake_flags(),
        0x7,
        "a feed no reply has touched holds the default"
    );
    apply(
        Inbound::HandshakeReply {
            agent: owner,
            flags: 0x5,
        },
        &mut scene,
    );
    assert_eq!(feed.handshake_flags(), 0);
}
