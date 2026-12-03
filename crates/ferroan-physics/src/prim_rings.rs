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
// (INCLUDING NEGLIGENCE OR OTHERWISE) ARISING IN ANY WAY OUT OF THE USE OF
// THIS SOFTWARE, EVEN IF ADVISED OF THE POSSIBILITY OF SUCH DAMAGE.
//
// Ported to Rust for Ferroan from
//   Source/OpenSim.Region.PhysicsModules.Meshing/Meshmerizer/Meshmerizer.cs
//   (TryGetPrimProfileRings 786-814, ExtrudePrimShape 821-911,
//   PrimMesh.Scale at the call 796)
//   and
//   Source/OpenSim.Region.PhysicsModules.Meshing/Meshmerizer/PrimMesher.cs
//   (Profile 608, AngleList.makeAngles 503, Path 1240, PrimMesh 1453,
//   Extrude 1703, ExtrudeLinear 2196, Scale 2398)
//   KanikaBreed/OpenSim-Tranquillity @ 41f18f983bb2bfc82e033fed410d361ba57d5aa4
// The mesher remains available under BSD-3-Clause and forms part of Ferroan's
// GPL-3.0-or-later work.
// Ferroan changes: Copyright (c) 2026 Ferroan contributors.
// SPDX-License-Identifier: BSD-3-Clause

//! Profile and path rings for one straight cut box.
//!
//! The box is `PrimitiveBaseShape.CreateBox` with `ProfileBegin` 9375, the
//! cut `CreateMesh` uses for an eight-face box. Hollow, shear, taper and
//! twist stay at that constructor's zeros. Circular extrusions, hollow and
//! the other profiles are later rows. Vertices and triangles stop at
//! `physics.prim-points` before those buffers grow.

use ferroan_diag::{Kind, PHYSICS_PRIM_POINTS, refuse};

/// Vertices, triangles and the ring angles of one extrusion share this cap.
const PRIM_POINTS: usize = 65_536;

/// Square profile. `ProfileShape.Square` is 1, and `CreateBox` stores that.
const BOX_SIDES: i32 = 4;

/// `HollowShape.Same` keeps the hollow ring on the outer side count.
const BOX_HOLLOW_SIDES: i32 = BOX_SIDES;

/// `CreateBox` stores path scale 100, which is taper 0.
const BOX_PATH_SCALE: i32 = 100;

/// A straight cut box: the protocol cut fields and the size `Scale` applies.
#[derive(Clone, Copy, Debug)]
pub struct CutBox {
    /// `PrimitiveBaseShape.ProfileBegin`.
    pub profile_begin: u16,
    /// `PrimitiveBaseShape.ProfileEnd`.
    pub profile_end: u16,
    /// `PrimitiveBaseShape.PathBegin`.
    pub path_begin: u16,
    /// `PrimitiveBaseShape.PathEnd`.
    pub path_end: u16,
    /// Size passed to `TryGetPrimProfileRings`, in metres.
    pub size: [f32; 3],
}

/// Rings and indexed triangles for one cut box.
///
/// `faces` lists `v1 v2 v3` in the order `Extrude` appends them. The first
/// layer's profile faces have had `v1` and `v3` swapped.
#[derive(Clone, Debug)]
pub struct PrimRings {
    /// One layer per path node.
    pub layer_count: u32,
    /// Vertices in one layer, including a centre vertex when the profile is cut.
    pub layer_vertex_count: u32,
    /// True when each layer starts at the profile centre.
    pub has_centre: bool,
    /// Outer-ring vertices in one layer.
    pub outer_vertex_count: u32,
    /// Hollow-ring vertices in one layer. Zero for this uncut-hollow box.
    pub hollow_vertex_count: u32,
    /// Profile angles in radians, measured before the layer is rotated.
    pub profile_angles: Vec<f32>,
    /// Turn about the path axis, one per layer. Zero on a straight path.
    pub layer_turns: Vec<f32>,
    /// Twist about the path direction, one per layer.
    pub layer_twists: Vec<f32>,
    /// Layer 0 first, scaled by [`CutBox::size`].
    pub vertices: Vec<[f32; 3]>,
    /// Indexed triangles, winding `v1 v2 v3`.
    pub faces: Vec<[u32; 3]>,
}

