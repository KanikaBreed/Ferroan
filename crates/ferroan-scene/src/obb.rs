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
// Copyright (c) 2006-2016, openmetaverse.co
// All rights reserved.
//
// - Redistribution and use in source and binary forms, with or without
//   modification, are permitted provided that the following conditions are met:
//
// - Redistributions of source code must retain the above copyright notice, this
//   list of conditions and the following disclaimer.
// - Neither the name of the openmetaverse.co nor the names
//   of its contributors may be used to endorse or promote products derived from
//   this software without specific prior written permission.
//
// THIS SOFTWARE IS PROVIDED BY THE COPYRIGHT HOLDERS AND CONTRIBUTORS "AS IS"
// AND ANY EXPRESS OR IMPLIED WARRANTIES, INCLUDING, BUT NOT LIMITED TO, THE
// IMPLIED WARRANTIES OF MERCHANTABILITY AND FITNESS FOR A PARTICULAR PURPOSE
// ARE DISCLAIMED. IN NO EVENT SHALL THE COPYRIGHT OWNER OR CONTRIBUTORS BE
// LIABLE FOR ANY DIRECT, INDIRECT, INCIDENTAL, SPECIAL, EXEMPLARY, OR
// CONSEQUENTIAL DAMAGES (INCLUDING, BUT NOT LIMITED TO, PROCUREMENT OF
// SUBSTITUTE GOODS OR SERVICES; LOSS OF USE, DATA, OR PROFITS; OR BUSINESS
// INTERRUPTION) HOWEVER CAUSED AND ON ANY THEORY OF LIABILITY, WHETHER IN
// CONTRACT, STRICT LIABILITY, OR TORT (INCLUDING NEGLIGENCE OR OTHERWISE)
// ARISING IN ANY WAY OUT OF THE USE OF THIS SOFTWARE, EVEN IF ADVISED OF THE
// POSSIBILITY OF SUCH DAMAGE.
//
// Ported from SceneObjectPart.TestIntersectionOBB, SceneObjectGroup.TestIntersection
// and SceneGraph.GetClosestIntersectingPrim at Tranquillity
// c401bceecd1684832ae8ba86a31b5ee01a4ded7b, and OpenMetaverse.Types/Vector3.cs
// and Quaternion.cs at libopenmetaverse a3596616c1c8cf23d2cfb9c71e0b0b4dd36d7d6b.
// The filtered physics ray is P3.16b: `ferroan_physics::rez_ray` casts it,
// and this file's geometric trace is what a miss of that ray falls through
// to (`Scene.cs` 2535-2594 and 2595-2666).
// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT

//! Oriented-box ray test used while placing a new prim.

/// One part in world space. `rotation` is xyzw.
#[derive(Clone, Copy, Debug)]
pub(crate) struct TracePart {
    pub position: [f32; 3],
    pub rotation: [f32; 4],
    pub scale: [f32; 3],
}

/// A face the rectangular prism reported.
#[derive(Clone, Copy, Debug)]
pub(crate) struct ObbHit {
    pub ipoint: [f32; 3],
    pub normal: [f32; 3],
    /// Local face axis. Placement uses `normal`. The downward-ray test reads this.
    #[allow(dead_code)]
    pub aa_face: [f32; 3],
    pub distance: f32,
}

const AA_FACE: [[f32; 3]; 6] = [
    [1.0, 0.0, 0.0],
    [0.0, 1.0, 0.0],
    [-1.0, 0.0, 0.0],
    [0.0, -1.0, 0.0],
    [0.0, 0.0, 1.0],
    [0.0, 0.0, -1.0],
];

/// `GetClosestIntersectingPrim`: the nearest part whose hit is closer than 280
/// to that part's origin. `frontFacesOnly` is true and `faceCenters` is false.
pub(crate) fn closest_prim(
    origin: [f32; 3],
    direction: [f32; 3],
    parts: &[TracePart],
) -> Option<ObbHit> {
    let mut closest = 280.0_f32;
    let mut result = None;
    for part in parts {
        let Some(hit) = intersect_obb(origin, direction, part, true, false) else {
            continue;
        };
        if hit.distance < closest {
            closest = hit.distance;
            result = Some(hit);
        }
    }
    result
}

