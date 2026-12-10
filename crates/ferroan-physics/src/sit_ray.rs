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
// Ubit Umarov 2012
//
// Adapted 2026 by Legion Builds: ubODE's ODESitAvatar
// (OpenSim.Region.PhysicsModules.ubODE/ODESitAvatar.cs), the sit on a part
// with no sit target, for the Jolt module. The rules and constants are ubODE's,
// line for line. What changed: the part's pose is read from the Jolt part
// instead of the ODE geometry, its rays go through JoltScene.RaycastActor
// (Jolt's ray cast against that part's body alone), the sphere rule is taken
// for a part Jolt cooks as a native sphere, and the class takes a JoltScene.
//
// Ported to Rust for Ferroan from
//   Source/OpenSim.Region.PhysicsModules.Jolt/JoltSitAvatar.cs (39-348)
//   Source/OpenSim.Region.PhysicsModules.SharedBase/PhysicsScene.cs
//     (`SitAvatarCallback` 39, `RayFilterFlags` 45-72, `ContactResult` 80-86)
//   Source/OpenSim.Region.Framework/Scenes/ScenePresence.cs (`PhysicsSit`
//     3673-3698, `PhysicsSitResponse` 3716-3740)
//   KanikaBreed/OpenSim-Tranquillity @ 41f18f983bb2bfc82e033fed410d361ba57d5aa4,
//     and ScenePresence.cs at OpenSim-NGC/OpenSim-Tranquillity @
//     7dbaf74dd6d4c520d31875b7e37a31fade29323a (Pin10, the reference pin for
//     core files); the cited code is identical at the two pins.
// The Sit computation transcribes `JoltSitAvatar.cs` and remains available
// under that file's OpenSimulator notice; the callback's delegate and the
// filter flags remain available under BSD-3-Clause; the cast entry it composes
// is `ray_casts.rs`'s port of `JoltScene.cs`. Both form part of Ferroan's
// MIT-licensed work.
// Ferroan changes: Copyright (c) 2026 Ferroan contributors.
// SPDX-License-Identifier: BSD-3-Clause

//! The untargeted sit ray and its callback statuses (P3.25).
//!
//! Where an avatar sits on a part with no sit target is worked out off the
//! surface the viewer's click points at, seen from the camera
//! (`JoltSitAvatar.cs` 39–44). [`sit`] transcribes `Sit` (68–348) line for
//! line: the camera ray to `geopos + offset`, lengthened by 30 m because the
//! focal point may be far (85–101), the sphere rule for the part Jolt cooks as
//! its native sphere (120–165), the downward-face refusal (167–173), the
//! six-ray edge walk for a face below 0.5 of upright (190–236), the wide top's
//! four azimuths and its status-3 answer when no edge is within reach (238–
//! 328), and the seat off the edge (330–347). Every ray goes through
//! [`crate::ray_casts::raycast_actor`], the port of `RaycastActor` (P3.17b),
//! against the part's body alone — a welded child's cast on its root's
//! compound keeps the child's own sub-shape (P3.25's resolution, pinned by
//! `fixtures/jolt-record/sit-ray.txt`).
//!
//! The answer is what the callback core passes (`PhysicsSitResponse`,
//! `ScenePresence.cs` 3716–3740 at Pin10): status below zero ignore, zero no
//! suitable surface (core sends its alert), one seated, three seated on a wide
//! top with no edge in reach (core plays SIT_GROUND); the offset and
//! orientation are relative to the part.
//!
//! Two parts of the C# seam are not this module's. `Sit`'s `avPos` parameter
//! is unread — ubODE's `ODESitAvatar.Sit` does not read it either — so the
//! port does not take it. The `[Jolt] PhysicsSit` gate and the dispatch inside
//! `JoltScene.SitAvatar` (2345–2354), and core's own seating when the gate is
//! off, are the sit rows' (P3.78, P3.79); this module is the computation the
//! gate lets through.
//!
//! The arithmetic is OpenMetaverse's, in the order the pin runs it:
//! [`crate::vehicle_math`] carries the vector and quaternion operations the
//! vehicle rows proved against the recordings, and the three trigonometric
//! calls are `MathF`'s, whose bits `f32`'s `atan2`, `sin` and `cos` reproduce
//! on linux-x64 (measured for this port; the recording compares them).

use crate::ray_casts::WorldCast;
use crate::vehicle_math as om;

/// `PhysicsSitResponse`'s statuses (`JoltSitAvatar.cs` 39–44,
/// `ScenePresence.cs` 3716–3729 at Pin10).
pub const STATUS_IGNORE: i32 = -1;
/// No suitable surface: the fundamental ray missed, the face points down, or
/// the edge walk found no edge.
pub const STATUS_NO_SURFACE: i32 = 0;
/// Seated.
pub const STATUS_SEATED: i32 = 1;
/// Seated on a wide top with no edge in reach: core plays SIT_GROUND.
pub const STATUS_WIDE_TOP: i32 = 3;

/// `RaySitFlags` (`JoltSitAvatar.cs` 54): the closest hit against every prim
/// kind, phantom and volume detect included.
pub const RAY_SIT_FLAGS: u32 =
    crate::ray_casts::FILTER_ALL_PRIMS | crate::ray_casts::FILTER_CLOSEST_HIT;

/// The part's sit reads: `Sit`'s checks (72–80) and the fields its rules read.
/// The scene adapter answers `None` for a part that is not a prim of the
/// scene, removed, or without a body to test — its own or its linkset root's —
/// and [`sit`] answers ignore for that.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SitPart {
    /// `prim.Position`: the part's cached pose, a welded child's the one its
    /// root carries it to (`SyncFromLink`, `JoltPrim.cs` 1530–1537).
    pub position: [f32; 3],
    /// `prim.Orientation`, XYZW.
    pub rotation: [f32; 4],
    /// `prim.Size`, metres. The sphere rule reads `Size.X` (124).
    pub size: [f32; 3],
    /// `prim.ShapeKind == "sphere"` (122): the part Jolt cooks as its native
    /// sphere, a sphere prim of equal size on every axis with no cuts.
    pub sphere: bool,
}

/// What the callback receives (`SitAvatarCallback`, `PhysicsScene.cs` 39): the
/// status, the part's local id, and the seat offset and orientation relative
/// to the part.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SitResponse {
    /// [`STATUS_IGNORE`], [`STATUS_NO_SURFACE`], [`STATUS_SEATED`] or
    /// [`STATUS_WIDE_TOP`].
    pub status: i32,
    /// The part's local id, and 0 for no actor (`actor?.LocalID ?? 0`, 74).
    pub part_id: u32,
    /// The seat offset. The ignore and the missed-ray answers carry the
    /// caller's own offset unchanged (74, 90, 112).
    pub offset: [f32; 3],
    /// The seat orientation, XYZW, relative to the part.
    pub orientation: [f32; 4],
}

impl SitResponse {
    /// The ignore answer (74, 90): the caller's offset and the identity.
    fn ignored(local: u32, offset: [f32; 3]) -> Self {
        Self {
            status: STATUS_IGNORE,
            part_id: local,
            offset,
            orientation: om::IDENTITY,
        }
    }

    /// The no-surface answer, carrying the offset the computation holds when
    /// it answers: the caller's (112) or the hit's place on the part (171,
    /// 232).
    fn no_surface(local: u32, offset: [f32; 3], orientation: [f32; 4]) -> Self {
        Self {
            status: STATUS_NO_SURFACE,
            part_id: local,
            offset,
            orientation,
        }
    }
}

/// One actor cast as [`sit`] asks it: the start, the direction, the length,
/// the hit count and the flags, answered as [`raycast_actor`] answers them.
///
/// [`raycast_actor`]: crate::ray_casts::raycast_actor
pub type SitCast<'a> = &'a mut dyn FnMut([f32; 3], [f32; 3], f32, u32, u32) -> WorldCast;