/// Extrude one straight cut box the way `TryGetPrimProfileRings` does.
///
/// `None` is a non-finite size, a profile `makeAngles` rejects, or a count
/// past `physics.prim-points`.
pub fn cut_box_rings(shape: &CutBox) -> Option<PrimRings> {
    if shape.size.iter().any(|value| !value.is_finite()) {
        return None;
    }
    let (profile_start, profile_end) = clamp_profile(shape.profile_begin, shape.profile_end);
    let path_begin = f32::from(shape.path_begin) * 2.0e-5;
    let path_end = 1.0 - f32::from(shape.path_end) * 2.0e-5;
    let hollow = 0.0_f32;
    let mut profile = build_profile(profile_start, profile_end, hollow)?;
    let has_centre = profile.coords.len() - profile.num_outer - profile.num_hollow > 0;
    let profile_angles = measure_profile_angles(&profile);
    // Square straight arm of Extrude. HollowShape.Same keeps hollow sides on
    // the outer count, so the 0.707 scale of a different hollow shape does not run.
    let _hollow_sides = BOX_HOLLOW_SIDES;
    let initial_profile_rot = 1.25_f32 * (std::f64::consts::PI as f32);
    rotate_coords(&mut profile.coords, &quat_axis_z(initial_profile_rot));

    let twist_begin = twist_radians(0);
    let twist_end = twist_radians(0);
    let mut steps = 1_i32;
    steps = add_twist_steps(steps, twist_begin, twist_end);
    let taper_x = (BOX_PATH_SCALE - 100) as f32 * 0.01;
    let taper_y = taper_x;
    let nodes = build_linear_path(
        path_begin,
        path_end,
        twist_begin,
        twist_end,
        taper_x,
        taper_y,
        steps,
    );
    if nodes.is_empty() {
        return None;
    }

    let has_profile_cut = profile_end - profile_start < 0.9999;
    let has_hollow = hollow > 0.001;
    let mut budget = PointBudget::new();
    let mut vertices = Vec::new();
    let mut faces = Vec::new();
    for (node_index, node) in nodes.iter().enumerate() {
        let mut layer_coords = profile.coords.clone();
        let mut layer_faces = profile.faces.clone();
        scale_xy(&mut layer_coords, node.x_scale, node.y_scale);
        rotate_coords(&mut layer_coords, &node.rotation);
        translate(&mut layer_coords, node.position);
        if node_index == 0 {
            flip_winding(&mut layer_faces);
        }
        let coords_len = i32::try_from(vertices.len()).ok()?;
        offset_faces(&mut layer_faces, coords_len)?;
        for coord in layer_coords {
            push_vertex(&mut vertices, &mut budget, coord)?;
        }
        let near_end = node.percent < path_begin + 0.01 || node.percent > path_end - 0.01;
        if near_end {
            for face in layer_faces {
                push_face(&mut faces, &mut budget, face)?;
            }
        }
        if node_index > 0 {
            push_side_faces(
                &mut faces,
                &mut budget,
                coords_len,
                i32::try_from(profile.coords.len()).ok()?,
                has_profile_cut,
                has_hollow,
            )?;
        }
    }
    scale_size(&mut vertices, shape.size);
    if budget.refused {
        return None;
    }
    Some(PrimRings {
        layer_count: u32::try_from(nodes.len()).ok()?,
        layer_vertex_count: u32::try_from(profile.coords.len()).ok()?,
        has_centre,
        outer_vertex_count: u32::try_from(profile.num_outer).ok()?,
        hollow_vertex_count: u32::try_from(profile.num_hollow).ok()?,
        profile_angles,
        layer_turns: nodes.iter().map(|node| node.turn).collect(),
        layer_twists: nodes.iter().map(|node| node.twist).collect(),
        vertices,
        faces,
    })
}

/// `ExtrudePrimShape` only repairs a negative begin or an end past 1.
/// `PrimMesh`'s constructor then applies its own clamps, in that order.
fn clamp_profile(begin: u16, end: u16) -> (f32, f32) {
    let mut profile_start = f32::from(begin) * 2.0e-5;
    let mut profile_end = 1.0 - f32::from(end) * 2.0e-5;
    if profile_start < 0.0 {
        profile_start = 0.0;
    }
    if profile_end > 1.0 {
        profile_end = 1.0;
    }
    if profile_start < 0.0 {
        profile_start = 0.0;
    }
    // Constructor order: an end above 1 comes down, then an end below 0.02 goes up.
    profile_end = profile_end.clamp(0.02, 1.0);
    if profile_start >= profile_end {
        profile_start = profile_end - 0.02;
    }
    (profile_start, profile_end)
}

