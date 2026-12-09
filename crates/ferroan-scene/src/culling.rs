// Copyright (c) Contributors, http://opensimulator.org/
// See CONTRIBUTORS.TXT for a full list of copyright holders.
//
// Redistribution and use in source and binary forms, with or without
// modification, are permitted provided that the following conditions are met:
//     * Redistributions of source code must retain the above copyright
//       notice, this list of conditions and the following disclaimer.
//     * Redistributions in binary form must reproduce the above copyright
//       notice, this list of conditions and the following disclaimer in the
//       documentation and/or other materials provided with the distribution.
//     * Neither the name of the OpenSimulator Project nor the
//       names of its contributors may be used to endorse or promote products
//       derived from this software without specific prior written permission.
//
// THIS SOFTWARE IS PROVIDED BY THE DEVELOPERS ``AS IS'' AND ANY
// EXPRESS OR IMPLIED WARRANTIES, INCLUDING, BUT NOT LIMITED TO, THE IMPLIED
// WARRANTIES OF MERCHANTABILITY AND FITNESS FOR A PARTICULAR PURPOSE ARE
// DISCLAIMED. IN NO EVENT SHALL THE CONTRIBUTORS BE LIABLE FOR ANY
// DIRECT, INDIRECT, INCIDENTAL, SPECIAL, EXEMPLARY, OR CONSEQUENTIAL DAMAGES
// (INCLUDING, BUT NOT LIMITED TO, PROCUREMENT OF SUBSTITUTE GOODS OR SERVICES;
// LOSS OF USE, DATA, OR PROFITS; OR BUSINESS INTERRUPTION) HOWEVER CAUSED AND
// ON ANY THEORY OF LIABILITY, WHETHER IN CONTRACT, STRICT LIABILITY, OR TORT
// (INCLUDING NEGLIGENCE OR OTHERWISE) ARISING IN ANY WAY OUT OF THE USE OF THIS
// SOFTWARE, EVEN IF ADVISED OF THE POSSIBILITY OF SUCH DAMAGE.
//
// Ported to Rust for Ferroan from
//   Source/OpenSim.Region.Framework/Scenes/Scene.cs (InterestManagement)
//   Source/OpenSim.Region.Framework/Scenes/SceneObjectGroup.cs
//     (GetBoundsRadius, getCenterOffset)
//   Source/OpenSim.Region.Framework/Scenes/ScenePresence.cs
//     (checkRePrioritization)
//   KanikaBreed/OpenSim-Tranquillity @ c401bceecd1684832ae8ba86a31b5ee01a4ded7b
// Ferroan changes: Copyright (c) 2026 Ferroan contributors,
// SPDX-License-Identifier: GPL-3.0-or-later

//! Distance culling for one viewer.
//!
//! `ObjectsCullingByDistance` defaults to off. The range is the draw distance
//! plus the reprioritization distance plus 16 m, then the group's bounds
//! radius, measured from `getCenterOffset`. A draw change is ignored when
//! both the current and the previous draw are past half the shorter region
//! edge. Sitting avatars and crossing hides are not represented, so those
//! arms stay idle.

/// `Scene.m_minReprioritizationDistance`.
pub(crate) const MIN_REPRIORITIZATION_DISTANCE: f32 = 32.0;
/// Constructor value when `ReprioritizationInterval` is absent (`Scene.cs`
/// 1270). Both regions load `RegionServerDefaults.ini`, which sets 2000.0
/// (line 2756) and `RootReprioritizationDistance = 10.0` (line 2757, clamped
/// to 32). 5000 applies only when the key is absent.
pub(crate) const DEFAULT_REPRIORITIZATION_INTERVAL_MS: f32 = 5000.0;
/// `Scene.m_defaultCullingDrawDistance`. `DefaultDrawDistance` returns this
/// when `ObjectsCullingByDistance` is on (`Scene.cs` 273–278).
pub(crate) const DEFAULT_CULLING_DRAW_DISTANCE: f32 = 16.0;
/// The frame's region edge. A varregion is out of scope.
const REGION_EDGE: u32 = 256;