/// `TestIntersectionOBB`. `parentrot` is unused by the pin. A miss is `None`.
pub(crate) fn intersect_obb(
    origin: [f32; 3],
    direction: [f32; 3],
    part: &TracePart,
    front_faces_only: bool,
    face_centers: bool,
) -> Option<ObbHit> {
    let rotation = normalize_quat(part.rotation);
    let half = scale(part.scale, 0.5);
    let mut vertex = [[0.0; 3]; 8];
    let signs: [[f32; 3]; 8] = [
        [1.0, -1.0, 1.0],
        [1.0, 1.0, 1.0],
        [1.0, -1.0, -1.0],
        [1.0, 1.0, -1.0],
        [-1.0, 1.0, 1.0],
        [-1.0, 1.0, -1.0],
        [-1.0, -1.0, 1.0],
        [-1.0, -1.0, -1.0],
    ];
    for (index, sign) in signs.iter().enumerate() {
        let local = [half[0] * sign[0], half[1] * sign[1], half[2] * sign[2]];
        vertex[index] = add(part.position, rotate_vec(local, rotation));
    }
    // FaceD is assigned in the pin and only read by a commented log line.
    let mut face_a = [[0.0; 3]; 6];
    let mut face_b = [[0.0; 3]; 6];
    let mut face_c = [[0.0; 3]; 6];
    face_a[0] = vertex[0];
    face_b[3] = vertex[0];
    face_a[4] = vertex[0];
    face_b[0] = vertex[1];
    face_a[1] = vertex[1];
    face_c[4] = vertex[1];
    face_c[0] = vertex[2];
    face_c[5] = vertex[2];
    face_c[1] = vertex[3];
    face_a[5] = vertex[3];
    face_b[1] = vertex[4];
    face_a[2] = vertex[4];
    face_c[2] = vertex[5];
    face_b[5] = vertex[5];
    face_b[2] = vertex[6];
    face_a[3] = vertex[6];
    face_b[4] = vertex[6];
    face_c[3] = vertex[7];

    let mut normals = [[0.0; 3]; 6];
    for i in 0..6 {
        let am_ba = sub(face_a[i], face_b[i]);
        let am_bb = sub(face_b[i], face_c[i]);
        let cross = cross(am_bb, am_ba);
        normals[i] = div_len(cross);
    }

    let mut best_distance = 1024.0_f32;
    let mut best: Option<ObbHit> = None;
    for i in 0..6 {
        let d = dot(normals[i], face_b[i]);
        let c = dot(direction, normals[i]);
        if c == 0.0 {
            continue;
        }
        let a = (d - dot(origin, normals[i])) / c;
        if a < 0.0 {
            continue;
        }
        if dot(direction, normals[i]) < 0.0 || !front_faces_only {
            let q = add(origin, scale(direction, a));
            let distance = distance(q, part.position);
            if distance < best_distance {
                best_distance = distance;
                let (ipoint, normal) = if face_centers {
                    let mut scale_offset = 0.5;
                    if AA_FACE[i][0] != 0.0 {
                        scale_offset = half[0];
                    }
                    if AA_FACE[i][1] != 0.0 {
                        scale_offset = half[1];
                    }
                    if AA_FACE[i][2] != 0.0 {
                        scale_offset = half[2];
                    }
                    let scale_offset = scale_offset.abs();
                    let normal = rotate_vec(AA_FACE[i], rotation);
                    (add(part.position, scale(normal, scale_offset)), normal)
                } else {
                    (q, normals[i])
                };
                best = Some(ObbHit {
                    ipoint,
                    normal,
                    aa_face: AA_FACE[i],
                    distance,
                });
            }
        }
    }
    best
}

/// World pose of a part. A root uses its group position and rotation.
pub(crate) fn world_pose(
    group_position: [f32; 3],
    rotation: [f32; 4],
    offset: [f32; 3],
    scale: [f32; 3],
    parent_id: u32,
    root_position: [f32; 3],
    root_rotation: [f32; 4],
) -> TracePart {
    if parent_id == 0 {
        TracePart {
            position: group_position,
            rotation,
            scale,
        }
    } else {
        TracePart {
            position: add(root_position, rotate_vec(offset, root_rotation)),
            rotation: quat_mul(root_rotation, rotation),
            scale,
        }
    }
}

fn normalize_quat(q: [f32; 4]) -> [f32; 4] {
    let mag = q[0] * q[0] + q[1] * q[1] + q[2] * q[2] + q[3] * q[3];
    if mag > 1.0e-6 {
        let oomag = 1.0 / mag.sqrt();
        [q[0] * oomag, q[1] * oomag, q[2] * oomag, q[3] * oomag]
    } else {
        [0.0, 0.0, 0.0, 1.0]
    }
}

/// `Quaternion` multiply. An identity factor returns the other side.
pub(crate) fn quat_mul(a: [f32; 4], b: [f32; 4]) -> [f32; 4] {
    if a[3].abs() > 1.0 - 1.0e-6 {
        return b;
    }
    if b[3].abs() > 1.0 - 1.0e-6 {
        return a;
    }
    [
        a[3] * b[0] + a[0] * b[3] + a[1] * b[2] - a[2] * b[1],
        a[3] * b[1] + a[1] * b[3] + a[2] * b[0] - a[0] * b[2],
        a[3] * b[2] + a[2] * b[3] + a[0] * b[1] - a[1] * b[0],
        a[3] * b[3] - a[0] * b[0] - a[1] * b[1] - a[2] * b[2],
    ]
}