fn twist_radians(degrees: i32) -> f32 {
    let two_pi = 2.0_f32 * (std::f64::consts::PI as f32);
    (degrees as f32) / 360.0 * two_pi
}

fn add_twist_steps(steps: i32, twist_begin: f32, twist_end: f32) -> i32 {
    let twist_total_abs = (twist_end - twist_begin).abs();
    if twist_total_abs > 0.01 {
        steps + (twist_total_abs * 3.66) as i32
    } else {
        steps
    }
}

struct Angle {
    angle: f32,
    x: f32,
    y: f32,
}

/// Square corners. `AngleList.angles4`, stored as `float`.
const ANGLES4: [Angle; 5] = [
    Angle {
        angle: 0.0,
        x: 1.0,
        y: 0.0,
    },
    Angle {
        angle: 0.25,
        x: 0.0,
        y: 1.0,
    },
    Angle {
        angle: 0.5,
        x: -1.0,
        y: 0.0,
    },
    Angle {
        angle: 0.75,
        x: 0.0,
        y: -1.0,
    },
    Angle {
        angle: 1.0,
        x: 1.0,
        y: 0.0,
    },
];

fn make_angles(sides: i32, mut start_angle: f32, mut stop_angle: f32) -> Option<Vec<Angle>> {
    if sides != BOX_SIDES || stop_angle <= start_angle {
        return None;
    }
    let two_pi = std::f64::consts::PI * 2.0;
    let two_pi_inv = 1.0_f32 / (two_pi as f32);
    start_angle *= two_pi_inv;
    stop_angle *= two_pi_inv;
    let start_index = (start_angle * (sides as f32)) as i32;
    let mut end_index = (ANGLES4.len() as i32) - 1;
    if stop_angle < 1.0 {
        end_index = (stop_angle * (sides as f32)) as i32 + 1;
    }
    if end_index == start_index {
        end_index += 1;
    }
    if start_index < 0 {
        return None;
    }
    let mut angles = Vec::new();
    let mut index = start_index;
    while index < end_index + 1 {
        let source = ANGLES4.get(usize::try_from(index).ok()?)?;
        angles.push(Angle {
            angle: source.angle,
            x: source.x,
            y: source.y,
        });
        index += 1;
    }
    if angles.len() < 2 {
        return None;
    }
    if start_angle > 0.0 {
        angles[0] = interpolate(start_angle, &angles[0], &angles[1]);
    }
    if stop_angle < 1.0 {
        let last = angles.len() - 1;
        let previous = angles[last - 1].clone_angle();
        let current = angles[last].clone_angle();
        angles[last] = interpolate(stop_angle, &previous, &current);
    }
    Some(angles)
}

impl Angle {
    fn clone_angle(&self) -> Self {
        Self {
            angle: self.angle,
            x: self.x,
            y: self.y,
        }
    }
}

fn interpolate(new_point: f32, p1: &Angle, p2: &Angle) -> Angle {
    let m = (new_point - p1.angle) / (p2.angle - p1.angle);
    Angle {
        angle: new_point,
        x: p1.x + m * (p2.x - p1.x),
        y: p1.y + m * (p2.y - p1.y),
    }
}

struct Profile {
    coords: Vec<[f32; 3]>,
    faces: Vec<[i32; 3]>,
    num_outer: usize,
    num_hollow: usize,
}

fn build_profile(profile_start: f32, profile_end: f32, hollow: f32) -> Option<Profile> {
    let sides = BOX_SIDES;
    // The mesher stores this literal. It is not `1/sqrt(2)`.
    #[allow(clippy::approx_constant)]
    let x_scale = 0.707107_f32;
    #[allow(clippy::approx_constant)]
    let y_scale = 0.707107_f32;
    let two_pi = 2.0_f32 * (std::f64::consts::PI as f32);
    let angles = make_angles(sides, profile_start * two_pi, profile_end * two_pi)?;
    let num_outer = angles.len();
    let has_hollow = hollow > 0.0;
    let has_profile_cut = profile_start > 0.0 || profile_end < 1.0;
    let simple_face = sides < 5 && !has_hollow && !has_profile_cut;
    let mut coords = Vec::new();
    let mut faces = Vec::new();
    if !has_hollow && !simple_face {
        coords.push([0.0, 0.0, 0.0]);
    }
    for (index, angle) in angles.iter().enumerate() {
        coords.push([angle.x * x_scale, angle.y * y_scale, 0.0]);
        if !has_hollow && !simple_face && angle.angle > 0.0001 {
            let index = i32::try_from(index).ok()?;
            faces.push([0, index, index + 1]);
        }
    }
    if simple_face && sides == 4 {
        faces.push([0, 1, 2]);
        faces.push([0, 2, 3]);
    }
    Some(Profile {
        coords,
        faces,
        num_outer,
        num_hollow: 0,
    })
}

