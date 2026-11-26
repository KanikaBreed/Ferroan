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

use ferroan_config::Config;

use crate::motion::rotate_by_quat;
use crate::stored_scene::CullGroup;

/// `Scene.m_minReprioritizationDistance`.
pub(crate) const MIN_REPRIORITIZATION_DISTANCE: f32 = 32.0;
/// Constructor value. The harness ini omits the key, so this is the value
/// `GetFloat` keeps (`Scene.cs` 1270 and 1195–1196).
pub(crate) const DEFAULT_REPRIORITIZATION_INTERVAL_MS: f32 = 5000.0;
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

/// `[InterestManagement]` and `[ClientStack.LindenUDP]`. A missing or
/// unreadable value keeps the constructor default. A bad key does not stop
/// the frame.
pub(crate) fn interest_from(config: &Config) -> CullSettings {
    let mut distance = finite_or(
        config,
        "InterestManagement",
        "RootReprioritizationDistance",
        MIN_REPRIORITIZATION_DISTANCE,
    );
    if distance < MIN_REPRIORITIZATION_DISTANCE {
        distance = MIN_REPRIORITIZATION_DISTANCE;
    }
    CullSettings {
        enabled: bool_or(
            config,
            "InterestManagement",
            "ObjectsCullingByDistance",
            false,
        ),
        interval_ms: finite_or(
            config,
            "InterestManagement",
            "ReprioritizationInterval",
            DEFAULT_REPRIORITIZATION_INTERVAL_MS,
        ),
        distance,
        region_x: REGION_EDGE,
        region_y: REGION_EDGE,
        viewer_cache: bool_or(
            config,
            "ClientStack.LindenUDP",
            "SupportViewerObjectsCache",
            true,
        ),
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

/// One part of `GetBoundsRadius`: offset, scale, and whether it is the root.
pub(crate) struct BoundsPart {
    pub offset: [f32; 3],
    pub scale: [f32; 3],
    pub root: bool,
}

/// `GetBoundsRadius` and `getCenterOffset`. The root contributes nothing to
/// the offset sum and still counts in the average. The center is the root
/// position plus that offset rotated by the root rotation.
pub(crate) fn bounds_radius_and_center(
    root_position: [f32; 3],
    root_rotation: [f32; 4],
    parts: &[BoundsPart],
) -> (f32, [f32; 3]) {
    let mut radius = 0.0f32;
    let mut offset = [0.0f32; 3];
    for part in parts {
        let mut part_r = 0.5 * length3(part.scale);
        if !part.root {
            part_r += length3(part.offset);
            offset[0] += part.offset[0];
            offset[1] += part.offset[1];
            offset[2] += part.offset[2];
        }
        if part_r > radius {
            radius = part_r;
        }
    }
    if parts.len() > 1 {
        let count = parts.len() as f32;
        offset[0] /= count;
        offset[1] /= count;
        offset[2] /= count;
    }
    let rotated = rotate_by_quat(offset, root_rotation);
    (
        radius,
        [
            root_position[0] + rotated[0],
            root_position[1] + rotated[1],
            root_position[2] + rotated[2],
        ],
    )
}

pub(crate) fn bounds_of(group: &CullGroup) -> (f32, [f32; 3]) {
    let parts: Vec<BoundsPart> = group
        .members
        .iter()
        .map(|member| BoundsPart {
            offset: member.offset,
            scale: member.scale,
            root: member.is_root,
        })
        .collect();
    bounds_radius_and_center(group.group_position, group.root_rotation, &parts)
}

fn length3(value: [f32; 3]) -> f32 {
    (value[0] * value[0] + value[1] * value[1] + value[2] * value[2]).sqrt()
}

fn bool_or(config: &Config, section: &str, key: &str, default: bool) -> bool {
    match config
        .get(section, key)
        .map(|text| text.trim().to_ascii_lowercase())
        .as_deref()
    {
        Some("true") => true,
        Some("false") => false,
        _ => default,
    }
}

fn finite_or(config: &Config, section: &str, key: &str, default: f32) -> f32 {
    let Some(text) = config.get(section, key) else {
        return default;
    };
    match text.trim().parse::<f32>() {
        Ok(value) if value.is_finite() => value,
        _ => default,
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use uuid::Uuid;

    use super::*;
    use crate::entity_queue::ANIMATIONS;
    use crate::prioritizer::PriorityViewer;
    use crate::stored_scene::{PhysicsScaleLimits, StoredScene};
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
    fn interest_keys_keep_the_constructor_defaults() {
        let config = Config::parse("[Startup]\nphysics = Jolt\n").unwrap();
        let settings = interest_from(&config);
        assert!(!settings.enabled);
        assert_eq!(settings.interval_ms, 5000.0);
        assert_eq!(settings.distance, 32.0);
        assert!(settings.viewer_cache);

        let config = Config::parse(
            "[InterestManagement]\nObjectsCullingByDistance = true\nReprioritizationInterval = 2500\nRootReprioritizationDistance = 16\n[ClientStack.LindenUDP]\nSupportViewerObjectsCache = false\n",
        )
        .unwrap();
        let settings = interest_from(&config);
        assert!(settings.enabled);
        assert_eq!(settings.interval_ms, 2500.0);
        assert_eq!(settings.distance, 32.0);
        assert!(!settings.viewer_cache);

        let config = Config::parse(
            "[InterestManagement]\nObjectsCullingByDistance = maybe\nReprioritizationInterval = no\nRootReprioritizationDistance = nan\n",
        )
        .unwrap();
        let settings = interest_from(&config);
        assert!(!settings.enabled);
        assert_eq!(settings.interval_ms, 5000.0);
        assert_eq!(settings.distance, 32.0);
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

    fn drain(feed: &ViewerFeed) -> (Vec<u32>, Vec<(u32, u32)>) {
        feed.begin_update_pass();
        let mut kills = Vec::new();
        let mut fulls = Vec::new();
        while let Some(update) = feed.take_update() {
            match update {
                ViewerUpdate::Kill { local_id } => kills.push(local_id),
                ViewerUpdate::Full { queued, part, .. } => {
                    fulls.push((part.local_id, queued.flags))
                }
                ViewerUpdate::Terse(_) => {}
            }
        }
        (kills, fulls)
    }

    #[test]
    fn an_update_outside_the_range_is_dropped_and_a_return_is_a_full_send() {
        let (objects, feed) = feed_of(true, false);
        let near = objects.root_of_uuid(Uuid::from_u128(1)).unwrap();
        let far = objects.root_of_uuid(Uuid::from_u128(2)).unwrap();
        let here = [128.0, 128.0, 25.0];
        feed.publish_pose(here, 32.0);
        feed.offer_stored_parts(&looker(here));
        let (kills, fulls) = drain(&feed);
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
        feed.offer_stored_parts(&looker(here));
        feed.check_groups_in_view(&looker(here), 0, 32.0);
        let (kills, fulls) = drain(&feed);
        assert!(kills.is_empty());
        assert_eq!(
            fulls.iter().map(|(id, _)| *id).collect::<Vec<_>>(),
            vec![near, far]
        );
    }

    #[test]
    fn a_cache_on_reentry_does_not_send_the_full_update() {
        let (objects, feed) = feed_of(true, true);
        let near = objects.root_of_uuid(Uuid::from_u128(1)).unwrap();
        let far = objects.root_of_uuid(Uuid::from_u128(2)).unwrap();
        let here = [128.0, 128.0, 25.0];
        feed.publish_pose(here, 32.0);
        feed.check_groups_in_view(&looker(here), 0, 32.0);
        let (kills, fulls) = drain(&feed);
        assert!(kills.is_empty());
        assert_eq!(fulls.len(), 1);
        assert_eq!(fulls[0].0, near);

        let away = [10.0, 10.0, 25.0];
        feed.publish_pose(away, 32.0);
        feed.check_groups_in_view(&looker(away), 0, 32.0);
        let (kills, fulls) = drain(&feed);
        assert_eq!(kills, vec![near]);
        assert!(
            fulls.iter().all(|(id, _)| *id != far),
            "a probe re-entry must not become a full update"
        );
    }
}