/// `JoltSitAvatar.Sit` (`JoltSitAvatar.cs` 68–348): where an avatar sits on a
/// part with no sit target.
///
/// `local` is the part's local id for the answer's `part_id`, and 0 for no
/// actor; `part` is `None` for the part the first check ignores. `camera` is
/// the avatar's camera position, `offset` the clicked point relative to the
/// part's position, and `av_offset` the avatar's sit offset — core's
/// `(0.35, 0, 0.65)` (`ScenePresence.cs` 3695 at Pin10).
pub fn sit(
    local: u32,
    part: Option<SitPart>,
    camera: [f32; 3],
    offset: [f32; 3],
    av_offset: [f32; 3],
    cast: SitCast<'_>,
) -> SitResponse {
    // 70–76: an actor that is not a prim of this scene, removed, or has no
    // body to test is ignored.
    let Some(part) = part else {
        return SitResponse::ignored(local, offset);
    };

    // 78–83: the part's pose; a welded child's is carried by its root's body.
    let geopos = part.position;
    let geom_inv_ori = conjugate(part.rotation);
    let mut ori = om::IDENTITY;

    // 85–92: the click ray, from the camera to the point on the part. A ray
    // shorter than a millimetre is ignored, as ubODE's is.
    let mut ray_dir = om::sub(om::add(geopos, offset), camera);
    let mut ray_len = om::len(ray_dir);
    if ray_len < 0.001 {
        return SitResponse::ignored(local, offset);
    }

    // 94–99: normalised by the reciprocal, and lengthened past the part — the
    // focal point may be far.
    let t = 1.0 / ray_len;
    ray_dir = om::mul(ray_dir, t);
    ray_len += 30.0;

    // 101–114: the fundamental ray. If it failed, the sit fails so the user can
    // try another spot and not be sitted far on a big prim (ubODE's comment).
    let results = cast(camera, ray_dir, ray_len, 1, RAY_SIT_FLAGS);
    let Some(hit) = results.hits.first() else {
        return SitResponse::no_surface(local, offset, ori);
    };

    let mut status = 1;

    // 118: the offset becomes the hit's place on the part.
    let mut offset = om::sub(hit.position, geopos);
    let mut av_offset = av_offset;

    // 120–165: ubODE gives a sphere its own rule when the part is an ODE
    // sphere geometry: Jolt cooks exactly that part as its native sphere
    // ("sphere" kind), with radius size.X / 2.
    if part.sphere {
        let r = part.size[0] * 0.5;

        let mut off = om::normalize(offset);
        off = om::mul(off, r);

        ori = rot_around_z(off[0], off[1]);

        if r < 0.4 {
            off = [0.0, 0.0, r];
        } else if off[2] < 0.4 {
            let rsq = r * r;
            let mut t = off[2];
            t = 1.0 / (rsq - t * t);
            let mut x = off[0] * t;
            let mut y = off[1] * t;
            t = rsq - 0.16;
            x *= t;
            y *= t;
            off = [x, y, 0.4];
        } else if r > 0.8 && off[2] > 0.8 * r {
            // 150–155: a wide top — the seat turns to face away and up.
            status = 3;
            av_offset = [-av_offset[0], av_offset[1], av_offset[2] * 1.6];
        }

        // 158–163: the avatar's offset on the seat, turned into the part's
        // frame.
        offset = om::add(off, om::mul_quat(av_offset, ori));
        ori = om::quat_mul(geom_inv_ori, ori);
        offset = om::mul_quat(offset, geom_inv_ori);
        return SitResponse {
            status,
            part_id: local,
            offset,
            orientation: ori,
        };
    }

    // 167–173: a face pointing down is no surface.
    let mut norm = hit.normal;
    if norm[2] < -0.4 {
        return SitResponse::no_surface(local, offset, om::IDENTITY);
    }

    // 176–186: the sit normal's base is the click ray turned back on itself,
    // and the edge walk starts at the hit with no edge found yet.
    let sit_norm_x = -ray_dir[0];
    let sit_norm_y = -ray_dir[1];

    let mut pivot = om::add(geopos, offset);

    let mut edge_normal_x = norm[0];
    let mut edge_normal_y = norm[1];
    let mut edge_dir_x = -ray_dir[0];
    let mut edge_dir_y = -ray_dir[1];
    let mut edge_pos = hit.position;
    let mut edge_dist = f32::MAX;

    let mut found_edge = false;

    if norm[2] < 0.5 {
        // 190–236: the edge walk. Each step moves the pivot into the face and
        // casts back up along it; a face still below 0.7 of upright continues
        // the walk, a steeper one is the edge. Six steps, four metres a step.
        let mut ray_dist = 4.0f32;

        for _ in 0..6 {
            pivot = [
                pivot[0] - 0.01 * norm[0],
                pivot[1] - 0.01 * norm[1],
                pivot[2] - 0.01 * norm[2],
            ];

            let mut dir = [
                -norm[0] * norm[2],
                -norm[1] * norm[2],
                1.0 - norm[2] * norm[2],
            ];
            dir = om::normalize(dir);

            let results = cast(pivot, dir, ray_dist, 1, crate::ray_casts::FILTER_ALL_PRIMS);
            let Some(hit) = results.hits.first() else {
                // 206–207: nothing to walk on: no edge.
                break;
            };

            if hit.normal[2].abs() < 0.7 {
                ray_dist -= hit.depth;
                if ray_dist < 0.0 {
                    break;
                }

                pivot = hit.position;
                norm = hit.normal;
                edge_normal_x = norm[0];
                edge_normal_y = norm[1];
                edge_dir_x = -dir[0];
                edge_dir_y = -dir[1];
            } else {
                // 222–227: the edge.
                found_edge = true;
                edge_pos = hit.position;
                break;
            }
        }

        if !found_edge {
            // 230–234: no edge in six steps is no suitable surface.
            return SitResponse::no_surface(local, offset, ori);
        }
        av_offset[0] *= 0.5;
    } else if norm[2] > 0.866 {
        // 238–328: the wide top. Four azimuths around the camera's direction,
        // three one-metre steps each, looking for an edge within 0.2 m of the
        // top; none at all is status three.
        let to_cam_base_x = camera[0] - pivot[0];
        let to_cam_base_y = camera[1] - pivot[1];

        let mut to_cam_x = to_cam_base_x;
        let mut to_cam_y = to_cam_base_y;

        for j in 0..4 {
            let mut ray_dist = 1.0f32;
            let mut cur_edge_dist = 0.0f32;

            for _ in 0..3 {
                pivot[2] -= 0.01;
                let mut dir = [
                    to_cam_x,
                    to_cam_y,
                    (-to_cam_x * norm[0] - to_cam_y * norm[1]) / norm[2],
                ];
                dir = om::normalize(dir);

                let results = cast(pivot, dir, ray_dist, 1, crate::ray_casts::FILTER_ALL_PRIMS);
                let Some(hit) = results.hits.first() else {
                    // 259–260: the ray left the top: this azimuth found no edge.
                    break;
                };

                cur_edge_dist += hit.depth;

                if hit.normal[2] > 0.5 {
                    // 264–272: still on the top; walk on to the next step.
                    ray_dist -= hit.depth;
                    if ray_dist < 0.0 {
                        break;
                    }

                    pivot = hit.position;
                    norm = hit.normal;
                } else {
                    // 273–286: an edge: keep the nearest azimuth's.
                    found_edge = true;
                    if cur_edge_dist < edge_dist {
                        edge_dist = cur_edge_dist;
                        edge_normal_x = hit.normal[0];
                        edge_normal_y = hit.normal[1];
                        edge_dir_x = dir[0];
                        edge_dir_y = dir[1];
                        edge_pos = hit.position;
                    }
                    break;
                }
            }
            if found_edge && edge_dist < 0.2 {
                // 288–289: an edge in reach ends the search.
                break;
            }

            pivot = om::add(geopos, offset);

            // 293–309: the next azimuth, a quarter turn around the camera's.
            match j {
                0 => {
                    to_cam_x = -to_cam_base_y;
                    to_cam_y = to_cam_base_x;
                }
                1 => {
                    to_cam_x = to_cam_base_y;
                    to_cam_y = -to_cam_base_x;
                }
                2 => {
                    to_cam_x = -to_cam_base_x;
                    to_cam_y = -to_cam_base_y;
                }
                _ => {}
            }
        }

        if !found_edge {
            // 312–326: a wide top with no edge in reach: the avatar sits turned
            // away from the camera's direction, its offset mirrored and raised.
            av_offset = [-av_offset[0], av_offset[1], av_offset[2] * 1.6];

            ori = rot_around_z(sit_norm_x, sit_norm_y);

            offset = om::add(offset, om::mul_quat(av_offset, ori));

            ori = om::quat_mul(geom_inv_ori, ori);
            offset = om::mul_quat(offset, geom_inv_ori);

            return SitResponse {
                status: STATUS_WIDE_TOP,
                part_id: local,
                offset,
                orientation: ori,
            };
        }
        av_offset[0] *= 0.5;
    }

    // 330–347: the seat. The facing turns the edge normal into a yaw, kept
    // when it points against the walk's direction, and the seat is the edge
    // with the avatar's offset on it, in the part's frame.
    let mut sit_x = edge_normal_x;
    let mut sit_y = edge_normal_y;
    if edge_dir_x * sit_x + edge_dir_y * sit_y < 0.0 {
        sit_x = -sit_x;
        sit_y = -sit_y;
    }

    ori = rot_around_z(sit_x, sit_y);

    let mut offset = om::add(edge_pos, om::mul_quat(av_offset, ori));
    offset = om::sub(offset, geopos);

    ori = om::quat_mul(geom_inv_ori, ori);
    offset = om::mul_quat(offset, geom_inv_ori);

    SitResponse {
        status: STATUS_SEATED,
        part_id: local,
        offset,
        orientation: ori,
    }
}

/// `RotAroundZ` (`JoltSitAvatar.cs` 56–66): the yaw about Z that turns X to
/// the direction `(x, y)`, as the quaternion `(0, 0, sin, cos)` of half the
/// angle. `MathF`'s trigonometry, whose bits `f32`'s reproduce on linux-x64.
fn rot_around_z(x: f32, y: f32) -> [f32; 4] {
    let ang = 0.5 * y.atan2(x);
    [0.0, 0.0, ang.sin(), ang.cos()]
}

/// `Quaternion.Conjugate` (OpenMetaverse): the vector part negated, W kept.
fn conjugate(q: [f32; 4]) -> [f32; 4] {
    [-q[0], -q[1], -q[2], q[3]]
}