fn measure_profile_angles(profile: &Profile) -> Vec<f32> {
    let mut angles = vec![0.0_f32; profile.coords.len()];
    if profile.num_outer == 0 {
        return angles;
    }
    let centre = profile.coords.len() - profile.num_outer - profile.num_hollow;
    let mut previous = f64::NEG_INFINITY;
    let mut zero = 0.0_f64;
    for k in 0..profile.num_outer {
        let coord = profile.coords[centre + k];
        let mut angle = f64::atan2(f64::from(coord[1]), f64::from(coord[0]));
        if k == 0 {
            zero = angle;
        } else {
            while angle < previous - 1.0e-4 {
                angle += 2.0 * std::f64::consts::PI;
            }
        }
        previous = angle;
        angles[centre + k] = (angle - zero) as f32;
    }
    angles
}

struct PathNode {
    position: [f32; 3],
    rotation: Quat,
    x_scale: f32,
    y_scale: f32,
    percent: f32,
    turn: f32,
    twist: f32,
}

fn build_linear_path(
    path_begin: f32,
    path_end: f32,
    twist_begin: f32,
    twist_end: f32,
    mut taper_x: f32,
    mut taper_y: f32,
    mut steps: i32,
) -> Vec<PathNode> {
    taper_x = taper_x.clamp(-0.999, 0.999);
    taper_y = taper_y.clamp(-0.999, 0.999);
    steps = add_twist_steps(steps, twist_begin, twist_end);
    if steps <= 0 {
        return Vec::new();
    }
    let length = path_end - path_begin;
    let steps_f = steps as f32;
    let step_size = length / steps_f;
    let percent_multiplier = step_size * 0.999999;
    let shear_x = 0.0_f32;
    let shear_y = 0.0_f32;
    let mut x_offset = shear_x * path_begin;
    let mut y_offset = shear_y * path_begin;
    let mut z_offset = -0.5_f32;
    let x_increment = shear_x * length / steps_f;
    let y_increment = shear_y * length / steps_f;
    let mut percent = path_begin;
    z_offset += percent;
    let twist_total = twist_end - twist_begin;
    let mut step = 0_i32;
    let mut done = false;
    let mut nodes = Vec::new();
    while !done {
        let x_scale = taper_scale(taper_x, percent);
        let y_scale = taper_scale(taper_y, percent);
        let twist = twist_begin + twist_total * percent;
        nodes.push(PathNode {
            position: [x_offset, y_offset, z_offset],
            rotation: quat_axis_z(twist),
            x_scale,
            y_scale,
            percent,
            turn: 0.0,
            twist,
        });
        if step < steps {
            step += 1;
            percent += percent_multiplier;
            x_offset += x_increment;
            y_offset += y_increment;
            z_offset += step_size;
            if percent > path_end {
                done = true;
            }
        } else {
            done = true;
        }
    }
    nodes
}

fn taper_scale(taper: f32, percent: f32) -> f32 {
    if taper == 0.0 {
        1.0
    } else if taper > 0.0 {
        1.0 - percent * taper
    } else {
        1.0 + (1.0 - percent) * taper
    }
}

fn push_side_faces(
    faces: &mut Vec<[u32; 3]>,
    budget: &mut PointBudget,
    coords_len: i32,
    num_verts: i32,
    has_profile_cut: bool,
    has_hollow: bool,
) -> Option<()> {
    let mut start_vert = coords_len + 1;
    let end_vert = coords_len.checked_add(num_verts)?;
    if BOX_SIDES < 5 || has_profile_cut || has_hollow {
        start_vert -= 1;
    }
    let mut i = start_vert;
    while i < end_vert {
        let mut i_next = i + 1;
        if i == end_vert - 1 {
            i_next = start_vert;
        }
        push_face(faces, budget, [i, i - num_verts, i_next])?;
        push_face(faces, budget, [i_next, i - num_verts, i_next - num_verts])?;
        i += 1;
    }
    Some(())
}