/// Interest settings read once at startup.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct CullSettings {
    pub enabled: bool,
    pub interval_ms: f32,
    pub distance: f32,
    pub region_x: u32,
    pub region_y: u32,
    /// `LLUDPServer.SupportViewerObjectsCache`. The capture sets it false.
    pub viewer_cache: bool,
}

/// Interest values already parsed by `RegionConfig`. The interval and the
/// distance are not read again here. The two switches are independent, as
/// `LLClientView.cs` 5020–5021 reads them: `doCulling` is
/// `ObjectsCullingByDistance` and `viewerCache` is `SupportViewerObjectsCache`.
/// With both on, a re-entry sends `CancelKill`, plus `UpdateProbe` when the
/// group is cachable (`LLClientView.cs` 5945–5969).
pub(crate) fn settings(
    objects_culling: bool,
    viewer_cache: bool,
    interval_ms: f32,
    distance: f32,
) -> CullSettings {
    CullSettings {
        enabled: objects_culling,
        interval_ms,
        distance,
        region_x: REGION_EDGE,
        region_y: REGION_EDGE,
        viewer_cache,
    }
}

/// `ScenePresence` constructor (`ScenePresence.cs` 1190–1197). A far above
/// 32 is kept, clamped to `MaxDrawDistance`. Anything else, including a
/// login `StartFar` of −1, is `DefaultDrawDistance` (16 while culling is on).
pub(crate) fn kept_far(far: f32) -> f32 {
    if far > 32.0 {
        if far > crate::motion::MAX_DRAW_DISTANCE {
            crate::motion::MAX_DRAW_DISTANCE
        } else {
            far
        }
    } else {
        DEFAULT_CULLING_DRAW_DISTANCE
    }
}

/// True only when the squared distance is greater than the squared limit.
/// A non-finite distance stays in view, as the C# comparison is false.
pub(crate) fn outside(center: [f32; 3], viewer: [f32; 3], radius: f32, range: f32) -> bool {
    let dx = center[0] - viewer[0];
    let dy = center[1] - viewer[1];
    let dz = center[2] - viewer[2];
    let reached = dx * dx + dy * dy + dz * dz;
    let maxview = radius + range;
    reached > maxview * maxview
}

/// `checkRePrioritization`'s draw arm. Both draws past half the shorter edge
/// suppress the draw, and a change must be strictly greater than half the
/// reprioritization distance.
pub(crate) fn draw_change_forces(
    draw: f32,
    last: f32,
    limit: f32,
    size_x: u32,
    size_y: u32,
) -> bool {
    let half = (size_x.min(size_y) as f32) * 0.5;
    if draw > half && last > half {
        false
    } else {
        (draw - last).abs() > 0.5 * limit
    }
}