/// The production entry's wiring, on the physics thread: read the part from
/// the scene and cast its rays through [`crate::ray_casts::raycast_actor`],
/// which charges them to the simulator's budget as `RaycastActor` does
/// (`JoltScene.cs` 2325). A scene the thread does not hold answers no hits,
/// as the pin's null backend does (2296–2297), and the computation reads
/// that as a missed ray (110–114).
pub(crate) fn sit_scene(
    mut scene: Option<&mut crate::native::RegionScene>,
    local: u32,
    camera: [f32; 3],
    offset: [f32; 3],
    av_offset: [f32; 3],
    limits: crate::camera_ray::CastLimits,
    account: &mut crate::ray_casts::RayCastAccount<'_>,
) -> SitResponse {
    let part = scene.as_ref().and_then(|scene| scene.sit_part(local));
    sit(
        local,
        part,
        camera,
        offset,
        av_offset,
        &mut |origin, direction, length, count, flags| match scene.as_deref_mut() {
            Some(scene) => crate::ray_casts::raycast_actor(
                Some(scene),
                local,
                origin,
                direction,
                length,
                count,
                flags,
                limits,
                account,
            ),
            None => WorldCast::default(),
        },
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A unit box part at the origin of its own frame, for the pure-math tests
    /// below: the recorded comparison is `sit_scene`'s, against
    /// `fixtures/jolt-record/sit-ray.txt`.
    fn box_part() -> SitPart {
        SitPart {
            position: [0.0, 0.0, 0.0],
            rotation: om::IDENTITY,
            size: [1.0, 1.0, 1.0],
            sphere: false,
        }
    }

    /// The ignore answer for a part the scene does not hold (72–76): the
    /// caller's offset and the identity, with the requested local id.
    #[test]
    fn a_part_the_scene_does_not_hold_is_ignored() {
        let mut casts = 0;
        let answer = sit(
            700,
            None,
            [0.0, 0.0, 2.0],
            [0.25, 0.0, 0.5],
            [0.35, 0.0, 0.65],
            &mut |_, _, _, _, _| {
                casts += 1;
                WorldCast::default()
            },
        );
        assert_eq!(casts, 0, "the ignored part casts nothing");
        assert_eq!(
            answer,
            SitResponse {
                status: STATUS_IGNORE,
                part_id: 700,
                offset: [0.25, 0.0, 0.5],
                orientation: om::IDENTITY,
            }
        );
    }

    /// The short-ray ignore (87–92): the camera on the clicked point answers
    /// ignore without casting, as ubODE's does.
    #[test]
    fn a_camera_on_the_clicked_point_is_ignored() {
        let mut casts = 0;
        let answer = sit(
            700,
            Some(box_part()),
            [0.25, 0.0, 0.5],
            [0.25, 0.0, 0.5],
            [0.35, 0.0, 0.65],
            &mut |_, _, _, _, _| {
                casts += 1;
                WorldCast::default()
            },
        );
        assert_eq!(casts, 0, "a degenerate ray is not cast");
        assert_eq!(answer.status, STATUS_IGNORE);
        assert_eq!(answer.offset, [0.25, 0.0, 0.5], "the caller's offset");
    }

    /// The missed fundamental ray (102–114): no suitable surface, the caller's
    /// offset and the identity — not the hit's, there is none.
    #[test]
    fn a_missed_click_ray_is_no_surface() {
        let mut casts = Vec::new();
        let answer = sit(
            700,
            Some(box_part()),
            [0.0, 0.0, 5.0],
            [0.25, 0.0, 0.5],
            [0.35, 0.0, 0.65],
            &mut |origin, direction, length, count, flags| {
                casts.push((origin, direction, length, count, flags));
                WorldCast::default()
            },
        );
        assert_eq!(casts.len(), 1, "one cast, the click ray");
        // The ray runs from the camera (0, 0, 5) to geopos + offset
        // (0.25, 0, 0.5): (0.25, 0, -4.5), whose length is
        // sqrt(0.0625 + 20.25), then +30 for the focal point (99).
        assert_eq!(
            casts[0].2,
            (0.0625f32 + 20.25).sqrt() + 30.0,
            "the length carries the +30 for the focal point"
        );
        // The direction is the ray normalised (94–97), so unit length.
        let unit = casts[0].1;
        let root = (unit[0] * unit[0] + unit[1] * unit[1] + unit[2] * unit[2]).sqrt();
        assert!(
            (root - 1.0).abs() < 1e-6,
            "the direction is normalised, got {unit:?}"
        );
        assert_eq!(casts[0].3, 1, "Count 1");
        // `RaySitFlags = AllPrims | ClosestHit` (54): 0x78 | 0x8000.
        assert_eq!(RAY_SIT_FLAGS, 0x8078, "AllPrims | ClosestHit");
        assert_eq!(casts[0].4, RAY_SIT_FLAGS, "the click ray's flags");
        assert_eq!(answer.status, STATUS_NO_SURFACE);
        assert_eq!(answer.offset, [0.25, 0.0, 0.5], "the caller's offset");
        assert_eq!(answer.orientation, om::IDENTITY);
    }

    /// One cast the stub saw and recorded: origin, direction, length, count and
    /// flags, as `SitCast` passes them.
    type Call = ([f32; 3], [f32; 3], f32, u32, u32);

    /// One scripted hit, as `RaycastActor`'s `ContactResult` carries it.
    fn scripted_hit(
        position: [f32; 3],
        normal: [f32; 3],
        depth: f32,
    ) -> crate::ray_casts::WorldHit {
        crate::ray_casts::WorldHit {
            id: 700,
            position,
            normal,
            depth,
        }
    }

    /// One scripted cast's answer: the hits it reports, as a cast that ran.
    fn scripted_cast(hits: Vec<crate::ray_casts::WorldHit>) -> WorldCast {
        WorldCast {
            hits,
            ..WorldCast::default()
        }
    }

    /// Component-wise within `tol`: for the normalised directions and the
    /// quaternion products, whose last bits the arithmetic's own order decides.
    fn close(got: &[f32], want: &[f32], tol: f32, what: &str) {
        assert_eq!(got.len(), want.len(), "{what}: the shape");
        for axis in 0..got.len() {
            assert!(
                (got[axis] - want[axis]).abs() <= tol,
                "{what}: component {axis}: got {:?} want {want:?}",
                got[axis]
            );
        }
    }

    /// The edge walk that finds no edge (206–207 with 230–234): the walk ray
    /// from inside the clicked face leaves without a hit, the walk stops at
    /// once, and the answer is the hit's offset — the line-118 reassignment,
    /// not the caller's, which is what separates this path from the recording's
    /// missed click ray — with the identity. No recorded case reaches it: the
    /// recording's two edge-walk cases (box-side-walk, tall-side-walk) each
    /// charge one walk ray, which leaves the axis-aligned part through its
    /// horizontal top face and is an edge at once.
    #[test]
    fn an_edge_walk_that_finds_nothing_answers_no_surface() {
        // The hit is the midpoint of the camera's ray to the clicked point, so
        // the hit's offset (1, 0, 2.5) is a different vector from the caller's
        // (2, 0, 0): the answer below shows which one the walk carries out.
        let click_hit = [1.0f32, 0.0, 2.5];
        let click_normal = [1.0f32, 0.0, 0.0];
        let script = [
            scripted_cast(vec![scripted_hit(click_hit, click_normal, 2.6926)]),
            scripted_cast(Vec::new()),
        ];
        let mut calls: Vec<Call> = Vec::new();
        let mut at = 0;
        let answer = sit(
            700,
            Some(box_part()),
            [0.0, 0.0, 5.0],
            [2.0, 0.0, 0.0],
            [0.35, 0.0, 0.65],
            &mut |origin, direction, length, count, flags| {
                calls.push((origin, direction, length, count, flags));
                let next = script.get(at).cloned().expect("the script covers it");
                at += 1;
                next
            },
        );
        assert_eq!(at, script.len(), "the click ray and one walk ray, no more");
        assert_eq!(calls[0].4, RAY_SIT_FLAGS, "the click ray's flags");
        // The walk ray (190–236): the pivot one hundredth into the face against
        // its normal, straight up for a face with no Z component, four metres,
        // and the walk's own filter — AllPrims, without the click ray's
        // ClosestHit.
        assert_eq!(
            calls[1].0,
            [
                click_hit[0] - 0.01 * click_normal[0],
                click_hit[1] - 0.01 * click_normal[1],
                click_hit[2] - 0.01 * click_normal[2]
            ],
            "the pivot steps into the face"
        );
        assert_eq!(calls[1].1, [0.0, 0.0, 1.0], "straight up");
        assert_eq!(calls[1].2, 4.0, "four metres");
        assert_eq!(calls[1].3, 1, "Count 1");
        assert_eq!(
            calls[1].4,
            crate::ray_casts::FILTER_ALL_PRIMS,
            "the walk's filter"
        );
        assert_ne!(
            calls[1].4, RAY_SIT_FLAGS,
            "the walk's filter is not the click ray's"
        );
        assert_eq!(answer.status, STATUS_NO_SURFACE, "no edge, no surface");
        assert_eq!(answer.part_id, 700);
        assert_eq!(
            answer.offset, click_hit,
            "the hit's offset, not the caller's"
        );
        assert_eq!(answer.orientation, om::IDENTITY);
    }

    /// The edge walk across steps (190–236): the first walk ray's hit is a
    /// face still below 0.7 of upright, so the walk carries that hit's
    /// position into the next pivot, its normal into the next direction, and
    /// subtracts its depth from the four metres — twice over, then a third hit
    /// steep enough to be the edge, and the seat off it. The scripted hits sit
    /// on the rays the carry-over produces, so a walk that forgot any of the
    /// three carries moves the next cast's origin, direction or length and the
    /// seat with it. No recorded case shows the continuation: the recording's
    /// two edge-walk cases leave their part through its horizontal top face on
    /// the first step, an edge at once, and the 45°-tilted case never walks at
    /// all — its front face is 0.707 of upright and straight to the seat. The
    /// numbers here are the hand derivation of 190–236 over the scripted hits.
    #[test]
    fn the_edge_walk_carries_its_pivot_normal_and_distance_across_steps() {
        let click_hit = [2.0f32, 0.0, 0.0];
        let click_normal = [1.0f32, 0.0, 0.0];
        // The first walk ray's hit: a face at 0.5 of upright, continuing.
        let n1 = [0.0f32, -0.8660254, 0.5];
        let h1 = [1.99f32, 0.0, 1.5];
        // The second's, the same face again, continuing.
        let n2 = [0.0f32, -0.8660254, 0.5];
        // Walk ray 2 runs from `h1` stepped into `n1`, along
        // (-n.X*n.Z, -n.Y*n.Z, 1-n.Z*n.Z) normalised — (0, 0.5, 0.866) here —
        // one metre of its 2.5 left.
        let h2 = [1.99f32, 0.50866026, 2.3610254];
        // The third's is the edge: 0.8 of upright.
        let h3 = [1.99f32, 1.0173205, 3.222051];
        let n3 = [0.0f32, 0.6, 0.8];
        let script = [
            scripted_cast(vec![scripted_hit(click_hit, click_normal, 5.385)]),
            scripted_cast(vec![scripted_hit(h1, n1, 1.5)]),
            scripted_cast(vec![scripted_hit(h2, n2, 1.0)]),
            scripted_cast(vec![scripted_hit(h3, n3, 1.0)]),
        ];
        let mut calls: Vec<Call> = Vec::new();
        let mut at = 0;
        let answer = sit(
            700,
            Some(box_part()),
            [0.0, 0.0, 5.0],
            [2.0, 0.0, 0.0],
            [0.35, 0.0, 0.65],
            &mut |origin, direction, length, count, flags| {
                calls.push((origin, direction, length, count, flags));
                let next = script.get(at).cloned().expect("the script covers it");
                at += 1;
                next
            },
        );
        assert_eq!(at, script.len(), "the click ray and three walk rays");
        assert_eq!(calls[0].4, RAY_SIT_FLAGS, "the click ray's flags");
        for (i, call) in calls[1..4].iter().enumerate() {
            let walk = i + 1;
            assert_eq!(call.4, crate::ray_casts::FILTER_ALL_PRIMS, "walk {walk}");
            assert_eq!(call.3, 1, "walk {walk}: Count 1");
        }
        // The pivots: the click hit stepped into its normal, then each walk
        // hit stepped into the normal the last hit carried.
        assert_eq!(
            calls[1].0,
            [
                click_hit[0] - 0.01 * click_normal[0],
                click_hit[1] - 0.01 * click_normal[1],
                click_hit[2] - 0.01 * click_normal[2]
            ],
            "walk 1's pivot"
        );
        assert_eq!(
            calls[2].0,
            [
                h1[0] - 0.01 * n1[0],
                h1[1] - 0.01 * n1[1],
                h1[2] - 0.01 * n1[2]
            ],
            "walk 2's pivot carries the hit and the normal"
        );
        assert_eq!(
            calls[3].0,
            [
                h2[0] - 0.01 * n2[0],
                h2[1] - 0.01 * n2[1],
                h2[2] - 0.01 * n2[2]
            ],
            "walk 3's pivot carries the second hit and normal"
        );
        // The lengths: four metres less each hit's depth.
        assert_eq!(calls[1].2, 4.0, "walk 1's length");
        assert_eq!(
            calls[2].2, 2.5,
            "walk 2's length is the first depth subtracted"
        );
        assert_eq!(calls[3].2, 1.5, "walk 3's length is both depths subtracted");
        // The directions: up for the vertical face, then the carried normal's.
        assert_eq!(calls[1].1, [0.0, 0.0, 1.0], "walk 1's direction");
        close(
            &calls[2].1,
            &[0.0, 0.5, 0.8660254],
            1e-6,
            "walk 2's direction",
        );
        close(
            &calls[3].1,
            &[0.0, 0.5, 0.8660254],
            1e-6,
            "walk 3's direction",
        );
        // The seat (330–347): the edge is the third hit's position; the facing
        // is the normal the last continuing hit carried — the found edge does
        // not overwrite it — (0, -0.866), and the walk direction against it
        // does not flip it (their dot is +0.433); the yaw is the quaternion
        // (0, 0, sin(-π/4), cos(-π/4)), a -π/2 turn; the avatar's offset is
        // halved in X (236) and turned onto the seat: (0.175, 0, 0.65) at
        // -π/2 about Z is (0, -0.175, 0.65).
        close(
            &answer.offset,
            &[h3[0], h3[1] - 0.175, h3[2] + 0.65],
            1e-5,
            "the seat's offset",
        );
        close(
            &answer.orientation,
            &[
                0.0,
                0.0,
                -(0.25 * std::f32::consts::PI).sin(),
                (0.25 * std::f32::consts::PI).cos(),
            ],
            1e-6,
            "the seat's orientation",
        );
        assert_eq!(answer.status, STATUS_SEATED);
        assert_eq!(answer.part_id, 700);
    }

    /// The edge walk that runs out of distance (190–236's `ray_dist < 0`
    /// break): the second continuing hit is 1.5 metres deep where the walk has
    /// 1.0 left, so the walk stops with no edge — status 0, the click hit's
    /// offset, the identity — rather than spending the four steps it still
    /// has. A bounded cast cannot answer a depth past its own length except by
    /// rounding an endpoint hit, so the branch is the pin's defence; the stub
    /// is unbounded and answers what it is scripted. No recorded case reaches
    /// the break: both recorded edge-walk cases find the edge on the first
    /// step.
    #[test]
    fn the_edge_walk_breaks_when_its_distance_runs_out() {
        let click_hit = [2.0f32, 0.0, 0.0];
        let click_normal = [1.0f32, 0.0, 0.0];
        // The first continuing hit, 3.0 up the walk ray from (1.99, 0, 0).
        let h1 = [1.99f32, 0.0, 3.0];
        let n1 = [0.0f32, -0.8660254, 0.5];
        // The second's is 1.5 deep where 1.0 remains, at the place along the
        // walk direction the stub puts it.
        let h2 = [1.99f32, 0.75866026, 4.2940381];
        let script = [
            scripted_cast(vec![scripted_hit(click_hit, click_normal, 5.385)]),
            scripted_cast(vec![scripted_hit(h1, n1, 3.0)]),
            scripted_cast(vec![scripted_hit(h2, n1, 1.5)]),
        ];
        let mut calls: Vec<Call> = Vec::new();
        let mut at = 0;
        let answer = sit(
            700,
            Some(box_part()),
            [0.0, 0.0, 5.0],
            [2.0, 0.0, 0.0],
            [0.35, 0.0, 0.65],
            &mut |origin, direction, length, count, flags| {
                calls.push((origin, direction, length, count, flags));
                let next = script.get(at).cloned().expect("the script covers it");
                at += 1;
                next
            },
        );
        assert_eq!(at, script.len(), "the click ray and two walk rays, no more");
        assert_eq!(
            calls[1].0,
            [
                click_hit[0] - 0.01 * click_normal[0],
                click_hit[1] - 0.01 * click_normal[1],
                click_hit[2] - 0.01 * click_normal[2]
            ],
            "walk 1's pivot"
        );
        assert_eq!(calls[1].1, [0.0, 0.0, 1.0], "walk 1's direction");
        assert_eq!(calls[1].2, 4.0, "walk 1's length");
        assert_eq!(
            calls[2].0,
            [
                h1[0] - 0.01 * n1[0],
                h1[1] - 0.01 * n1[1],
                h1[2] - 0.01 * n1[2]
            ],
            "walk 2's pivot carries the hit and the normal"
        );
        close(
            &calls[2].1,
            &[0.0, 0.5, 0.8660254],
            1e-6,
            "walk 2's direction",
        );
        assert_eq!(
            calls[2].2, 1.0,
            "walk 2's length is the first depth subtracted"
        );
        assert_eq!(answer.status, STATUS_NO_SURFACE, "no edge, no surface");
        assert_eq!(answer.part_id, 700);
        assert_eq!(answer.offset, click_hit, "the click hit's offset");
        assert_eq!(answer.orientation, om::IDENTITY);
    }

    /// The wide top across steps (238–328): an azimuth ray that hits a face
    /// still above 0.5 of upright walks on — the pivot to the hit and the
    /// remaining metre less the depth — until a side face is the edge; the
    /// other three azimuths then cast one ray each and miss, the pivot reset
    /// to the click point for each, and the found edge's distance (0.9) is not
    /// under 0.2, so no azimuth ends the search early. The seat's facing then
    /// flips: the wide top's edge dir is the ray's own XY, and the scripted
    /// side face's normal points against it, so the dot is negative and the
    /// facing turns the other way before the yaw. The recorded wide-top case
    /// (box-top-edge) cannot show the continuation: it charges one ray per
    /// azimuth, which on a flat top meets a side face or open air at the
    /// first step, never a second top-ish hit within the metre.
    #[test]
    fn the_wide_top_walks_on_while_it_stays_on_top() {
        let click_hit = [0.0f32, 0.0, 1.0];
        let click_normal = [0.0f32, 0.0, 1.0];
        // Azimuth 0's first step: a hit on the top itself, 0.4 into the ray.
        let a1 = [0.0f32, -0.4, 0.99];
        let n_top = [0.0f32, 0.0, 1.0];
        // Its second step: the side face, the edge — the ray runs (0, -1, 0)
        // and the face's normal (0, 1, 0) points back along it.
        let a2 = [0.0f32, -0.9, 0.98];
        let n_side = [0.0f32, 1.0, 0.0];
        let script = [
            scripted_cast(vec![scripted_hit(click_hit, click_normal, 3.0)]),
            scripted_cast(vec![scripted_hit(a1, n_top, 0.4)]),
            scripted_cast(vec![scripted_hit(a2, n_side, 0.5)]),
            scripted_cast(Vec::new()),
            scripted_cast(Vec::new()),
            scripted_cast(Vec::new()),
        ];
        let mut calls: Vec<Call> = Vec::new();
        let mut at = 0;
        let answer = sit(
            700,
            Some(box_part()),
            [0.0, -3.0, 1.0],
            [0.0, 0.0, 1.0],
            [0.35, 0.0, 0.65],
            &mut |origin, direction, length, count, flags| {
                calls.push((origin, direction, length, count, flags));
                let next = script.get(at).cloned().expect("the script covers it");
                at += 1;
                next
            },
        );
        assert_eq!(at, script.len(), "the click ray and five azimuth rays");
        // The click ray: from the camera to the click point, +30 for the
        // focal point, under the sit's flags.
        assert_eq!(calls[0].4, RAY_SIT_FLAGS);
        assert_eq!(calls[0].2, 33.0, "three metres to the click, plus thirty");
        // Azimuth 0, step 1: the pivot one hundredth below the click point,
        // the ray along the camera's horizontal, one metre.
        assert_eq!(
            calls[1].0,
            [0.0, 0.0, click_hit[2] - 0.01],
            "the pivot drops one hundredth"
        );
        assert_eq!(calls[1].1, [0.0, -1.0, 0.0], "azimuth 0's direction");
        assert_eq!(calls[1].2, 1.0, "azimuth 0, step 1");
        // Azimuth 0, step 2: the pivot carried to the hit and dropped again,
        // the metre less the 0.4 the first step spent.
        assert_eq!(
            calls[2].0,
            [a1[0], a1[1], a1[2] - 0.01],
            "the pivot carries the hit"
        );
        assert_eq!(calls[2].1, [0.0, -1.0, 0.0], "the direction holds");
        assert_eq!(calls[2].2, 0.6, "the metre less the first depth");
        // The other three azimuths: the pivot back at the click point, the
        // quarter turns of 293–309 — (3, 0), (-3, 0) and (0, 3) of the
        // camera's (0, -3) — one metre each, all missing.
        assert_eq!(
            calls[3].0,
            [0.0, 0.0, click_hit[2] - 0.01],
            "azimuth 1's pivot"
        );
        assert_eq!(calls[3].1, [1.0, 0.0, 0.0], "azimuth 1's direction");
        assert_eq!(calls[4].1, [-1.0, 0.0, 0.0], "azimuth 2's direction");
        assert_eq!(calls[5].1, [0.0, 1.0, 0.0], "azimuth 3's direction");
        for (i, call) in calls[1..6].iter().enumerate() {
            let walk = i + 1;
            assert_eq!(call.4, crate::ray_casts::FILTER_ALL_PRIMS, "walk {walk}");
            assert_eq!(call.3, 1, "walk {walk}: Count 1");
        }
        // The seat (330–347): the edge is the second step's hit; the facing
        // flips from the side face's (0, 1) to (0, -1), against the ray's own
        // (0, -1); the yaw is the quaternion (0, 0, sin(-π/4), cos(-π/4));
        // the avatar's offset is halved in X (238–328) and turned onto the
        // seat: (0.175, 0, 0.65) at -π/2 about Z is (0, -0.175, 0.65).
        close(
            &answer.offset,
            &[a2[0], a2[1] - 0.175, a2[2] + 0.65],
            1e-5,
            "the seat's offset",
        );
        close(
            &answer.orientation,
            &[
                0.0,
                0.0,
                -(0.25 * std::f32::consts::PI).sin(),
                (0.25 * std::f32::consts::PI).cos(),
            ],
            1e-6,
            "the seat's orientation",
        );
        assert_eq!(answer.status, STATUS_SEATED);
        assert_eq!(answer.part_id, 700);
    }

    /// The wide top's early break (288–289): the first azimuth's edge is 0.15
    /// in, under the 0.2 a seat reaches for, so the search stops there and the
    /// other three azimuths are never cast — two casts, where the recorded
    /// box-top-edge charges five, its nearest edge past 0.2 until the fourth
    /// azimuth's 0.1. The seat is the edge's, facing flipped against the
    /// ray's own direction.
    #[test]
    fn the_wide_top_stops_at_an_edge_in_reach() {
        let click_hit = [0.0f32, 0.0, 1.0];
        let click_normal = [0.0f32, 0.0, 1.0];
        // Azimuth 0's first step: the side face, 0.15 into the ray.
        let a1 = [0.0f32, -0.15, 0.99];
        let n_side = [0.0f32, 1.0, 0.0];
        let script = [
            scripted_cast(vec![scripted_hit(click_hit, click_normal, 3.0)]),
            scripted_cast(vec![scripted_hit(a1, n_side, 0.15)]),
        ];
        let mut calls: Vec<Call> = Vec::new();
        let mut at = 0;
        let answer = sit(
            700,
            Some(box_part()),
            [0.0, -3.0, 1.0],
            [0.0, 0.0, 1.0],
            [0.35, 0.0, 0.65],
            &mut |origin, direction, length, count, flags| {
                calls.push((origin, direction, length, count, flags));
                let next = script.get(at).cloned().expect("the script covers it");
                at += 1;
                next
            },
        );
        assert_eq!(
            at,
            script.len(),
            "the click ray and one azimuth ray, no more"
        );
        assert_eq!(calls[0].4, RAY_SIT_FLAGS, "the click ray's flags");
        assert_eq!(
            calls[1].0,
            [0.0, 0.0, click_hit[2] - 0.01],
            "the pivot drops one hundredth"
        );
        assert_eq!(calls[1].1, [0.0, -1.0, 0.0], "azimuth 0's direction");
        assert_eq!(calls[1].2, 1.0, "one metre");
        assert_eq!(
            calls[1].4,
            crate::ray_casts::FILTER_ALL_PRIMS,
            "the walk's filter"
        );
        // The seat (330–347): the edge is the side face's; the facing flips
        // from its (0, 1) to (0, -1), against the ray's own (0, -1); the yaw
        // is the quaternion (0, 0, sin(-π/4), cos(-π/4)); the avatar's offset
        // is halved in X (238–328) and turned onto the seat: (0.175, 0, 0.65)
        // at -π/2 about Z is (0, -0.175, 0.65).
        close(
            &answer.offset,
            &[a1[0], a1[1] - 0.175, a1[2] + 0.65],
            1e-5,
            "the seat's offset",
        );
        close(
            &answer.orientation,
            &[
                0.0,
                0.0,
                -(0.25 * std::f32::consts::PI).sin(),
                (0.25 * std::f32::consts::PI).cos(),
            ],
            1e-6,
            "the seat's orientation",
        );
        assert_eq!(answer.status, STATUS_SEATED);
        assert_eq!(answer.part_id, 700);
    }

    /// The wide top's distance break (264–272's `ray_dist < 0`): azimuth 0
    /// walks on across the top — the first step 0.4 into the metre, the
    /// second 0.9 deep where 0.6 remains — and the azimuth ends with no edge;
    /// the other three charge one ray each and miss, so the whole top answers
    /// status 3 through the mirrored and raised avatar offset and the yaw the
    /// camera's direction gives. The recorded slab-top-center answers status 3
    /// from four missing azimuths and never continues a step; this pins the
    /// other road to the same answer. The stub's second azimuth answer is past
    /// what a bounded cast returns except by rounding an endpoint hit, so the
    /// break is the pin's defence.
    #[test]
    fn the_wide_top_breaks_when_its_distance_runs_out() {
        let click_hit = [0.0f32, 0.0, 1.0];
        let click_normal = [0.0f32, 0.0, 1.0];
        // Azimuth 0's first step: a hit on the top itself, 0.4 into the ray.
        let a1 = [0.0f32, -0.4, 0.99];
        let n_top = [0.0f32, 0.0, 1.0];
        // Its second step's answer, 0.9 deep where 0.6 remains, at the place
        // along the walk direction the stub puts it.
        let a2 = [0.0f32, -1.3, 0.98];
        let script = [
            scripted_cast(vec![scripted_hit(click_hit, click_normal, 3.0)]),
            scripted_cast(vec![scripted_hit(a1, n_top, 0.4)]),
            scripted_cast(vec![scripted_hit(a2, n_top, 0.9)]),
            scripted_cast(Vec::new()),
            scripted_cast(Vec::new()),
            scripted_cast(Vec::new()),
        ];
        let mut calls: Vec<Call> = Vec::new();
        let mut at = 0;
        let answer = sit(
            700,
            Some(box_part()),
            [0.0, -3.0, 1.0],
            [0.0, 0.0, 1.0],
            [0.35, 0.0, 0.65],
            &mut |origin, direction, length, count, flags| {
                calls.push((origin, direction, length, count, flags));
                let next = script.get(at).cloned().expect("the script covers it");
                at += 1;
                next
            },
        );
        assert_eq!(at, script.len(), "the click ray and five azimuth rays");
        assert_eq!(calls[0].4, RAY_SIT_FLAGS, "the click ray's flags");
        // Azimuth 0, step 2: the pivot carried to the hit and dropped again,
        // the metre less the 0.4 the first step spent.
        assert_eq!(
            calls[2].0,
            [a1[0], a1[1], a1[2] - 0.01],
            "the pivot carries the hit"
        );
        assert_eq!(calls[2].1, [0.0, -1.0, 0.0], "the direction holds");
        assert_eq!(calls[2].2, 0.6, "the metre less the first depth");
        // The other three azimuths: the pivot back at the click point, the
        // quarter turns of 293–309, one metre each, all missing.
        assert_eq!(
            calls[3].0,
            [0.0, 0.0, click_hit[2] - 0.01],
            "azimuth 1's pivot"
        );
        assert_eq!(calls[3].1, [1.0, 0.0, 0.0], "azimuth 1's direction");
        assert_eq!(calls[4].1, [-1.0, 0.0, 0.0], "azimuth 2's direction");
        assert_eq!(calls[5].1, [0.0, 1.0, 0.0], "azimuth 3's direction");
        for (i, call) in calls[1..6].iter().enumerate() {
            let walk = i + 1;
            assert_eq!(call.4, crate::ray_casts::FILTER_ALL_PRIMS, "walk {walk}");
            assert_eq!(call.3, 1, "walk {walk}: Count 1");
            assert_eq!(
                call.2,
                if walk == 2 { 0.6 } else { 1.0 },
                "walk {walk}'s length"
            );
        }
        // The status-3 answer (312–326): the avatar's offset mirrored in X and
        // raised, (-0.35, 0, 1.04), turned onto the yaw the click ray's
        // reversed direction gives — (0, 0, sin(-π/4), cos(-π/4)), the ray
        // running +Y and the sit normal therefore (0, -1) — over the click
        // hit's own offset.
        close(
            &answer.offset,
            &[0.0, 0.35, 1.0 + 1.04],
            1e-5,
            "the seat's offset",
        );
        close(
            &answer.orientation,
            &[
                0.0,
                0.0,
                -(0.25 * std::f32::consts::PI).sin(),
                (0.25 * std::f32::consts::PI).cos(),
            ],
            1e-6,
            "the seat's orientation",
        );
        assert_eq!(answer.status, STATUS_WIDE_TOP);
        assert_eq!(answer.part_id, 700);
    }

    /// `RotAroundZ` (56–66): the yaw that turns X to (x, y), as the quaternion
    /// of half the angle's sine and cosine, with X and Y exactly zero. The two
    /// zero pairs differ: `atan2(+0, +0)` is 0, the identity, and
    /// `atan2(-0, -0)` is -π, the half-turn — the sign the click-to-camera
    /// vector's zeros carry decides which one a seat gets (the recording's
    /// camera-inside case answers the half-turn).
    #[test]
    fn rot_around_z_turns_x_to_the_direction() {
        let q = rot_around_z(1.0, 0.0);
        assert_eq!(q, [0.0, 0.0, 0.0, 1.0], "along +X is no turn");
        let q = rot_around_z(0.0, 1.0);
        assert_eq!(
            q,
            [
                0.0,
                0.0,
                (0.25 * std::f32::consts::PI).sin(),
                (0.25 * std::f32::consts::PI).cos()
            ],
            "along +Y is a quarter turn"
        );
        let q = rot_around_z(0.0, 0.0);
        assert_eq!(q, [0.0, 0.0, 0.0, 1.0], "positive zeros are the identity");
        let q = rot_around_z(-0.0, -0.0);
        assert_eq!(q[2], -1.0, "negative zeros are the half-turn");
        // The angle is -π/2 and not +π/2: the f32 cosine of -π/2 is the small
        // negative number, which is the sign the recording's camera-inside
        // quaternion's W carries.
        assert!(q[3] < 0.0 && q[3].abs() < 1e-6, "the half-turn's W");
    }

    /// The conjugate negates the vector part and keeps W, signed zero included
    /// (`-q.X` of +0 is -0, as OpenMetaverse's reads).
    #[test]
    fn conjugate_negates_the_vector_part() {
        let c = conjugate([0.0, 0.0, 0.0, 1.0]);
        assert_eq!(c[0].to_bits(), (-0.0f32).to_bits(), "negated zero");
        assert_eq!(c[3], 1.0, "W kept");
        let c = conjugate([0.25, -0.5, 0.75, 0.35]);
        assert_eq!(c, [-0.25, 0.5, -0.75, 0.35]);
    }

    /// One parsed part, as its `shape` line gives it.
    struct Part {
        local: u32,
        sphere: bool,
        size: [f32; 3],
        position: [f32; 3],
        rotation: [f32; 4],
        physical: bool,
        link: u32,
        density: f32,
        restitution: f32,
    }

    /// One parsed Sit call and its recorded answer and counters. The case line
    /// also carries an `avpos` triple — the avatar's position, which the C# Sit
    /// signature has the caller pass and never reads (JoltSitAvatar.cs 39–52),
    /// and which the replay likewise hands none of; the parser does not store it.
    struct Case {
        name: String,
        actor: u32,
        camera: [f32; 3],
        offset: [f32; 3],
        avoffset: [f32; 3],
        status: i32,
        part: u32,
        reply_offset: [u32; 3],
        reply_rot: [u32; 4],
        sim: [i64; 4],
        script: i64,
        moved: i64,
    }

    /// One parsed `state` line: a physical part's pose at the sit beat.
    struct StateLine {
        beat: usize,
        local: u32,
        position: [f32; 3],
        rotation: [f32; 4],
        velocity: [f32; 3],
        angular: [f32; 3],
    }

    struct Recording {
        terrain: f32,
        rate_hz: usize,
        step_rate: usize,
        heartbeats: usize,
        sit_beat: usize,
        clock_step: i64,
        clock_frequency: i64,
        parts: Vec<Part>,
        links: Vec<(usize, u32, u32)>,
        states: Vec<StateLine>,
        removals: Vec<(usize, u32)>,
        cases: Vec<Case>,
    }

    fn hex(word: &str) -> u32 {
        u32::from_str_radix(word, 16).expect("hex bits")
    }

    fn bits(value: f32) -> u32 {
        value.to_bits()
    }

    /// The recording (`fixtures/jolt-record/sit-ray.txt`), parsed. The two
    /// reads must have matched for the file to be committed; this parses what
    /// they produced.
    fn recording() -> Recording {
        let text = include_str!("../../../fixtures/jolt-record/sit-ray.txt");
        let words: Vec<Vec<&str>> = text.lines().map(|line| line.split(' ').collect()).collect();
        let value = |key: &str| -> String {
            words
                .iter()
                .find(|line| line.first().copied() == Some(key))
                .map(|line| line[1].to_owned())
                .unwrap_or_else(|| panic!("no {key} line"))
        };
        assert_eq!(value("format"), "1");
        assert_eq!(value("scenario"), "sit-ray");
        assert_eq!(value("baseline"), "det-886e0886-linux-x64");
        let field = |line: &[&str], name: &str| -> usize {
            line.iter()
                .position(|word| *word == name)
                .map(|index| index + 1)
                .unwrap_or_else(|| panic!("the line has no {name}: {line:?}"))
        };
        let triple = |line: &[&str], name: &str| -> [f32; 3] {
            let start = field(line, name);
            std::array::from_fn(|index| f32::from_bits(hex(line[start + index])))
        };
        let quad = |line: &[&str], name: &str| -> [f32; 4] {
            let start = field(line, name);
            std::array::from_fn(|index| f32::from_bits(hex(line[start + index])))
        };
        let mut out = Recording {
            terrain: f32::from_bits(hex(&value("terrain"))),
            rate_hz: value("rate_hz").parse().expect("rate"),
            step_rate: value("physics_rate_hz").parse().expect("step rate"),
            heartbeats: value("heartbeats").parse().expect("heartbeats"),
            sit_beat: value("sit_beat").parse().expect("sit beat"),
            clock_step: -1,
            clock_frequency: -1,
            parts: Vec::new(),
            links: Vec::new(),
            states: Vec::new(),
            removals: Vec::new(),
            cases: Vec::new(),
        };
        assert_eq!(out.rate_hz, 11, "the recording's rate");
        assert_eq!(out.step_rate, 45, "the recording's physics rate");
        assert_eq!(
            out.heartbeats, out.sit_beat,
            "the cases run at the last beat"
        );
        for line in &words {
            match line.first().copied() {
                Some("clock") => {
                    assert_eq!(line[1], "step");
                    out.clock_step = line[2].parse().expect("step");
                    assert_eq!(line[3], "frequency");
                    out.clock_frequency = line[4].parse().expect("frequency");
                }
                Some("shape") => {
                    out.parts.push(Part {
                        local: line[1].parse().expect("local"),
                        sphere: line[3] == "sphere",
                        size: triple(line, "size"),
                        position: triple(line, "pos"),
                        rotation: quad(line, "rot"),
                        physical: line[field(line, "physical")] == "1",
                        link: line[field(line, "link")].parse().expect("link"),
                        density: f32::from_bits(hex(line[field(line, "density")])),
                        restitution: f32::from_bits(hex(line[field(line, "restitution")])),
                    });
                }
                Some("link") => out.links.push((
                    line[1].parse().expect("beat"),
                    line[2].parse().expect("child"),
                    line[3].parse().expect("root"),
                )),
                Some("state") => out.states.push(StateLine {
                    beat: line[1].parse().expect("beat"),
                    local: line[2].parse().expect("local"),
                    position: triple(line, "pos"),
                    rotation: quad(line, "rot"),
                    velocity: triple(line, "vel"),
                    angular: triple(line, "ang"),
                }),
                Some("remove") => out.removals.push((
                    line[1].parse().expect("beat"),
                    line[2].parse().expect("local"),
                )),
                Some("case") => {
                    assert!(
                        out.cases.iter().all(|case: &Case| case.name != line[1]),
                        "case {} twice",
                        line[1]
                    );
                    assert_eq!(line[2], "actor", "the case names its actor");
                    out.cases.push(Case {
                        name: line[1].to_owned(),
                        actor: line[3].parse().expect("actor"),
                        camera: triple(line, "camera"),
                        offset: triple(line, "offset"),
                        avoffset: triple(line, "avoffset"),
                        status: 0,
                        part: 0,
                        reply_offset: [0; 3],
                        reply_rot: [0; 4],
                        sim: [0; 4],
                        script: 0,
                        moved: 0,
                    });
                }
                Some("reply") => {
                    let case = out.cases.last_mut().expect("a case before its reply");
                    assert_eq!(case.name, line[1], "the reply names its case");
                    assert_eq!(line[2], "rc");
                    assert_eq!(line[3], "1", "{}: the gate answered", case.name);
                    assert_eq!(line[4], "calls");
                    assert_eq!(line[5], "1", "{}: the callback fired once", case.name);
                    case.status = line[field(line, "status")].parse().expect("status");
                    case.part = line[field(line, "part")].parse().expect("part");
                    let start = field(line, "offset");
                    case.reply_offset = std::array::from_fn(|index| hex(line[start + index]));
                    let start = field(line, "rot");
                    case.reply_rot = std::array::from_fn(|index| hex(line[start + index]));
                }
                Some("counters") => {
                    let case = out.cases.last_mut().expect("a case before its counters");
                    assert_eq!(case.name, line[1], "the counters name their case");
                    // `counters <name> sim <casts> <refused> <cut> <ticks> script <n> moved <n>`:
                    // found by name, not by position, so a name with a space in it
                    // could not shift the numbers.
                    let at = line
                        .iter()
                        .position(|word| *word == "sim")
                        .expect("sim on the counters line");
                    case.sim =
                        std::array::from_fn(|index| line[at + 1 + index].parse().expect("counter"));
                    let at = line
                        .iter()
                        .position(|word| *word == "script")
                        .expect("script on the counters line");
                    case.script = line[at + 1].parse().expect("script casts");
                    let at = line
                        .iter()
                        .position(|word| *word == "moved")
                        .expect("moved on the counters line");
                    case.moved = line[at + 1].parse().expect("moved");
                }
                _ => {}
            }
        }
        assert_eq!(out.parts.len(), 12, "the twelve parts");
        assert_eq!(out.states.len(), 4, "the four physical parts");
        assert_eq!(out.cases.len(), 18, "the eighteen cases");
        assert_eq!(out.links.len(), 2, "the two links");
        assert_eq!(out.removals.len(), 1, "the one removal");
        assert_eq!(
            out.clock_step, 250,
            "the clock's step, as the budgets' recording has it"
        );
        assert_eq!(
            out.clock_frequency,
            crate::ray_budget::test_clock::FREQUENCY,
            "the clock's frequency"
        );
        out
    }

    /// A recorded part as the scene takes it. The harness's wood material is
    /// friction 0.6 and restitution 0.5 (`SceneObjectPart.AddToPhysics`, which
    /// the recording does not carry; its restitution it does), the gravity
    /// factor 1 and the buoyancy 0 it sets on every part, and a physical
    /// part's body is dynamic with its recorded density. Every part is placed
    /// as its own root, as `AddPart` without a link leaves it — the `link`
    /// lines are what join the pairs, at their beat.
    fn scene_prim(part: &Part) -> crate::ScenePrim {
        crate::ScenePrim {
            local: part.local,
            shape: if part.sphere {
                crate::ScenePrimShape::Analytic(crate::AnalyticShape::Sphere {
                    radius: part.size[0] * 0.5,
                })
            } else {
                crate::ScenePrimShape::Analytic(crate::AnalyticShape::Box {
                    half: [part.size[0] * 0.5, part.size[1] * 0.5, part.size[2] * 0.5],
                })
            },
            position: part.position,
            rotation: part.rotation,
            sensor: false,
            phantom: false,
            physical: part.physical,
            convex: false,
            shape_none: false,
            dynamics: part.physical.then_some(crate::PrimDynamics {
                density: part.density,
                gravity_modifier: 1.0,
                buoyancy: 0.0,
            }),
            link_root: part.local,
            friction: 0.6,
            restitution: part.restitution,
        }
    }

    /// The recorded comparison (`fixtures/jolt-record/sit-ray.txt`): the same
    /// twelve parts, the same links and removals, the same heartbeats, and
    /// every Sit call through [`crate::Physics::sit_ray`] on the queue the
    /// region uses — the answer compared bit for bit against what the pinned
    /// module's callback received, and the budget counters and the clock's own
    /// movement across each call against what the recording charged.
    ///
    /// The pairs' settled poses are compared before the cases run, so a case
    /// never meets a timeline the recording did not have. A sphere rule that
    /// forgot the child's own shape, a wide top that walked the wrong azimuths,
    /// an edge walk that stopped one ray early, a weld resolution that let the
    /// child's faces answer the root's cast — every one of them moves the
    /// status, the offset bits, the cast count or the settled pose this test
    /// compares, and the hand-computable seats of the small spheres pin the
    /// branch itself (`the_sit_recording_carries_every_branch`).
    #[test]
    fn the_sit_recording_replays_to_the_same_answers() {
        let recording = recording();
        let dt = 1.0 / recording.rate_hz as f32;
        let config = ferroan_config::Config::parse(&format!(
            "[Startup]\nphysics = Jolt\n[Jolt]\nPhysicsStepRate = {}\n\
             RayCastBudgetMs = 1000\nRayCastSimulatorBudgetMs = 1000\n",
            recording.step_rate
        ))
        .expect("config");
        let clock = std::sync::Arc::new(crate::ray_budget::test_clock::StepClock::new(
            recording.clock_step,
        ));
        let physics = crate::Physics::start_with_clock(&config, dt, clock.clone()).expect("thread");
        let cells = crate::native::REGION_METRES.pow(2);
        physics
            .set_scene_terrain(&vec![recording.terrain; cells])
            .expect("terrain");
        let placed: Vec<crate::ScenePrim> = recording.parts.iter().map(scene_prim).collect();
        // The `link` a shape line names is the root the `link` line joins it
        // to, and every other part is its own root. A fixture whose two lines
        // disagreed would place a part pre-welded and refuse the link below.
        for part in &recording.parts {
            let linked: Vec<u32> = recording
                .links
                .iter()
                .filter(|(_, child, _)| *child == part.local)
                .map(|(_, _, root)| *root)
                .collect();
            match linked.len() {
                0 => assert_eq!(
                    part.link, part.local,
                    "local {:X} is its own root",
                    part.local
                ),
                1 => assert_eq!(
                    part.link, linked[0],
                    "local {:X} names the link line's root",
                    part.local
                ),
                _ => panic!("local {:X} is linked twice", part.local),
            }
        }
        assert_eq!(
            physics.sync_scene_prims(Vec::new(), placed).expect("sync"),
            recording.parts.len()
        );

        // The heartbeats, the links where the recording made them, and the
        // pairs' settled poses at the sit beat before any case runs.
        for beat in 0..recording.sit_beat {
            for (link_beat, child, root) in &recording.links {
                if *link_beat == beat {
                    assert!(
                        physics.link_scene_prim(*child, *root).expect("link"),
                        "beat {beat}: the link of {child} was refused"
                    );
                }
            }
            physics.heartbeat(f64::from(dt)).expect("heartbeat");
        }
        let mut wrong: Vec<String> = Vec::new();
        for state in &recording.states {
            let Some(got) = physics.scene_prim_state(state.local).expect("read") else {
                wrong.push(format!(
                    "beat {} local {:X} is not in the scene",
                    state.beat, state.local
                ));
                continue;
            };
            for (name, want, got_value) in [
                ("pos", state.position, got.position),
                ("vel", state.velocity, got.velocity),
                ("ang", state.angular, got.angular),
            ] {
                if [bits(want[0]), bits(want[1]), bits(want[2])]
                    != [bits(got_value[0]), bits(got_value[1]), bits(got_value[2])]
                {
                    wrong.push(format!(
                        "beat {} {:X} {name}: got {:08X},{:08X},{:08X} want {:08X},{:08X},{:08X}",
                        state.beat,
                        state.local,
                        bits(got_value[0]),
                        bits(got_value[1]),
                        bits(got_value[2]),
                        bits(want[0]),
                        bits(want[1]),
                        bits(want[2]),
                    ));
                }
            }
            if [
                bits(state.rotation[0]),
                bits(state.rotation[1]),
                bits(state.rotation[2]),
                bits(state.rotation[3]),
            ] != [
                bits(got.rotation[0]),
                bits(got.rotation[1]),
                bits(got.rotation[2]),
                bits(got.rotation[3]),
            ] {
                wrong.push(format!(
                    "beat {} {:X} rot: got {:08X},{:08X},{:08X},{:08X} want {:08X},{:08X},{:08X},{:08X}",
                    state.beat,
                    state.local,
                    bits(got.rotation[0]),
                    bits(got.rotation[1]),
                    bits(got.rotation[2]),
                    bits(got.rotation[3]),
                    bits(state.rotation[0]),
                    bits(state.rotation[1]),
                    bits(state.rotation[2]),
                    bits(state.rotation[3]),
                ));
            }
        }
        assert!(wrong.is_empty(), "{}", wrong.join("\n"));

        // The removal, then every case in the recording's order, each one's
        // answer and its budget deltas against the recording's.
        for (beat, local) in &recording.removals {
            assert_eq!(*beat, recording.sit_beat, "the removal is at the sit beat");
            physics
                .sync_scene_prims(vec![*local], Vec::new())
                .expect("remove");
        }
        for case in &recording.cases {
            let before = physics.ray_budget_report().expect("report");
            let read_before = clock.readings();
            let answer = physics
                .sit_ray(case.actor, case.camera, case.offset, case.avoffset)
                .expect("answered on the thread");
            let after = physics.ray_budget_report().expect("report");
            let label = case.name.as_str();
            assert_eq!(answer.status, case.status, "{label}: status");
            assert_eq!(answer.part_id, case.part, "{label}: part id");
            for axis in 0..3 {
                assert_eq!(
                    bits(answer.offset[axis]),
                    case.reply_offset[axis],
                    "{label}: offset"
                );
            }
            for axis in 0..4 {
                assert_eq!(
                    bits(answer.orientation[axis]),
                    case.reply_rot[axis],
                    "{label}: orientation"
                );
            }
            let got_sim = [
                after.stats.simulator.casts - before.stats.simulator.casts,
                after.stats.simulator.refused - before.stats.simulator.refused,
                after.stats.simulator.cut_short - before.stats.simulator.cut_short,
                after.stats.simulator.ticks_total - before.stats.simulator.ticks_total,
            ];
            assert_eq!(got_sim, case.sim, "{label}: the simulator budget's deltas");
            assert_eq!(
                after.stats.script.casts - before.stats.script.casts,
                case.script,
                "{label}: the script budget's casts"
            );
            assert_eq!(
                clock.readings() - read_before,
                case.moved,
                "{label}: the clock's own movement"
            );
        }
    }

    /// What the recording carries, case by case: the four statuses, the branch
    /// each case runs, the ids the callback receives, the answers that pass the
    /// caller's offset through untouched, and the hand-computable seats. A
    /// recording in which every case missed, or in which the welded pair went
    /// unanswered, would replay green above and prove nothing; these are the
    /// numbers that say it did not.
    #[test]
    fn the_sit_recording_carries_every_branch() {
        let recording = recording();
        let case = |name: &str| -> &Case {
            recording
                .cases
                .iter()
                .find(|case| case.name == name)
                .unwrap_or_else(|| panic!("no case {name}"))
        };
        let identity = [0u32, 0, 0, 0x3F80_0000];

        // All four statuses appear, and each case runs the branch its geometry
        // puts it in: the wide top's no-edge answer on the slab and the wide
        // sphere's top, the seat off an edge on the box's top and the walks,
        // the no-surface answer on the underside and the miss, the ignore on
        // the degenerate ray, the removed part and the null actor.
        let statuses: std::collections::BTreeSet<i32> =
            recording.cases.iter().map(|case| case.status).collect();
        assert_eq!(
            statuses,
            [-1, 0, 1, 3].into_iter().collect(),
            "the four statuses"
        );
        let expected = [
            ("slab-top-center", 3),
            ("box-top-edge", 1),
            ("box-side-walk", 1),
            ("box-underside", 0),
            ("camera-inside", 3),
            ("sphere-small", 1),
            ("sphere-low-projection", 1),
            ("sphere-wide-top", 3),
            ("sphere-mid", 1),
            ("tilt-45", 1),
            ("tall-side-walk", 1),
            ("degenerate-ray", -1),
            ("miss", 0),
            ("weld-child-top", 1),
            ("weld-root-covered", 1),
            ("weld-sphere-top", 1),
            ("removed", -1),
            ("null-actor", -1),
        ];
        for (name, status) in expected {
            assert_eq!(case(name).status, status, "{name}: the branch it runs");
        }
        // The part id is the part the cast ran at — and 0 for no actor.
        for recorded in &recording.cases {
            assert_eq!(
                recorded.part,
                if recorded.name == "null-actor" {
                    0
                } else {
                    recorded.actor
                },
                "{}: the part id",
                recorded.name
            );
        }

        // The ignore and the missed-ray answers pass the caller's own offset
        // through, with the identity. Three of them cast nothing at all — the
        // degenerate ray, the removed part and the null actor; the miss casts
        // once, its fundamental ray, and finds nothing.
        for name in ["degenerate-ray", "removed", "null-actor"] {
            let recorded = case(name);
            assert_eq!(
                recorded.reply_offset,
                {
                    let mut out = [0u32; 3];
                    for axis in 0..3 {
                        out[axis] = bits(recorded.offset[axis]);
                    }
                    out
                },
                "{name}: the caller's offset, on its bits"
            );
            assert_eq!(recorded.reply_rot, identity, "{name}: the identity");
            assert_eq!(recorded.sim[0], 0, "{name}: no cast");
            assert_eq!(recorded.moved, 0, "{name}: no reading");
        }
        let miss = case("miss");
        assert_eq!(
            miss.reply_offset,
            {
                let mut out = [0u32; 3];
                for axis in 0..3 {
                    out[axis] = bits(miss.offset[axis]);
                }
                out
            },
            "miss: the caller's offset, on its bits"
        );
        assert_eq!(miss.reply_rot, identity, "miss: the identity");
        assert_eq!(miss.sim[0], 1, "miss: the fundamental ray ran");
        // The underside refuses before the walk runs: one cast, the click ray.
        assert_eq!(case("box-underside").sim[0], 1, "the underside casts once");
        // The camera inside the box leaves by its top, and sits directly under
        // the click's own point: every azimuth's toCam horizontal is zero, so
        // each wide-top ray direction is zero, and RaycastActor answers a zero
        // direction without casting (the degenerate-ray case above is the same
        // fact from the other side). The case ran on its fundamental ray alone.
        assert_eq!(
            case("camera-inside").sim[0],
            1,
            "the zero-direction azimuths cast nothing"
        );
        // The seat's yaw from the zero-direction wide top: SitNorm is -0/-0,
        // and atan2(-0, -0) is -π, so the orientation is the half-turn
        // (0, 0, -1, ~0) and not the identity a +0/+0 reading would give. The
        // sign of the zeros on the click-to-camera vector decides it.
        assert_eq!(
            case("camera-inside").reply_rot[2],
            0xBF80_0000,
            "camera-inside: the half-turn from -0/-0"
        );

        // The hand-computable seats. The small sphere's rule puts the seat at
        // (0, 0, r) turned by no yaw, under the avatar's offset: the r 0.25
        // sphere answers (0.35, 0, 0.9) and the welded r 0.3 sphere answers
        // (0.35, 0, 0.95), both with the identity — the welded one through the
        // child's own shape kind and size, read off its cache. The wide
        // sphere's top mirrors the avatar's offset and raises it: the seat is
        // (-0.35, 0, 2.04) off the click at the top.
        // Each expected value is written independently of the implementation;
        // the guards say the arithmetic the implementation runs lands on the
        // same bits, so a mismatch below is a wrong seat, not a wrong literal.
        assert_eq!(
            bits(0.25f32 + 0.65f32),
            bits(0.9f32),
            "the guard: r + avatar height"
        );
        assert_eq!(
            bits(0.3f32 + 0.65f32),
            bits(0.95f32),
            "the guard: welded r + avatar height"
        );
        assert_eq!(
            bits(1.0f32 + 0.65f32 * 1.6f32),
            bits(2.04f32),
            "the guard: the raised wide-top offset"
        );
        for (name, z) in [("sphere-small", 0.9f32), ("weld-sphere-top", 0.95f32)] {
            let recorded = case(name);
            assert_eq!(recorded.status, 1, "{name}: seated");
            assert_eq!(
                recorded.reply_offset,
                [bits(0.35f32), bits(0.0f32), bits(z)],
                "{name}: the seat"
            );
            assert_eq!(recorded.reply_rot, identity, "{name}: no yaw");
        }
        let wide = case("sphere-wide-top");
        assert_eq!(
            wide.reply_offset,
            [bits(-0.35f32), bits(0.0f32), bits(2.04f32)],
            "sphere-wide-top: the mirrored, raised seat"
        );
        assert_eq!(wide.reply_rot, identity, "sphere-wide-top: no yaw");

        // The welded pair: the child's cast is answered on the root's compound
        // — its top seated through the wide top's four azimuths, five casts —
        // and the root's cast under the child keeps the root's own top face
        // rather than the child's side, which is a different branch and a
        // different answer than a whole-compound cast gives.
        assert_eq!(
            case("weld-child-top").sim[0],
            5,
            "weld-child-top: the casts"
        );
        assert_eq!(
            case("weld-root-covered").sim[0],
            case("weld-child-top").sim[0],
            "weld-root-covered: the casts"
        );
    }
}