fn scale_xy(coords: &mut [[f32; 3]], x_scale: f32, y_scale: f32) {
    for coord in coords {
        coord[0] *= x_scale;
        coord[1] *= y_scale;
    }
}

fn translate(coords: &mut [[f32; 3]], offset: [f32; 3]) {
    for coord in coords {
        coord[0] += offset[0];
        coord[1] += offset[1];
        coord[2] += offset[2];
    }
}

fn rotate_coords(coords: &mut [[f32; 3]], rotation: &Quat) {
    for coord in coords {
        *coord = mul_quat(*coord, rotation);
    }
}

fn flip_winding(faces: &mut [[i32; 3]]) {
    for face in faces {
        face.swap(2, 0);
    }
}

fn offset_faces(faces: &mut [[i32; 3]], amount: i32) -> Option<()> {
    for face in faces {
        face[0] = face[0].checked_add(amount)?;
        face[1] = face[1].checked_add(amount)?;
        face[2] = face[2].checked_add(amount)?;
    }
    Some(())
}

fn scale_size(coords: &mut [[f32; 3]], size: [f32; 3]) {
    for coord in coords {
        coord[0] *= size[0];
        coord[1] *= size[1];
        coord[2] *= size[2];
    }
}

struct Quat {
    x: f32,
    y: f32,
    z: f32,
    w: f32,
}

fn quat_axis_z(angle: f32) -> Quat {
    let axis = [0.0_f32, 0.0, 1.0];
    let axis = normalize(axis);
    let half = angle * 0.5;
    let c = f64::from(half).cos() as f32;
    let s = f64::from(half).sin() as f32;
    let mut quat = Quat {
        x: axis[0] * s,
        y: axis[1] * s,
        z: axis[2] * s,
        w: c,
    };
    quat.normalize();
    quat
}

impl Quat {
    fn length(&self) -> f32 {
        let sum = self.x * self.x + self.y * self.y + self.z * self.z + self.w * self.w;
        f64::from(sum).sqrt() as f32
    }

    fn normalize(&mut self) {
        const MAG_THRESHOLD: f32 = 0.0000001;
        let mag = self.length();
        if mag > MAG_THRESHOLD {
            let oomag = 1.0 / mag;
            self.x *= oomag;
            self.y *= oomag;
            self.z *= oomag;
            self.w *= oomag;
        } else {
            self.x = 0.0;
            self.y = 0.0;
            self.z = 0.0;
            self.w = 1.0;
        }
    }
}

fn normalize(coord: [f32; 3]) -> [f32; 3] {
    const MAG_THRESHOLD: f32 = 0.0000001;
    let sum = coord[0] * coord[0] + coord[1] * coord[1] + coord[2] * coord[2];
    let mag = f64::from(sum).sqrt() as f32;
    if mag > MAG_THRESHOLD {
        let oomag = 1.0 / mag;
        [coord[0] * oomag, coord[1] * oomag, coord[2] * oomag]
    } else {
        [0.0, 0.0, 0.0]
    }
}

/// `Coord * Quat` from `PrimMesher.cs`.
fn mul_quat(v: [f32; 3], q: &Quat) -> [f32; 3] {
    let x = q.w * q.w * v[0] + 2.0 * q.y * q.w * v[2] - 2.0 * q.z * q.w * v[1]
        + q.x * q.x * v[0]
        + 2.0 * q.y * q.x * v[1]
        + 2.0 * q.z * q.x * v[2]
        - q.z * q.z * v[0]
        - q.y * q.y * v[0];
    let y =
        2.0 * q.x * q.y * v[0] + q.y * q.y * v[1] + 2.0 * q.z * q.y * v[2] + 2.0 * q.w * q.z * v[0]
            - q.z * q.z * v[1]
            + q.w * q.w * v[1]
            - 2.0 * q.x * q.w * v[2]
            - q.x * q.x * v[1];
    let z = 2.0 * q.x * q.z * v[0] + 2.0 * q.y * q.z * v[1] + q.z * q.z * v[2]
        - 2.0 * q.w * q.y * v[0]
        - q.y * q.y * v[2]
        + 2.0 * q.w * q.x * v[1]
        - q.x * q.x * v[2]
        + q.w * q.w * v[2];
    [x, y, z]
}