/// `Vector3 * Quaternion` (`Vector3.cs` 1557–1583, OpenMetaverse source at
/// the v1.2 tag; the pin ships the 1.2.9 package, whose operator this
/// transcription matches bit-for-bit on every recorded `GetInertiaData`
/// centre bit — the five `random-root` cases the regionstore fixture carries
/// take their inputs from explicit literals in the probe, and
/// `cargo xtask regionstore rotation-crosscheck` re-runs the 5000-rotation
/// comparison of the package's operator against this formula's transcription
/// from the repository): the matrix form. A plain
/// `v + w*t + q.xyz×t` rewrite of the same rotation rounds differently and
/// misses those bits.
pub(crate) fn rotate_vec(v: [f32; 3], rot: [f32; 4]) -> [f32; 3] {
    let (x, y, z, w) = (rot[0], rot[1], rot[2], rot[3]);
    let x2 = x + x;
    let y2 = y + y;
    let z2 = z + z;
    let wx2 = w * x2;
    let wy2 = w * y2;
    let wz2 = w * z2;
    let xx2 = x * x2;
    let xy2 = x * y2;
    let xz2 = x * z2;
    let yy2 = y * y2;
    let yz2 = y * z2;
    let zz2 = z * z2;
    [
        v[0] * (1.0 - yy2 - zz2) + v[1] * (xy2 - wz2) + v[2] * (xz2 + wy2),
        v[0] * (xy2 + wz2) + v[1] * (1.0 - xx2 - zz2) + v[2] * (yz2 - wx2),
        v[0] * (xz2 - wy2) + v[1] * (yz2 + wx2) + v[2] * (1.0 - xx2 - yy2),
    ]
}

fn add(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}

fn sub(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

fn scale(v: [f32; 3], factor: f32) -> [f32; 3] {
    [v[0] * factor, v[1] * factor, v[2] * factor]
}

fn dot(a: [f32; 3], b: [f32; 3]) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn cross(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [
        a[1] * b[2] - b[1] * a[2],
        a[2] * b[0] - b[2] * a[0],
        a[0] * b[1] - b[0] * a[1],
    ]
}

/// `Vector3.Length` on the scalar path: `MathF.Sqrt` of the squared length.
fn div_len(v: [f32; 3]) -> [f32; 3] {
    let len = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
    [v[0] / len, v[1] / len, v[2] / len]
}

/// `dir * (1 / dir.Length())`, the direction `GetNewRezLocation` passes to the ray.
pub(crate) fn unit_direction(v: [f32; 3]) -> [f32; 3] {
    let len = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
    let inv = 1.0 / len;
    [v[0] * inv, v[1] * inv, v[2] * inv]
}

/// `Vector3.Distance`: `(float)Math.Sqrt` of the squared distance.
fn distance(a: [f32; 3], b: [f32; 3]) -> f32 {
    let d = sub(a, b);
    let squared = f64::from(d[0] * d[0] + d[1] * d[1] + d[2] * d[2]);
    squared.sqrt() as f32
}

#[cfg(test)]
mod tests {
    use super::*;

    fn box_at(position: [f32; 3], scale: [f32; 3]) -> TracePart {
        TracePart {
            position,
            rotation: [0.0, 0.0, 0.0, 1.0],
            scale,
        }
    }

    #[test]
    fn a_downward_ray_hits_the_top_at_the_plane() {
        let part = box_at([200.0, 40.0, 22.25], [0.5, 0.5, 0.5]);
        let hit = intersect_obb([200.0, 40.0, 40.0], [0.0, 0.0, -1.0], &part, true, false)
            .expect("top face");
        assert_eq!(hit.ipoint, [200.0, 40.0, 22.5]);
        assert_eq!(hit.aa_face, [0.0, 0.0, 1.0]);
    }

    #[test]
    fn a_ray_going_away_from_the_box_misses() {
        let part = box_at([0.0, 0.0, 0.0], [1.0, 1.0, 1.0]);
        assert!(intersect_obb([5.0, 0.0, 0.0], [1.0, 0.0, 0.0], &part, true, false).is_none());
    }

    #[test]
    fn the_scene_trace_ignores_a_hit_farther_than_280() {
        let far = box_at([0.0, 300.0, 0.0], [1.0, 1.0, 1.0]);
        assert!(closest_prim([-10.0, 0.0, 0.0], [1.0, 0.0, 0.0], &[far]).is_none());
    }
}