/// The time gate, then the movement gate. A draw change skips both.
pub(crate) fn reprioritize_due(
    by_draw: bool,
    elapsed_ms: f32,
    interval_ms: f32,
    moved_sq: f32,
    distance: f32,
) -> bool {
    if !by_draw && elapsed_ms < interval_ms {
        return false;
    }
    if !by_draw && moved_sq < distance * distance {
        return false;
    }
    true
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use uuid::Uuid;

    use super::*;
    use crate::entity_queue::ANIMATIONS;
    use crate::prioritizer::PriorityViewer;
    use crate::stored_scene::{
        BoundsPart, PhysicsScaleLimits, StoredScene, bounds_radius_and_center,
    };
    use crate::terse::{AvatarBoard, ViewerFeed, ViewerUpdate};
    use crate::{MATERIAL_OVR, ObjectGroup};

    #[test]
    fn a_non_finite_distance_stays_in_view() {
        assert!(!outside([f32::NAN, 0.0, 0.0], [0.0, 0.0, 0.0], 1.0, 10.0));
        assert!(outside([0.0, 0.0, 0.0], [100.0, 0.0, 0.0], 1.0, 10.0));
        assert!(!outside([0.0, 0.0, 0.0], [10.0, 0.0, 0.0], 1.0, 10.0));
    }

    #[test]
    fn draw_changes_follow_the_half_region_rule() {
        assert!(!draw_change_forces(200.0, 255.0, 32.0, 256, 256));
        // 128 is not past half of 256, so a step from 128 to 32 does force.
        assert!(draw_change_forces(32.0, 128.0, 32.0, 256, 256));
        // Only the new draw is past half the region. The `||` form would suppress it.
        assert!(draw_change_forces(200.0, 32.0, 32.0, 256, 256));
        // Exactly half the distance does not.
        assert!(!draw_change_forces(48.0, 32.0, 32.0, 256, 256));
        assert!(draw_change_forces(64.0, 32.0, 32.0, 256, 256));
        assert!(!draw_change_forces(f32::NAN, 32.0, 32.0, 256, 256));
    }

    #[test]
    fn time_and_distance_gates_skip_a_draw_change() {
        assert!(!reprioritize_due(false, 4999.0, 5000.0, 10_000.0, 32.0));
        assert!(!reprioritize_due(false, 5000.0, 5000.0, 1023.0, 32.0));
        assert!(reprioritize_due(false, 5000.0, 5000.0, 1024.0, 32.0));
        assert!(reprioritize_due(true, 0.0, 5000.0, 0.0, 32.0));
    }

    #[test]
    fn bounds_average_the_child_offset_and_rotate_it() {
        let root = BoundsPart {
            offset: [0.0, 0.0, 0.0],
            scale: [2.0, 0.0, 0.0],
            root: true,
        };
        let child = BoundsPart {
            offset: [3.0, 0.0, 0.0],
            scale: [0.0, 2.0, 0.0],
            root: false,
        };
        let (radius, center) =
            bounds_radius_and_center([10.0, 20.0, 30.0], [0.0, 0.0, 0.0, 1.0], &[root, child]);
        assert!((radius - 4.0).abs() < 1.0e-5);
        assert!((center[0] - 11.5).abs() < 1.0e-5);
        assert_eq!(center[1], 20.0);
        assert_eq!(center[2], 30.0);

        let quarter = std::f32::consts::FRAC_1_SQRT_2;
        let (radius, turned) = bounds_radius_and_center(
            [10.0, 20.0, 30.0],
            [0.0, 0.0, quarter, quarter],
            &[
                BoundsPart {
                    offset: [0.0; 3],
                    scale: [2.0, 0.0, 0.0],
                    root: true,
                },
                BoundsPart {
                    offset: [3.0, 0.0, 0.0],
                    scale: [0.0, 2.0, 0.0],
                    root: false,
                },
            ],
        );
        assert!((radius - 4.0).abs() < 1.0e-5);
        assert!((turned[0] - 10.0).abs() < 1.0e-4);
        assert!((turned[1] - 21.5).abs() < 1.0e-4);
        assert!((turned[2] - 30.0).abs() < 1.0e-4);
    }

    #[test]
    fn interest_settings_come_from_the_region_and_the_cache_does_not_cull_nothing() {
        let defaults = settings(false, true, 5000.0, 32.0);
        assert!(!defaults.enabled);
        assert_eq!(defaults.interval_ms, 5000.0);
        assert_eq!(defaults.distance, 32.0);
        assert!(defaults.viewer_cache);

        let on = settings(true, false, 2000.0, 32.0);
        assert!(on.enabled);
        assert_eq!(on.interval_ms, 2000.0);
        assert!(!on.viewer_cache);

        // `LLClientView.cs` 5020–5021 reads the two switches apart, so a
        // region with both on culls and re-enters through a probe.
        let cached = settings(true, true, 2000.0, 32.0);
        assert!(cached.enabled, "the viewer cache leaves culling on");
        assert!(cached.viewer_cache);
    }

    #[test]
    fn a_hop_keeps_its_far_only_above_32_metres() {
        assert_eq!(kept_far(-1.0), 16.0);
        assert_eq!(kept_far(32.0), 16.0);
        assert_eq!(kept_far(32.1), 32.1);
        assert_eq!(kept_far(200.0), 200.0);
        assert_eq!(kept_far(600.0), 512.0);
        assert_eq!(kept_far(f32::NAN), 16.0);
    }

    fn group_at(uuid: u128, position: [f32; 3]) -> ObjectGroup {
        let mut part = crate::xml::blank_part();
        part.uuid = Uuid::from_u128(uuid);
        part.group_position = position;
        part.shape.pcode = 9;
        part.shape.scale = [1.0, 1.0, 1.0];
        part.shape.state = 0;
        ObjectGroup {
            from_item_id: Uuid::nil(),
            rez_parameter: None,
            parts: vec![part],
        }
    }

    fn feed_of(enabled: bool, cache: bool) -> (Arc<StoredScene>, ViewerFeed) {
        let mut next = 1u32;
        let stored = StoredScene::admit(
            Arc::new(vec![
                group_at(1, [128.0, 128.0, 25.0]),
                group_at(2, [10.0, 10.0, 25.0]),
            ]),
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
        let objects = Arc::new(stored);
        let feed = ViewerFeed::with_objects(AvatarBoard::default(), Arc::clone(&objects));
        feed.configure_culling(CullSettings {
            enabled,
            interval_ms: 5000.0,
            distance: 32.0,
            region_x: 256,
            region_y: 256,
            viewer_cache: cache,
        });
        (objects, feed)
    }

    fn looker(position: [f32; 3]) -> PriorityViewer {
        PriorityViewer {
            agent_id: Uuid::nil(),
            position: Some(position),
            sitting_on: None,
        }
    }

    fn wave(feed: &ViewerFeed) -> (Vec<u32>, Vec<(u32, u32)>) {
        let mut kills = Vec::new();
        let mut fulls = Vec::new();
        while let Some(update) = feed.take_update() {
            match update {
                ViewerUpdate::Kill { local_id } => kills.push(local_id),
                ViewerUpdate::Full { queued, part, .. } => {
                    fulls.push((part.local_id, queued.flags))
                }
                ViewerUpdate::Probe { .. }
                | ViewerUpdate::Terse(_)
                | ViewerUpdate::PrimTerse(_) => {}
            }
        }
        (kills, fulls)
    }

    /// First wave, then the deferred `CancelKill` wave.
    fn drain(feed: &ViewerFeed) -> (Vec<u32>, Vec<(u32, u32)>) {
        feed.begin_update_pass();
        let (mut kills, mut fulls) = wave(feed);
        feed.finish_update_pass();
        let (more_kills, more_fulls) = wave(feed);
        kills.extend(more_kills);
        fulls.extend(more_fulls);
        (kills, fulls)
    }

    fn feed_for(
        groups: Vec<ObjectGroup>,
        enabled: bool,
        cache: bool,
    ) -> (Arc<StoredScene>, ViewerFeed) {
        let mut next = 1u32;
        let stored = StoredScene::admit(
            Arc::new(groups),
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
        let objects = Arc::new(stored);
        let feed = ViewerFeed::with_objects(AvatarBoard::default(), Arc::clone(&objects));
        feed.configure_culling(CullSettings {
            enabled,
            interval_ms: 5000.0,
            distance: 32.0,
            region_x: 256,
            region_y: 256,
            viewer_cache: cache,
        });
        (objects, feed)
    }

    fn linkset(root: u128, child: u128, position: [f32; 3]) -> ObjectGroup {
        let mut root_part = crate::xml::blank_part();
        root_part.uuid = Uuid::from_u128(root);
        root_part.group_position = position;
        root_part.shape.pcode = 9;
        root_part.shape.scale = [1.0, 1.0, 1.0];
        root_part.link_num = 1;
        let mut child_part = crate::xml::blank_part();
        child_part.uuid = Uuid::from_u128(child);
        child_part.group_position = position;
        child_part.offset = [0.5, 0.0, 0.0];
        child_part.shape.pcode = 9;
        child_part.shape.scale = [1.0, 1.0, 1.0];
        child_part.link_num = 2;
        ObjectGroup {
            from_item_id: Uuid::nil(),
            rez_parameter: None,
            parts: vec![root_part, child_part],
        }
    }

    #[test]
    fn an_update_outside_the_range_is_dropped_and_a_return_is_a_full_send() {
        let (objects, feed) = feed_of(true, false);
        let near = objects.root_of_uuid(Uuid::from_u128(1)).unwrap();
        let far = objects.root_of_uuid(Uuid::from_u128(2)).unwrap();
        let here = [128.0, 128.0, 25.0];
        feed.publish_pose(here, 32.0);
        feed.offer_stored_parts(&looker(here), false);
        feed.begin_update_pass();
        let (kills, fulls) = wave(&feed);
        assert!(kills.is_empty());
        assert!(
            fulls.is_empty(),
            "a re-entry is queued after the pass, not during it"
        );
        feed.finish_update_pass();
        let (kills, fulls) = wave(&feed);
        assert!(kills.is_empty());
        assert_eq!(fulls.len(), 1);
        assert_eq!(fulls[0].0, near);
        assert_eq!(fulls[0].1 & MATERIAL_OVR, 0);
        assert_ne!(fulls[0].1 & ANIMATIONS, 0);

        let away = [10.0, 10.0, 25.0];
        feed.publish_pose(away, 32.0);
        feed.check_groups_in_view(&looker(away), 0, 32.0);
        let (kills, fulls) = drain(&feed);
        assert_eq!(kills, vec![near]);
        assert_eq!(fulls.len(), 1);
        assert_eq!(fulls[0].0, far);
        assert_eq!(fulls[0].1 & MATERIAL_OVR, 0);
    }

    #[test]
    fn culling_off_still_offers_every_part() {
        let (objects, feed) = feed_of(false, true);
        let near = objects.root_of_uuid(Uuid::from_u128(1)).unwrap();
        let far = objects.root_of_uuid(Uuid::from_u128(2)).unwrap();
        let here = [128.0, 128.0, 25.0];
        feed.publish_pose(here, 32.0);
        feed.offer_stored_parts(&looker(here), false);
        feed.check_groups_in_view(&looker(here), 0, 32.0);
        let (kills, fulls) = drain(&feed);
        assert!(kills.is_empty());
        assert_eq!(
            fulls.iter().map(|(id, _)| *id).collect::<Vec<_>>(),
            vec![near, far]
        );
    }

    /// What the packet writer emits, in arrival order: a probe, a full update
    /// or a kill, each with its local id.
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

    /// A group whose root carries the physics flag. `IsViewerCachable` reads
    /// `UsesPhysics` (`SceneObjectGroup.cs` 204 and 510–514), so it is never
    /// cachable and its re-entry is a fresh update.
    fn physical_group(uuid: u128, position: [f32; 3]) -> ObjectGroup {
        let mut group = group_at(uuid, position);
        group.parts[0].flags |= 1;
        group
    }

    #[test]
    fn a_cache_on_reentry_probes_a_cachable_group_and_sends_the_physical_one_in_full() {
        // `sendProbes` needs the region cache on and the viewer's empty-cache
        // bit clear (`LLClientView.cs` 5947).
        let (objects, feed) = feed_for(
            vec![
                group_at(1, [128.0, 128.0, 25.0]),
                physical_group(2, [10.0, 10.0, 25.0]),
            ],
            true,
            true,
        );
        feed.set_handshake_flags(0x5);
        let near = objects.root_of_uuid(Uuid::from_u128(1)).unwrap();
        let far = objects.root_of_uuid(Uuid::from_u128(2)).unwrap();
        let here = [128.0, 128.0, 25.0];
        feed.publish_pose(here, 32.0);
        feed.check_groups_in_view(&looker(here), 0, 32.0);
        assert_eq!(emitted(&feed), vec![(near, "probe")]);
        assert_eq!(
            feed.handshake_flags(),
            0x5,
            "a probe re-entry keeps the bit clear"
        );

        // The physical group is 167 m away, so this step kills the first and
        // brings the second in as a fresh update (5925–5943, 5945–5969).
        let away = [10.0, 10.0, 25.0];
        feed.publish_pose(away, 32.0);
        feed.check_groups_in_view(&looker(away), 0, 32.0);
        let seen = emitted(&feed);
        assert!(seen.contains(&(near, "kill")), "{seen:?}");
        assert!(seen.contains(&(far, "full")), "{seen:?}");
        assert!(!seen.iter().any(|(_, kind)| *kind == "probe"), "{seen:?}");
    }

    #[test]
    fn an_empty_cache_reentry_sends_full_and_clears_the_bit_for_the_next_one() {
        let (objects, feed) = feed_for(vec![group_at(1, [128.0, 128.0, 25.0])], true, true);
        // `0x7` has the empty-cache bit set, so the first re-entry is a fresh
        // update and clears bit 2 (5960–5967). The next one probes.
        feed.set_handshake_flags(0x7);
        let near = objects.root_of_uuid(Uuid::from_u128(1)).unwrap();
        let here = [128.0, 128.0, 25.0];
        feed.publish_pose(here, 32.0);
        feed.check_groups_in_view(&looker(here), 0, 32.0);
        assert_eq!(emitted(&feed), vec![(near, "full")]);
        assert_eq!(feed.handshake_flags(), 0x5);

        let away = [10.0, 10.0, 25.0];
        feed.publish_pose(away, 32.0);
        feed.check_groups_in_view(&looker(away), 0, 32.0);
        assert_eq!(emitted(&feed), vec![(near, "kill")]);
        feed.publish_pose(here, 32.0);
        feed.check_groups_in_view(&looker(here), 0, 32.0);
        assert_eq!(emitted(&feed), vec![(near, "probe")]);
    }

    #[test]
    fn a_cache_off_reentry_still_sends_the_full_update() {
        let (objects, feed) = feed_for(vec![group_at(1, [128.0, 128.0, 25.0])], true, false);
        let near = objects.root_of_uuid(Uuid::from_u128(1)).unwrap();
        let here = [128.0, 128.0, 25.0];
        feed.publish_pose(here, 32.0);
        feed.check_groups_in_view(&looker(here), 0, 32.0);
        assert_eq!(emitted(&feed), vec![(near, "full")]);
    }

    #[test]
    fn a_group_the_update_loop_collects_is_readmitted_with_a_probe() {
        // The other door at 5795–5807. A group the update loop collects is
        // marked in view and each part is queued `CancelKill`, plus
        // `UpdateProbe` for a cachable group under `viewerCache` (5802–5803).
        // The viewer has not run `CheckGroupsInView`, so the group is inside
        // the range and out of view when the pass dequeues it, which is the one
        // state that collects it (5160–5178) rather than delivering it.
        let (objects, feed) = feed_for(vec![group_at(1, [128.0, 128.0, 25.0])], true, true);
        feed.set_handshake_flags(0x5);
        let root = objects.root_of_uuid(Uuid::from_u128(1)).unwrap();
        let here = [128.0, 128.0, 25.0];
        feed.publish_pose(here, 32.0);
        assert!(
            feed.enqueue_flags(4, root, crate::entity_queue::FULL_UPDATE),
            "the queue refused the group"
        );

        feed.begin_update_pass();
        assert_eq!(
            emitted(&feed),
            Vec::new(),
            "out of view, so the pass culls the update"
        );
        feed.finish_update_pass();
        assert_eq!(
            emitted(&feed),
            vec![(root, "probe")],
            "cachable, so 5802–5803 re-admits it with the probe"
        );

        // In view now, so the same word is a full update and not a probe.
        assert!(feed.enqueue_flags(4, root, crate::entity_queue::FULL_UPDATE));
        feed.begin_update_pass();
        assert_eq!(emitted(&feed), vec![(root, "full")]);
    }

    #[test]
    fn a_probe_of_a_group_inside_the_range_is_delivered_and_not_collected() {
        // `LLClientView.cs` 5175. The distance branch collects a group that is
        // out of view and inside the range, and frees the update only when the
        // cache is off or the word carries no `UpdateProbe`; with the cache on
        // and the bit set it falls through to 5184, which collects it into
        // `objectUpdateProbes`. So the probe reaches the viewer and the group is
        // not marked as needing a full update, and the pass queues nothing for
        // it afterwards.
        let (objects, feed) = feed_for(vec![group_at(1, [128.0, 128.0, 25.0])], true, true);
        feed.set_handshake_flags(0x5);
        let root = objects.root_of_uuid(Uuid::from_u128(1)).unwrap();
        let here = [128.0, 128.0, 25.0];
        feed.publish_pose(here, 32.0);
        assert!(
            feed.enqueue_flags(
                4,
                root,
                crate::entity_queue::CANCEL_KILL | crate::entity_queue::UPDATE_PROBE,
            ),
            "the queue refused the group"
        );

        feed.begin_update_pass();
        assert_eq!(
            emitted(&feed),
            vec![(root, "probe")],
            "5175 delivers the probe"
        );
        feed.finish_update_pass();
        assert_eq!(
            emitted(&feed),
            Vec::new(),
            "a delivered probe is not collected into GroupsNeedFullUpdate"
        );
    }

    #[test]
    fn a_reentry_uses_the_viewers_own_looker() {
        let (objects, feed) = feed_of(true, false);
        let near = objects.root_of_uuid(Uuid::from_u128(1)).unwrap();
        feed.set_viewer(Uuid::from_u128(1));
        let here = [128.0, 128.0, 25.0];
        feed.publish_pose(here, 32.0);
        feed.offer_stored_parts(&looker(here), false);
        feed.begin_update_pass();
        assert!(wave(&feed).1.is_empty());
        feed.finish_update_pass();
        let Some(ViewerUpdate::Full { queued, .. }) = feed.take_update() else {
            panic!("the re-entry was not queued");
        };
        assert_eq!(queued.local_id, near);
        assert_eq!(queued.priority, 0);
    }

    #[test]
    fn the_range_edge_keeps_equality_and_the_bounds_radius() {
        let radius = 0.5 * 3.0f32.sqrt();
        let range = 32.0 + 32.0 + 16.0;
        let base = 200.0;
        let (objects, feed) = feed_for(
            vec![
                group_at(1, [base, 0.0, 25.0]),
                group_at(2, [base - (radius - 0.4), 0.0, 25.0]),
                group_at(3, [base + 0.25, 0.0, 25.0]),
            ],
            true,
            false,
        );
        let equal_id = objects.root_of_uuid(Uuid::from_u128(1)).unwrap();
        let between_id = objects.root_of_uuid(Uuid::from_u128(2)).unwrap();
        let outside_id = objects.root_of_uuid(Uuid::from_u128(3)).unwrap();
        let equal = objects.group_span(equal_id).unwrap();
        let viewer = [
            equal.center[0] - (equal.radius + range),
            equal.center[1],
            equal.center[2],
        ];
        assert!(!outside(equal.center, viewer, equal.radius, range));
        let between = objects.group_span(between_id).unwrap();
        assert!(!outside(between.center, viewer, between.radius, range));
        // Dropping the bounds radius would put this center outside the range.
        assert!(outside(between.center, viewer, 0.0, range));
        let gone = objects.group_span(outside_id).unwrap();
        assert!(outside(gone.center, viewer, gone.radius, range));
        feed.publish_pose(viewer, 32.0);
        feed.check_groups_in_view(&looker(viewer), 0, 32.0);
        let (kills, fulls) = drain(&feed);
        assert!(kills.is_empty());
        let sent: Vec<u32> = fulls.iter().map(|(id, _)| *id).collect();
        assert!(sent.contains(&equal_id));
        assert!(sent.contains(&between_id));
        assert!(!sent.contains(&outside_id));
    }

    #[test]
    fn a_group_at_70_metres_stays_and_one_just_past_the_range_leaves() {
        let (objects, feed) = feed_for(
            vec![
                group_at(1, [70.0, 0.0, 25.0]),
                group_at(2, [81.0, 0.0, 25.0]),
            ],
            true,
            false,
        );
        let near = objects.root_of_uuid(Uuid::from_u128(1)).unwrap();
        let far = objects.root_of_uuid(Uuid::from_u128(2)).unwrap();
        let here = [0.0, 0.0, 25.0];
        feed.publish_pose(here, 32.0);
        feed.check_groups_in_view(&looker(here), 0, 32.0);
        let (_, fulls) = drain(&feed);
        assert_eq!(
            fulls.iter().map(|(id, _)| *id).collect::<Vec<_>>(),
            vec![near]
        );
        feed.publish_pose([400.0, 0.0, 25.0], 32.0);
        feed.check_groups_in_view(&looker([400.0, 0.0, 25.0]), 0, 32.0);
        let _ = drain(&feed);

        feed.publish_pose(here, 32.0);
        feed.offer_stored_parts(&looker(here), false);
        feed.begin_update_pass();
        assert!(wave(&feed).1.is_empty());
        feed.finish_update_pass();
        let (_, fulls) = wave(&feed);
        assert_eq!(
            fulls.iter().map(|(id, _)| *id).collect::<Vec<_>>(),
            vec![near]
        );
        assert!(!fulls.iter().any(|(id, _)| *id == far));
    }

    #[test]
    fn a_second_check_does_not_resend_groups_already_in_view() {
        let (objects, feed) = feed_of(true, false);
        let near = objects.root_of_uuid(Uuid::from_u128(1)).unwrap();
        let here = [128.0, 128.0, 25.0];
        feed.publish_pose(here, 32.0);
        feed.check_groups_in_view(&looker(here), 0, 32.0);
        let (_, fulls) = drain(&feed);
        assert_eq!(
            fulls.iter().map(|(id, _)| *id).collect::<Vec<_>>(),
            vec![near]
        );
        feed.check_groups_in_view(&looker(here), 0, 32.0);
        let (kills, fulls) = drain(&feed);
        assert!(kills.is_empty());
        assert!(fulls.is_empty());
    }

    #[test]
    fn a_child_queued_before_its_roots_kill_is_not_sent() {
        let (objects, feed) = feed_for(vec![linkset(1, 2, [128.0, 128.0, 25.0])], true, false);
        let root = objects.root_of_uuid(Uuid::from_u128(1)).unwrap();
        let here = [128.0, 128.0, 25.0];
        feed.publish_pose(here, 32.0);
        feed.check_groups_in_view(&looker(here), 0, 32.0);
        let away = [10.0, 10.0, 25.0];
        feed.publish_pose(away, 32.0);
        feed.check_groups_in_view(&looker(away), 0, 32.0);
        let (kills, fulls) = drain(&feed);
        assert_eq!(kills, vec![root]);
        assert!(fulls.is_empty());
    }

    #[test]
    fn two_kills_leave_nearer_first_when_the_farther_was_enqueued_first() {
        let (objects, feed) = feed_for(
            vec![
                group_at(1, [200.0, 0.0, 25.0]),
                group_at(2, [100.0, 0.0, 25.0]),
            ],
            true,
            false,
        );
        let far = objects.root_of_uuid(Uuid::from_u128(1)).unwrap();
        let near = objects.root_of_uuid(Uuid::from_u128(2)).unwrap();
        let origin = [0.0, 0.0, 25.0];
        // The farther root is admitted first, so the kill walk enqueues it first.
        // Nothing is dequeued in between, so the queue cursor is still at the start.
        feed.publish_pose(origin, 512.0);
        feed.check_groups_in_view(&looker(origin), 0, 512.0);
        feed.publish_pose(origin, 32.0);
        feed.check_groups_in_view(&looker(origin), 0, 32.0);
        let (kills, fulls) = drain(&feed);
        assert!(fulls.is_empty());
        assert_eq!(kills, vec![near, far]);
    }

    #[test]
    fn ten_thousand_groups_cull_from_the_admission_index() {
        // The index is one span per group. A clock here is flaky in debug;
        // the old walk of every part for every group was the quadratic cost.
        let mut groups = Vec::with_capacity(10_000);
        for n in 0..10_000u32 {
            let position = if n == 0 {
                [128.0, 128.0, 25.0]
            } else {
                [10.0, 10.0, 25.0]
            };
            groups.push(group_at(u128::from(n + 1), position));
        }
        let (objects, feed) = feed_for(groups, true, false);
        let near = objects.root_of_uuid(Uuid::from_u128(1)).unwrap();
        let here = [128.0, 128.0, 25.0];
        feed.publish_pose(here, 32.0);
        feed.check_groups_in_view(&looker(here), 0, 32.0);
        let (kills, fulls) = drain(&feed);
        assert!(kills.is_empty());
        assert_eq!(
            fulls.iter().map(|(id, _)| *id).collect::<Vec<_>>(),
            vec![near]
        );
    }
}