struct PointBudget {
    used: usize,
    refused: bool,
}

impl PointBudget {
    fn new() -> Self {
        Self {
            used: 0,
            refused: false,
        }
    }

    fn charge(&mut self, more: usize) -> Option<()> {
        let Some(next) = self.used.checked_add(more) else {
            self.refuse_overflow();
            return None;
        };
        if next > PRIM_POINTS {
            self.refused = true;
            refuse(
                PHYSICS_PRIM_POINTS,
                Kind::Hard,
                PRIM_POINTS as u64,
                u64::try_from(next).unwrap_or(u64::MAX),
                "physics.prim-rings",
            );
            return None;
        }
        self.used = next;
        Some(())
    }

    fn refuse_overflow(&mut self) {
        self.refused = true;
        refuse(
            PHYSICS_PRIM_POINTS,
            Kind::Hard,
            PRIM_POINTS as u64,
            u64::MAX,
            "physics.prim-rings",
        );
    }

    fn refund(&mut self, more: usize) {
        self.used = self.used.saturating_sub(more);
    }
}

fn push_vertex(
    vertices: &mut Vec<[f32; 3]>,
    budget: &mut PointBudget,
    coord: [f32; 3],
) -> Option<()> {
    budget.charge(1)?;
    if vertices.try_reserve_exact(1).is_err() {
        budget.refund(1);
        return None;
    }
    vertices.push(coord);
    Some(())
}

fn push_face(faces: &mut Vec<[u32; 3]>, budget: &mut PointBudget, face: [i32; 3]) -> Option<()> {
    if face.iter().any(|index| *index < 0) {
        return None;
    }
    let stored = [
        u32::try_from(face[0]).ok()?,
        u32::try_from(face[1]).ok()?,
        u32::try_from(face[2]).ok()?,
    ];
    budget.charge(1)?;
    if faces.try_reserve_exact(1).is_err() {
        budget.refund(1);
        return None;
    }
    faces.push(stored);
    Some(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cut_box_rings_match_the_pinned_profile() {
        let path = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../fixtures/jolt-file/rings/cut-box.txt");
        let text = std::fs::read_to_string(&path).expect("rings fixture");
        let fixture = parse_fixture(&text);
        assert_eq!(fixture.profile_begin, 9375);
        assert_eq!(fixture.profile_end, 0);
        assert_eq!(fixture.path_begin, 0);
        assert_eq!(fixture.path_end, 0);
        assert_eq!(fixture.profile_curve, 1);
        assert_eq!(fixture.path_curve, 16);
        assert_eq!(fixture.hollow, 0);
        assert_eq!(
            fixture.size_bits,
            [2.0f32.to_bits(), 3.0f32.to_bits(), 4.0f32.to_bits()]
        );
        let got = cut_box_rings(&CutBox {
            profile_begin: fixture.profile_begin,
            profile_end: fixture.profile_end,
            path_begin: fixture.path_begin,
            path_end: fixture.path_end,
            size: [
                f32::from_bits(fixture.size_bits[0]),
                f32::from_bits(fixture.size_bits[1]),
                f32::from_bits(fixture.size_bits[2]),
            ],
        })
        .expect("cut box");
        assert_eq!(got.layer_count, fixture.layer_count);
        assert_eq!(got.layer_vertex_count, fixture.layer_vertex_count);
        assert_eq!(got.has_centre, fixture.has_centre);
        assert_eq!(got.outer_vertex_count, fixture.outer_vertex_count);
        assert_eq!(got.hollow_vertex_count, fixture.hollow_vertex_count);
        assert_eq!(bits_of(&got.profile_angles), fixture.angles);
        assert_eq!(bits_of(&got.layer_turns), fixture.turns);
        assert_eq!(bits_of(&got.layer_twists), fixture.twists);
        assert_eq!(vertex_bits(&got.vertices), fixture.vertices);
        assert_eq!(got.faces, fixture.faces);
        assert!(got.has_centre);
        assert_eq!(got.hollow_vertex_count, 0);
        assert!(got.layer_count >= 2);
        assert_eq!(digest(&got), fixture.digest);
        // The bottom cap is the profile fan with v1 and v3 swapped, so the
        // first stored face is that flipped fan and the top cap follows it.
        assert_eq!(got.faces[0], fixture.faces[0]);
        assert_eq!(
            *got.faces.last().expect("face"),
            *fixture.faces.last().expect("face")
        );
    }

    #[test]
    fn a_non_finite_size_is_rejected() {
        let _guard = limits_lock();
        let before = limit_hits(PHYSICS_PRIM_POINTS);
        let mut shape = cut_box();
        shape.size[2] = f32::NAN;
        assert!(cut_box_rings(&shape).is_none());
        shape.size[2] = f32::INFINITY;
        assert!(cut_box_rings(&shape).is_none());
        assert_eq!(limit_hits(PHYSICS_PRIM_POINTS), before);
    }

    #[test]
    fn a_ring_past_the_point_budget_is_refused() {
        let _guard = limits_lock();
        let before = limit_hits(PHYSICS_PRIM_POINTS);
        let mut budget = PointBudget::new();
        assert!(budget.charge(PRIM_POINTS).is_some());
        assert!(budget.charge(1).is_none());
        assert!(budget.refused);
        assert!(limit_hits(PHYSICS_PRIM_POINTS) > before);
    }

    fn cut_box() -> CutBox {
        CutBox {
            profile_begin: 9375,
            profile_end: 0,
            path_begin: 0,
            path_end: 0,
            size: [2.0, 3.0, 4.0],
        }
    }

    struct Fixture {
        profile_begin: u16,
        profile_end: u16,
        path_begin: u16,
        path_end: u16,
        profile_curve: u8,
        path_curve: u8,
        hollow: u16,
        size_bits: [u32; 3],
        layer_count: u32,
        layer_vertex_count: u32,
        has_centre: bool,
        outer_vertex_count: u32,
        hollow_vertex_count: u32,
        angles: Vec<u32>,
        turns: Vec<u32>,
        twists: Vec<u32>,
        vertices: Vec<[u32; 3]>,
        faces: Vec<[u32; 3]>,
        digest: String,
    }

    fn parse_fixture(text: &str) -> Fixture {
        let mut lines = text.lines();
        assert_eq!(lines.next(), Some("format 1"));
        assert_eq!(lines.next(), Some("method TryGetPrimProfileRings"));
        assert_eq!(lines.next(), Some("source Meshmerizer.cs 786-814"));
        assert_eq!(lines.next(), Some("source_extrude Meshmerizer.cs 821-911"));
        assert_eq!(lines.next(), Some("source_profile PrimMesher.cs 608"));
        assert_eq!(lines.next(), Some("source_angles PrimMesher.cs 503"));
        assert_eq!(lines.next(), Some("source_path PrimMesher.cs 1240"));
        assert_eq!(lines.next(), Some("source_mesh PrimMesher.cs 1453"));
        assert_eq!(lines.next(), Some("source_extrude_fn PrimMesher.cs 1703"));
        assert_eq!(lines.next(), Some("case cut-box"));
        assert_eq!(lines.next(), Some("winding v1 v2 v3"));
        assert_eq!(lines.next(), Some("bottom_cap flip v1 with v3"));
        let profile_begin = keyed_u16(lines.next(), "profile_begin");
        let profile_end = keyed_u16(lines.next(), "profile_end");
        let path_begin = keyed_u16(lines.next(), "path_begin");
        let path_end = keyed_u16(lines.next(), "path_end");
        let profile_curve = keyed_u16(lines.next(), "profile_curve") as u8;
        let path_curve = keyed_u16(lines.next(), "path_curve") as u8;
        let hollow = keyed_u16(lines.next(), "hollow");
        let size_bits = keyed_hex3(lines.next(), "size");
        assert_eq!(lines.next(), Some("lod 16"));
        let layer_count = keyed_u32(lines.next(), "layer_count");
        let layer_vertex_count = keyed_u32(lines.next(), "layer_vertex_count");
        let has_centre = lines.next() == Some("has_centre true");
        let outer_vertex_count = keyed_u32(lines.next(), "outer_vertex_count");
        let hollow_vertex_count = keyed_u32(lines.next(), "hollow_vertex_count");
        let angles = keyed_hex_list(lines.next(), "angles");
        let turns = keyed_hex_list(lines.next(), "turns");
        let twists = keyed_hex_list(lines.next(), "twists");
        let vertex_count = keyed_u32(lines.next(), "vertex_count") as usize;
        assert_eq!(lines.next(), Some("vertices"));
        let mut vertices = Vec::new();
        for _ in 0..vertex_count {
            let line = lines.next().expect("vertex");
            let mut parts = line.split(' ');
            vertices.push([
                hex_u32(parts.next().expect("x")),
                hex_u32(parts.next().expect("y")),
                hex_u32(parts.next().expect("z")),
            ]);
            assert!(parts.next().is_none());
        }
        let face_count = keyed_u32(lines.next(), "face_count") as usize;
        assert_eq!(lines.next(), Some("faces"));
        let mut faces = Vec::new();
        for _ in 0..face_count {
            let line = lines.next().expect("face");
            let mut parts = line.split(' ');
            faces.push([
                parts.next().expect("v1").parse().expect("v1"),
                parts.next().expect("v2").parse().expect("v2"),
                parts.next().expect("v3").parse().expect("v3"),
            ]);
            assert!(parts.next().is_none());
        }
        let digest = keyed_string(lines.next(), "digest");
        assert_eq!(lines.next(), Some("byte_order little-endian"));
        assert_eq!(lines.next(), None);
        Fixture {
            profile_begin,
            profile_end,
            path_begin,
            path_end,
            profile_curve,
            path_curve,
            hollow,
            size_bits,
            layer_count,
            layer_vertex_count,
            has_centre,
            outer_vertex_count,
            hollow_vertex_count,
            angles,
            turns,
            twists,
            vertices,
            faces,
            digest,
        }
    }

    fn keyed_u16(line: Option<&str>, key: &str) -> u16 {
        keyed_string(line, key).parse().expect(key)
    }

    fn keyed_u32(line: Option<&str>, key: &str) -> u32 {
        keyed_string(line, key).parse().expect(key)
    }

    fn keyed_string(line: Option<&str>, key: &str) -> String {
        let line = line.expect(key);
        let rest = line.strip_prefix(key).expect(key);
        rest.trim_start().to_owned()
    }

    fn keyed_hex3(line: Option<&str>, key: &str) -> [u32; 3] {
        let text = keyed_string(line, key);
        let mut parts = text.split(' ');
        let bits = [
            hex_u32(parts.next().expect("x")),
            hex_u32(parts.next().expect("y")),
            hex_u32(parts.next().expect("z")),
        ];
        assert!(parts.next().is_none());
        bits
    }

    fn keyed_hex_list(line: Option<&str>, key: &str) -> Vec<u32> {
        let text = keyed_string(line, key);
        if text.is_empty() {
            return Vec::new();
        }
        text.split(' ').map(hex_u32).collect()
    }

    fn hex_u32(text: &str) -> u32 {
        u32::from_str_radix(text, 16).expect("hex")
    }

    fn bits_of(values: &[f32]) -> Vec<u32> {
        values.iter().map(|value| value.to_bits()).collect()
    }

    fn vertex_bits(values: &[[f32; 3]]) -> Vec<[u32; 3]> {
        values
            .iter()
            .map(|coord| [coord[0].to_bits(), coord[1].to_bits(), coord[2].to_bits()])
            .collect()
    }

    fn digest(rings: &PrimRings) -> String {
        use sha2::{Digest, Sha256};
        let mut hasher = Sha256::new();
        for coord in &rings.vertices {
            for value in coord {
                hasher.update(value.to_le_bytes());
            }
        }
        for value in rings
            .profile_angles
            .iter()
            .chain(rings.layer_turns.iter())
            .chain(rings.layer_twists.iter())
        {
            hasher.update(value.to_le_bytes());
        }
        for face in &rings.faces {
            for index in face {
                hasher.update(index.to_le_bytes());
            }
        }
        format!("{:X}", hasher.finalize())
    }

    fn limit_hits(id: &str) -> u64 {
        let needle = format!("ferroan_limit_hits_total{{limit=\"{id}\",action=\"refuse\"}} ");
        ferroan_diag::metrics()
            .lines()
            .find_map(|line| line.strip_prefix(&needle)?.parse().ok())
            .unwrap_or(0)
    }

    fn limits_lock() -> std::sync::MutexGuard<'static, ()> {
        static LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());
        LOCK.lock().unwrap_or_else(|poison| poison.into_inner())
    }
}
