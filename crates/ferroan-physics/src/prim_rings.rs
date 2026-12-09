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
//   (CreateSimpleBoxMesh 169-213, TryGetPrimProfileRings 786-814, ExtrudePrimShape 821-911,
//   PrimMesh.Scale at the call 796)
//   and
//   Source/OpenSim.Region.PhysicsModules.Meshing/Meshmerizer/PrimMesher.cs
//   (Profile 608, hollow faces 675-918, AngleList.makeAngles 503, Path 1240,
//   Path.Create 1263, PrimMesh 1453, MeasureProfileAngles 1618, Extrude 1703,
//   ExtrudeLinear 2196, ExtrudeCircular 2207, Scale 2398)
//   KanikaBreed/OpenSim-Tranquillity @ 41f18f983bb2bfc82e033fed410d361ba57d5aa4
// The mesher remains available under BSD-3-Clause and forms part of Ferroan's
// GPL-3.0-or-later work.
// Ferroan changes: Copyright (c) 2026 Ferroan contributors.
// SPDX-License-Identifier: BSD-3-Clause

//! Profile and path rings for straight and circular extrusions.
//!
//! The cut box is `PrimitiveBaseShape.CreateBox` with `ProfileBegin` 9375.
//! The uncut straight shapes are that same box, an equilateral prism, and a
//! circle on a straight path at medium detail. The circular shapes are a
//! torus, a square tube on that same hole, and `CreateSphere`. A hollow above
//! 0 adds the inner ring and the seam a profile cut leaves open. The parameter
//! sweep moves path scale, shear, twist, taper, skew, radius offset and
//! revolutions, one family at a time. Vertices and triangles stop at
//! `physics.prim-points` before those buffers grow.

use ferroan_diag::{Kind, PHYSICS_PRIM_POINTS, refuse};

/// Vertices, triangles and the ring angles of one extrusion share this cap.
pub(crate) const PRIM_POINTS: usize = 65_536;

/// `ProfileShape` lives in the low three bits of `ProfileCurve`.
const PROFILE_SHAPE_MASK: u8 = 0x07;

/// `ProfileShape.Circle`. Medium detail uses 12 sides, not the 24-side table.
const PROFILE_CIRCLE: u8 = 0;

/// `ProfileShape.Square`. `CreateBox` stores this with `HollowShape.Same`.
const PROFILE_SQUARE: u8 = 1;

/// `ProfileShape.EquilateralTriangle`. This is the prism. Isometric is not.
const PROFILE_EQUILATERAL: u8 = 3;

/// `ProfileShape.HalfCircle` is a sphere. Straight rows do not extrude it.
const PROFILE_HALF_CIRCLE: u8 = 5;

/// `Extrusion.Straight`.
const PATH_STRAIGHT: u8 = 16;

/// `Extrusion.Curve1`. Torus, tube and sphere use this path.
const PATH_CURVE1: u8 = 32;

/// `Extrusion.Curve2` takes the same circular arm as `Curve1`.
const PATH_CURVE2: u8 = 48;

/// `Extrusion.Flexible` shares the linear path arm.
const PATH_FLEXIBLE: u8 = 128;

/// `Path.stepsPerRevolution`. The circular arm does not take this from the LOD.
const STEPS_PER_REVOLUTION: i32 = 24;

/// `Path.Create` has no layer cap. Protocol revolutions and shear stay under this.
const CIRCULAR_LAYER_CAP: usize = 256;

/// `LevelOfDetail` values `ExtrudePrimShape` switches on.
const LOD_HIGH: i32 = 32;
const LOD_MEDIUM: i32 = 16;
const LOD_LOW: i32 = 8;
const LOD_VERY_LOW: i32 = 4;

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

/// One uncut straight extrusion: box, prism, or cylinder.
///
/// `profile_curve` is `HollowShape` in the high nibble and `ProfileShape` in
/// the low three bits. `path_curve` is `Extrusion.Straight` or `Flexible`.
/// `lod` is the `LevelOfDetail` value `ExtrudePrimShape` casts from the float
/// `CreateMesh` passes. Medium is 16. `profile_hollow` is the protocol
/// `ProfileHollow`. Path scale 100 is taper 0. Shear bytes below 128 are
/// positive hundredths. Twist is the straight `* 18 / 10` degree conversion.
#[derive(Clone, Copy, Debug)]
pub struct StraightPrim {
    /// `PrimitiveBaseShape.ProfileBegin`.
    pub profile_begin: u16,
    /// `PrimitiveBaseShape.ProfileEnd`.
    pub profile_end: u16,
    /// `PrimitiveBaseShape.PathBegin`.
    pub path_begin: u16,
    /// `PrimitiveBaseShape.PathEnd`.
    pub path_end: u16,
    /// `PrimitiveBaseShape.ProfileCurve`.
    pub profile_curve: u8,
    /// `PrimitiveBaseShape.PathCurve`.
    pub path_curve: u8,
    /// `PrimitiveBaseShape.ProfileHollow`. 0 is a solid profile.
    pub profile_hollow: u16,
    /// `PrimitiveBaseShape.PathScaleX`. Straight taper is `(scale - 100) * 0.01`.
    pub path_scale_x: u8,
    /// `PrimitiveBaseShape.PathScaleY`.
    pub path_scale_y: u8,
    /// `PrimitiveBaseShape.PathShearX`.
    pub path_shear_x: u8,
    /// `PrimitiveBaseShape.PathShearY`.
    pub path_shear_y: u8,
    /// `PrimitiveBaseShape.PathTwist`.
    pub path_twist: i8,
    /// `PrimitiveBaseShape.PathTwistBegin`.
    pub path_twist_begin: i8,
    /// Size passed to `TryGetPrimProfileRings`, in metres.
    pub size: [f32; 3],
    /// Level of detail, as the float passed to `ExtrudePrimShape`.
    pub lod: f32,
}

/// One closed circular extrusion: torus, tube, or sphere.
///
/// `path_curve` is `Extrusion.Curve1` or `Curve2`. `path_scale_x` and
/// `path_scale_y` are the protocol bytes. The torus hole is path scale Y 150,
/// the value `CreateMesh` stores for a torus. `profile_hollow` is the protocol
/// `ProfileHollow`. Taper, twist, skew, shear, radius offset and revolutions
/// are the circular conversions in `ExtrudePrimShape`. `lod` is the
/// `LevelOfDetail` value. Medium is 16. High detail's 24-side table is not
/// ported.
#[derive(Clone, Copy, Debug)]
pub struct CircularPrim {
    /// `PrimitiveBaseShape.ProfileBegin`.
    pub profile_begin: u16,
    /// `PrimitiveBaseShape.ProfileEnd`.
    pub profile_end: u16,
    /// `PrimitiveBaseShape.PathBegin`.
    pub path_begin: u16,
    /// `PrimitiveBaseShape.PathEnd`.
    pub path_end: u16,
    /// `PrimitiveBaseShape.ProfileCurve`.
    pub profile_curve: u8,
    /// `PrimitiveBaseShape.PathCurve`.
    pub path_curve: u8,
    /// `PrimitiveBaseShape.PathScaleX`. The hole is `(200 - scale) * 0.01`.
    pub path_scale_x: u8,
    /// `PrimitiveBaseShape.PathScaleY`.
    pub path_scale_y: u8,
    /// `PrimitiveBaseShape.PathShearX`.
    pub path_shear_x: u8,
    /// `PrimitiveBaseShape.PathShearY`.
    pub path_shear_y: u8,
    /// `PrimitiveBaseShape.PathTwist`. Circular twist is `* 36 / 10`.
    pub path_twist: i8,
    /// `PrimitiveBaseShape.PathTwistBegin`.
    pub path_twist_begin: i8,
    /// `PrimitiveBaseShape.PathTaperX`. Hundredths, not path scale.
    pub path_taper_x: i8,
    /// `PrimitiveBaseShape.PathTaperY`.
    pub path_taper_y: i8,
    /// `PrimitiveBaseShape.PathSkew`.
    pub path_skew: i8,
    /// `PrimitiveBaseShape.PathRadiusOffset`.
    pub path_radius_offset: i8,
    /// `PrimitiveBaseShape.PathRevolutions`. Turns are `1 + 0.015 * byte`.
    pub path_revolutions: u8,
    /// `PrimitiveBaseShape.ProfileHollow`. 0 is a solid profile.
    pub profile_hollow: u16,
    /// Size passed to `TryGetPrimProfileRings`, in metres.
    pub size: [f32; 3],
    /// Level of detail, as the float passed to `ExtrudePrimShape`.
    pub lod: f32,
}

/// Rings and indexed triangles for one straight extrusion.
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
    /// Hollow-ring vertices in one layer. Zero when `ProfileHollow` is 0.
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
    straight_rings(&StraightPrim {
        profile_begin: shape.profile_begin,
        profile_end: shape.profile_end,
        path_begin: shape.path_begin,
        path_end: shape.path_end,
        profile_curve: PROFILE_SQUARE,
        path_curve: PATH_STRAIGHT,
        profile_hollow: 0,
        path_scale_x: 100,
        path_scale_y: 100,
        path_shear_x: 0,
        path_shear_y: 0,
        path_twist: 0,
        path_twist_begin: 0,
        size: shape.size,
        lod: LOD_MEDIUM as f32,
    })
}

/// Extrude one straight box, prism, or cylinder the way `ExtrudeLinear` does.
///
/// A half-circle profile takes the circle's side count and the upper half
/// of its cut range, as on a circular path (`Meshmerizer.cs` 852–864), and
/// is extruded as a half cylinder. `None` is a non-finite size or level of
/// detail, a circular path, a profile `makeAngles` rejects, or a count past
/// `physics.prim-points`.
pub fn straight_rings(shape: &StraightPrim) -> Option<PrimRings> {
    if shape.size.iter().any(|value| !value.is_finite()) || !shape.lod.is_finite() {
        return None;
    }
    if shape.path_curve != PATH_STRAIGHT && shape.path_curve != PATH_FLEXIBLE {
        return None;
    }
    let sides = profile_sides(shape.profile_curve, shape.lod);
    let hollow_sides = hollow_sides_for(shape.profile_curve, sides, shape.lod);
    let (profile_start, profile_end) =
        profile_range(shape.profile_curve, shape.profile_begin, shape.profile_end);
    let path_begin = f32::from(shape.path_begin) * 2.0e-5;
    let path_end = 1.0 - f32::from(shape.path_end) * 2.0e-5;
    // The side stitch reads the constructor hollow. Profile receives the copy
    // the straight arm scales.
    let raw_hollow = clamped_profile_hollow(shape.profile_hollow);
    let (initial_profile_rot, hollow) = adjust_straight_hollow(sides, hollow_sides, raw_hollow);
    let mut profile = build_profile(sides, profile_start, profile_end, hollow, hollow_sides)?;
    let has_centre = profile.coords.len() - profile.num_outer - profile.num_hollow > 0;
    let profile_angles = measure_profile_angles(&profile);
    if initial_profile_rot != 0.0 {
        rotate_coords(&mut profile.coords, &quat_axis_z(initial_profile_rot));
    }

    // Extrude adds twist steps, then Path.Create adds them again.
    let twist_begin = twist_radians(straight_twist_degrees(shape.path_twist_begin));
    let twist_end = twist_radians(straight_twist_degrees(shape.path_twist));
    let mut steps = 1_i32;
    steps = add_twist_steps(steps, twist_begin, twist_end);
    let nodes = build_linear_path(&LinearPath {
        path_begin,
        path_end,
        twist_begin,
        twist_end,
        taper_x: straight_taper(shape.path_scale_x),
        taper_y: straight_taper(shape.path_scale_y),
        shear_x: shear_fraction(shape.path_shear_x),
        shear_y: shear_fraction(shape.path_shear_y),
        steps,
    });
    if nodes.is_empty() {
        return None;
    }

    let has_profile_cut = profile_end - profile_start < 0.9999;
    let has_hollow = raw_hollow > 0.001;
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
                sides,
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

/// The eight corners and twelve faces used by Meshmerizer for small mesh bounds.
pub(crate) fn bounding_box_mesh(points: &[[f32; 3]]) -> ([[f32; 3]; 8], [[u32; 3]; 12]) {
    let mut lo = [f32::INFINITY; 3];
    let mut hi = [f32::NEG_INFINITY; 3];
    for p in points {
        for axis in 0..3 {
            lo[axis] = lo[axis].min(p[axis]);
            hi[axis] = hi[axis].max(p[axis]);
        }
    }
    let [x, y, z] = lo;
    let [xx, yy, zz] = hi;
    let corners = [
        [x, yy, z],
        [xx, yy, z],
        [xx, y, z],
        [x, y, z],
        [xx, yy, zz],
        [x, yy, zz],
        [x, y, zz],
        [xx, y, zz],
    ];
    let faces = [
        [0, 1, 2],
        [0, 2, 3],
        [4, 5, 6],
        [4, 6, 7],
        [5, 0, 3],
        [5, 3, 6],
        [1, 0, 5],
        [1, 5, 4],
        [7, 1, 4],
        [7, 2, 1],
        [3, 2, 7],
        [3, 7, 6],
    ];
    (corners, faces)
}

/// The uncut half-circle and Curve1 path produced by PrimitiveBaseShape.CreateSphere.
pub(crate) fn sphere_rings(size: [f32; 3]) -> Option<PrimRings> {
    circular_rings(&CircularPrim {
        profile_curve: PROFILE_HALF_CIRCLE,
        path_curve: PATH_CURVE1,
        profile_begin: 0,
        profile_end: 0,
        profile_hollow: 0,
        path_begin: 0,
        path_end: 0,
        path_scale_x: 100,
        path_scale_y: 100,
        path_twist: 0,
        path_twist_begin: 0,
        path_shear_x: 0,
        path_shear_y: 0,
        path_taper_x: 0,
        path_taper_y: 0,
        path_skew: 0,
        path_radius_offset: 0,
        path_revolutions: 0,
        size,
        lod: 32.0,
    })
}

/// Extrude one closed torus, tube, or sphere the way `ExtrudeCircular` does.
///
/// `None` is a non-finite size or level of detail, a straight path, a profile
/// `makeAngles` rejects, or a count past `physics.prim-points`.
/// A closed path does not flip the end caps. The first and last layers still
/// keep their profile faces, because those nodes sit on the path ends.
pub fn circular_rings(shape: &CircularPrim) -> Option<PrimRings> {
    if shape.size.iter().any(|value| !value.is_finite()) || !shape.lod.is_finite() {
        return None;
    }
    if shape.path_curve != PATH_CURVE1 && shape.path_curve != PATH_CURVE2 {
        return None;
    }
    let sides = profile_sides(shape.profile_curve, shape.lod);
    let hollow_sides = hollow_sides_for(shape.profile_curve, sides, shape.lod);
    let (profile_start, profile_end) =
        profile_range(shape.profile_curve, shape.profile_begin, shape.profile_end);
    let path_begin = f32::from(shape.path_begin) * 2.0e-5;
    let path_end = 1.0 - f32::from(shape.path_end) * 2.0e-5;
    // The side stitch reads the constructor hollow. Profile receives the copy
    // the circular arm scales.
    let raw_hollow = clamped_profile_hollow(shape.profile_hollow);
    let (initial_profile_rot, hollow) = adjust_circular_hollow(sides, hollow_sides, raw_hollow);
    let mut profile = build_profile(sides, profile_start, profile_end, hollow, hollow_sides)?;
    let has_centre = profile.coords.len() - profile.num_outer - profile.num_hollow > 0;
    let profile_angles = measure_profile_angles(&profile);
    if initial_profile_rot != 0.0 {
        rotate_coords(&mut profile.coords, &quat_axis_z(initial_profile_rot));
    }

    let path = CircularPath {
        path_begin,
        path_end,
        hole_x: hole_size(shape.path_scale_x),
        hole_y: hole_size(shape.path_scale_y),
        shear_x: shear_fraction(shape.path_shear_x),
        shear_y: shear_fraction(shape.path_shear_y),
        twist_begin: twist_radians(circular_twist_degrees(shape.path_twist_begin)),
        twist_end: twist_radians(circular_twist_degrees(shape.path_twist)),
        // `Path.Create` clamps both tapers before the linear or circular arm.
        taper_x: (f32::from(shape.path_taper_x) * 0.01).clamp(-0.999, 0.999),
        taper_y: (f32::from(shape.path_taper_y) * 0.01).clamp(-0.999, 0.999),
        skew: 0.01 * f32::from(shape.path_skew),
        radius: 0.01 * f32::from(shape.path_radius_offset),
        revolutions: 1.0 + 0.015 * f32::from(shape.path_revolutions),
    };
    let nodes = build_circular_path(&path);
    if nodes.is_empty() {
        return None;
    }

    let has_profile_cut = profile_end - profile_start < 0.9999;
    let has_hollow = raw_hollow > 0.001;
    // A closed path flips when taper, skew, twist or radius offset is set.
    // Shear and revolutions do not flip.
    let need_end_faces = circular_needs_end_faces(&path);
    let mut budget = PointBudget::new();
    let mut vertices = Vec::new();
    let mut faces = Vec::new();
    for (node_index, node) in nodes.iter().enumerate() {
        let mut layer_coords = profile.coords.clone();
        let mut layer_faces = profile.faces.clone();
        scale_xy(&mut layer_coords, node.x_scale, node.y_scale);
        rotate_coords(&mut layer_coords, &node.rotation);
        translate(&mut layer_coords, node.position);
        if need_end_faces && node_index == 0 {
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
                sides,
                has_profile_cut,
                has_hollow,
            )?;
        }
    }
    scale_size(&mut vertices, shape.size);
    if budget.refused {
        return None;
    }
    if vertices.len() != nodes.len().checked_mul(profile.coords.len())? {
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

/// `ExtrudePrimShape` picks the side count from the profile curve and the
/// LOD (`Meshmerizer.cs` 836–865), for either path. A half-circle uses the
/// same LOD switch as a full circle; [`profile_range`] then shifts its cut
/// into the upper half.
fn profile_sides(profile_curve: u8, lod: f32) -> i32 {
    let shape = profile_curve & PROFILE_SHAPE_MASK;
    if shape == PROFILE_EQUILATERAL {
        3
    } else if shape == PROFILE_CIRCLE || shape == PROFILE_HALF_CIRCLE {
        circle_sides(lod)
    } else {
        4
    }
}

/// `ExtrudePrimShape` rewrites a half-circle's begin and end before `PrimMesh`
/// clamps them, whatever the path (`Meshmerizer.cs` 862–863). The straight
/// arm's later repair of a negative begin or an end past 1 (898–903) changes
/// only its locals, after `PrimMesh` has taken the values.
fn profile_range(profile_curve: u8, begin: u16, end: u16) -> (f32, f32) {
    let mut profile_start = f32::from(begin) * 2.0e-5;
    let mut profile_end = 1.0 - f32::from(end) * 2.0e-5;
    if (profile_curve & PROFILE_SHAPE_MASK) == PROFILE_HALF_CIRCLE {
        profile_start = 0.5 * profile_start + 0.5;
        profile_end = 0.5 * profile_end + 0.5;
    }
    if profile_start < 0.0 {
        profile_start = 0.0;
    }
    if profile_end > 1.0 {
        profile_end = 1.0;
    }
    profile_end = profile_end.clamp(0.02, 1.0);
    if profile_start >= profile_end {
        profile_start = profile_end - 0.02;
    }
    (profile_start, profile_end)
}

/// Circular arm of `Extrude`. Hollow stays 0 here. The rotation is `PI` for a
/// triangle or a circle, and a quarter turn for a square.
fn adjust_circular_hollow(sides: i32, hollow_sides: i32, mut hollow: f32) -> (f32, f32) {
    let mut rotation = 0.0_f32;
    if sides == 3 {
        rotation = std::f64::consts::PI as f32;
        if hollow_sides == 4 {
            if hollow > 0.7 {
                hollow = 0.7;
            }
            #[allow(clippy::approx_constant)]
            {
                hollow *= 0.707;
            }
        } else {
            hollow *= 0.5;
        }
    } else if sides == 4 {
        rotation = 0.25_f32 * (std::f64::consts::PI as f32);
        if hollow_sides != 4 {
            #[allow(clippy::approx_constant)]
            {
                hollow *= 0.707;
            }
        }
    } else if sides > 4 {
        rotation = std::f64::consts::PI as f32;
        if hollow_sides == 4 {
            if hollow > 0.7 {
                hollow = 0.7;
            }
            hollow /= 0.7;
        }
    }
    (rotation, hollow)
}

/// `(pathScale - 100) * 0.01f`. The subtraction is the int difference.
fn straight_taper(path_scale: u8) -> f32 {
    (i32::from(path_scale) - 100) as f32 * 0.01
}

/// A shear byte below 128 is positive hundredths. 128 and above wrap through 256.
fn shear_fraction(shear: u8) -> f32 {
    if shear < 128 {
        f32::from(shear) * 0.01
    } else {
        (i32::from(shear) - 256) as f32 * 0.01
    }
}

/// Straight twist degrees: `sbyte * 18 / 10`, truncating toward 0.
fn straight_twist_degrees(twist: i8) -> i32 {
    i32::from(twist) * 18 / 10
}

/// Circular twist degrees: `sbyte * 36 / 10`, truncating toward 0.
fn circular_twist_degrees(twist: i8) -> i32 {
    i32::from(twist) * 36 / 10
}

/// `(200 - pathScale) * 0.01f`. Path scale 100 is hole 1. Path scale 150 is hole 0.5.
fn hole_size(path_scale: u8) -> f32 {
    // `(200 - pathScale) * 0.01f` converts the int difference to float.
    ((200 - i32::from(path_scale)) as f32) * 0.01
}

/// Circle and the circular hollow follow the same LOD switch. Anything else
/// that `ExtrudePrimShape` does not name keeps the default of 24.
fn circle_sides(lod: f32) -> i32 {
    match lod as i32 {
        LOD_HIGH => 24,
        LOD_MEDIUM => 12,
        LOD_LOW => 6,
        LOD_VERY_LOW => 3,
        _ => 24,
    }
}

/// `HollowShape` is the high nibble. `Same` keeps the outer side count.
fn hollow_sides_for(profile_curve: u8, sides: i32, lod: f32) -> i32 {
    match profile_curve & 0xf0 {
        0x10 => circle_sides(lod),
        0x20 => 4,
        0x30 => 3,
        _ => sides,
    }
}

/// `ExtrudePrimShape` stores `ProfileHollow * 2.0e-5f` and stops that at 0.95.
/// The constructor's later 0.99 clamp does not move a value already at 0.95.
fn clamped_profile_hollow(profile_hollow: u16) -> f32 {
    let hollow = f32::from(profile_hollow) * 2.0e-5;
    if hollow > 0.95 { 0.95 } else { hollow }
}

/// Straight arm of `Extrude` (the non-circular branch). A hollow of 0 leaves
/// the scale idle. The rotation is what turns a square onto its flat.
fn adjust_straight_hollow(sides: i32, hollow_sides: i32, mut hollow: f32) -> (f32, f32) {
    let mut rotation = 0.0_f32;
    if sides == 3 {
        if hollow_sides == 4 {
            if hollow > 0.7 {
                hollow = 0.7;
            }
            // The straight arm stores these literals.
            #[allow(clippy::approx_constant)]
            {
                hollow *= 0.707;
            }
        } else {
            hollow *= 0.5;
        }
    } else if sides == 4 {
        rotation = 1.25_f32 * (std::f64::consts::PI as f32);
        if hollow_sides != 4 {
            #[allow(clippy::approx_constant)]
            {
                hollow *= 0.707;
            }
        }
    } else if sides == 24 && hollow_sides == 4 {
        #[allow(clippy::approx_constant)]
        {
            hollow *= 1.414;
        }
    }
    (rotation, hollow)
}

fn twist_radians(degrees: i32) -> f32 {
    let two_pi = 2.0_f32 * (std::f64::consts::PI as f32);
    (degrees as f32) / 360.0 * two_pi
}

/// `Extrude` and `Path.Create` each add twist steps.
///
/// The production caller [`straight_rings`] passes the protocol twist bytes
/// through [`straight_twist_degrees`] and [`twist_radians`]: an `i8` keeps
/// the difference within about 8 radians, so one call adds at most 29 and
/// [`build_linear_path`] walks at most 60 nodes. The cast saturates: a
/// direct caller with an arbitrary `steps` or f32 twists overflows the add
/// (findings F064 and F083). Keep the counts the protocol bounds.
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

/// Triangle corners. `AngleList.angles3`, stored as `float`.
#[allow(clippy::excessive_precision)]
const ANGLES3: [Angle; 4] = [
    Angle {
        angle: 0.0,
        x: 1.0,
        y: 0.0,
    },
    Angle {
        angle: 0.33333333333333333,
        x: -0.5,
        y: 0.86602540378443871,
    },
    Angle {
        angle: 0.66666666666666667,
        x: -0.5,
        y: -0.86602540378443837,
    },
    Angle {
        angle: 1.0,
        x: 1.0,
        y: 0.0,
    },
];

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

/// High-detail circle. `AngleList.angles24`, 25 samples including the close.
/// The 45-degree entries are PrimMesher's literal doubles, not `FRAC_1_SQRT_2`.
#[allow(clippy::excessive_precision, clippy::approx_constant)]
const ANGLES24: [Angle; 25] = [
    Angle {
        angle: 0.0,
        x: 1.0,
        y: 0.0,
    },
    Angle {
        angle: 0.041666666666666664,
        x: 0.96592582628906831,
        y: 0.25881904510252074,
    },
    Angle {
        angle: 0.083333333333333329,
        x: 0.86602540378443871,
        y: 0.5,
    },
    Angle {
        angle: 0.125,
        x: 0.70710678118654757,
        y: 0.70710678118654746,
    },
    Angle {
        angle: 0.16666666666666667,
        x: 0.5,
        y: 0.8660254037844386,
    },
    Angle {
        angle: 0.20833333333333331,
        x: 0.25881904510252096,
        y: 0.9659258262890682,
    },
    Angle {
        angle: 0.25,
        x: 0.0,
        y: 1.0,
    },
    Angle {
        angle: 0.29166666666666663,
        x: -0.25881904510252063,
        y: 0.96592582628906831,
    },
    Angle {
        angle: 0.33333333333333333,
        x: -0.5,
        y: 0.86602540378443871,
    },
    Angle {
        angle: 0.375,
        x: -0.70710678118654746,
        y: 0.70710678118654757,
    },
    Angle {
        angle: 0.41666666666666663,
        x: -0.86602540378443849,
        y: 0.5,
    },
    Angle {
        angle: 0.45833333333333331,
        x: -0.9659258262890682,
        y: 0.25881904510252102,
    },
    Angle {
        angle: 0.5,
        x: -1.0,
        y: 0.0,
    },
    Angle {
        angle: 0.54166666666666663,
        x: -0.96592582628906842,
        y: -0.25881904510252035,
    },
    Angle {
        angle: 0.58333333333333326,
        x: -0.86602540378443882,
        y: -0.5,
    },
    Angle {
        angle: 0.62499999999999989,
        x: -0.70710678118654791,
        y: -0.70710678118654713,
    },
    Angle {
        angle: 0.66666666666666667,
        x: -0.5,
        y: -0.86602540378443837,
    },
    Angle {
        angle: 0.70833333333333326,
        x: -0.25881904510252152,
        y: -0.96592582628906809,
    },
    Angle {
        angle: 0.75,
        x: 0.0,
        y: -1.0,
    },
    Angle {
        angle: 0.79166666666666663,
        x: 0.2588190451025203,
        y: -0.96592582628906842,
    },
    Angle {
        angle: 0.83333333333333326,
        x: 0.5,
        y: -0.86602540378443904,
    },
    Angle {
        angle: 0.875,
        x: 0.70710678118654735,
        y: -0.70710678118654768,
    },
    Angle {
        angle: 0.91666666666666663,
        x: 0.86602540378443837,
        y: -0.5,
    },
    Angle {
        angle: 0.95833333333333326,
        x: 0.96592582628906809,
        y: -0.25881904510252157,
    },
    Angle {
        angle: 1.0,
        x: 1.0,
        y: 0.0,
    },
];

/// `AngleList.makeAngles`.
///
/// In production `sides` is 3, 4, 6, 12 or 24: [`profile_sides`] and
/// [`hollow_sides_for`] pick it from the profile curve at any LOD, and
/// [`profile_range`] keeps both angles within 0..=2π. Within that domain
/// the step indices stay below `sides` and the loops stay bounded. The
/// casts saturate: a direct caller with a huge side count or an angle past
/// 2π reaches `i32::MAX` and overflows `step += 1` (findings F066, F071,
/// F079 and F086), or grows the angle vector past memory (F067 and F068).
/// Keep the counts the protocol and the LOD switch bound.
fn make_angles(sides: i32, start_angle: f32, stop_angle: f32) -> Option<Vec<Angle>> {
    if sides < 1 || stop_angle <= start_angle {
        return None;
    }
    if sides == 3 || sides == 4 || sides == 24 {
        make_table_angles(sides, start_angle, stop_angle)
    } else {
        make_trig_angles(sides, start_angle, stop_angle)
    }
}

fn make_table_angles(sides: i32, mut start_angle: f32, mut stop_angle: f32) -> Option<Vec<Angle>> {
    let table: &[Angle] = if sides == 3 {
        &ANGLES3
    } else if sides == 24 {
        &ANGLES24
    } else {
        &ANGLES4
    };
    let two_pi = std::f64::consts::PI * 2.0;
    let two_pi_inv = 1.0_f32 / (two_pi as f32);
    start_angle *= two_pi_inv;
    stop_angle *= two_pi_inv;
    let start_index = (start_angle * (sides as f32)) as i32;
    let mut end_index = (table.len() as i32) - 1;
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
        let source = table.get(usize::try_from(index).ok()?)?;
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

/// `AngleList.makeAngles` for a side count other than 3, 4, or 24.
///
/// The angle stored on each sample is radians. `Math.Cos` and `Math.Sin` run
/// in double precision and the results are stored as `float`.
fn make_trig_angles(sides: i32, start_angle: f32, stop_angle: f32) -> Option<Vec<Angle>> {
    let two_pi = std::f64::consts::PI * 2.0;
    let step_size = two_pi / f64::from(sides);
    let start_step = (f64::from(start_angle) / step_size) as i32;
    if start_step < 0 {
        return None;
    }
    let mut angle = step_size * f64::from(start_step);
    let mut step = start_step;
    let mut stop_angle_test = f64::from(stop_angle);
    if f64::from(stop_angle) < two_pi {
        stop_angle_test = step_size * f64::from((f64::from(stop_angle) / step_size) as i32 + 1);
        if stop_angle_test < f64::from(stop_angle) {
            stop_angle_test += step_size;
        }
        if stop_angle_test > two_pi {
            stop_angle_test = two_pi;
        }
    }
    let mut angles = Vec::new();
    let cap = usize::try_from(sides).ok()?.saturating_add(2);
    while angle <= stop_angle_test {
        if angles.len() > cap {
            return None;
        }
        angles.push(Angle {
            angle: angle as f32,
            x: angle.cos() as f32,
            y: angle.sin() as f32,
        });
        step += 1;
        angle = step_size * f64::from(step);
    }
    if angles.len() < 2 {
        return None;
    }
    if f64::from(start_angle) > f64::from(angles[0].angle) {
        let (x, y) = intersect(
            [f64::from(angles[0].x), f64::from(angles[0].y)],
            [f64::from(angles[1].x), f64::from(angles[1].y)],
            [0.0, 0.0],
            [f64::from(start_angle).cos(), f64::from(start_angle).sin()],
        );
        angles[0] = Angle {
            angle: start_angle,
            x,
            y,
        };
    }
    let index = angles.len() - 1;
    if f64::from(stop_angle) < f64::from(angles[index].angle) {
        let previous = index - 1;
        let (x, y) = intersect(
            [f64::from(angles[previous].x), f64::from(angles[previous].y)],
            [f64::from(angles[index].x), f64::from(angles[index].y)],
            [0.0, 0.0],
            [f64::from(stop_angle).cos(), f64::from(stop_angle).sin()],
        );
        angles[index] = Angle {
            angle: stop_angle,
            x,
            y,
        };
    }
    Some(angles)
}

/// `AngleList.intersection`. A zero denominator leaves the previous point,
/// which starts at the origin.
fn intersect(start: [f64; 2], end: [f64; 2], from: [f64; 2], to: [f64; 2]) -> (f32, f32) {
    let (x1, y1) = (start[0], start[1]);
    let (x2, y2) = (end[0], end[1]);
    let (x3, y3) = (from[0], from[1]);
    let (x4, y4) = (to[0], to[1]);
    let denom = (y4 - y3) * (x2 - x1) - (x4 - x3) * (y2 - y1);
    let ua_numerator = (x4 - x3) * (y1 - y3) - (y4 - y3) * (x1 - x3);
    if denom != 0.0 {
        let ua = ua_numerator / denom;
        ((x1 + ua * (x2 - x1)) as f32, (y1 + ua * (y2 - y1)) as f32)
    } else {
        (0.0, 0.0)
    }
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

/// The profile ring: `sides` outer samples and, when `hollow` is above 0,
/// the reversed inner ring.
///
/// [`straight_rings`] and [`circular_rings`] pass the side counts
/// [`profile_sides`] and [`hollow_sides_for`] pick from the protocol curve
/// byte (3, 4, 6, 12 or 24) and the angles [`profile_range`] keeps within
/// 0..=2π, so one ring stays at most 25 samples. A direct caller with an
/// arbitrary `sides` or angle overflows [`make_angles`] or grows its vector
/// past memory (findings F066, F067, F071).
fn build_profile(
    sides: i32,
    profile_start: f32,
    profile_end: f32,
    hollow: f32,
    hollow_sides: i32,
) -> Option<Profile> {
    if hollow > 0.0 {
        return build_hollow_profile(sides, profile_start, profile_end, hollow, hollow_sides);
    }
    // A square's corners are this far from the centre. The mesher stores the
    // literal. It is not `1/sqrt(2)`. Every other profile uses 0.5.
    let (x_scale, y_scale) = if sides == 4 {
        #[allow(clippy::approx_constant)]
        let scale = 0.707107_f32;
        (scale, scale)
    } else {
        (0.5_f32, 0.5_f32)
    };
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
    if simple_face && sides == 3 {
        faces.push([0, 1, 2]);
    } else if simple_face && sides == 4 {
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

/// `Profile` when `hollow > 0`. Faces are built before the reversed inner ring
/// is appended, and they address that ring as if it already followed the outer
/// vertices. A hollow profile has no centre. `calcVertexNormals` is false, so
/// the cut-index arm does not run.
fn build_hollow_profile(
    sides: i32,
    profile_start: f32,
    profile_end: f32,
    hollow: f32,
    hollow_sides: i32,
) -> Option<Profile> {
    let (x_scale, y_scale) = if sides == 4 {
        #[allow(clippy::approx_constant)]
        let scale = 0.707107_f32;
        (scale, scale)
    } else {
        (0.5_f32, 0.5_f32)
    };
    let two_pi = 2.0_f32 * (std::f64::consts::PI as f32);
    let start_angle = profile_start * two_pi;
    let stop_angle = profile_end * two_pi;
    let angles = make_angles(sides, start_angle, stop_angle)?;
    let hollow_angles = if hollow_sides == sides {
        angles.iter().map(Angle::clone_angle).collect()
    } else {
        make_angles(hollow_sides, start_angle, stop_angle)?
    };
    let num_outer = angles.len();
    let num_hollow = hollow_angles.len();
    let mut hollow_coords = Vec::new();
    if hollow_sides != sides {
        for angle in &hollow_angles {
            hollow_coords.push([hollow * x_scale * angle.x, hollow * y_scale * angle.y, 0.0]);
        }
    }
    let mut coords = Vec::new();
    for angle in &angles {
        let x = angle.x * x_scale;
        let y = angle.y * y_scale;
        coords.push([x, y, 0.0]);
        if hollow_sides == sides {
            hollow_coords.push([x * hollow, y * hollow, 0.0]);
        }
    }
    hollow_coords.reverse();
    let faces = stitch_hollow_faces(num_outer, num_hollow, &angles, &hollow_angles)?;
    coords.extend(hollow_coords);
    Some(Profile {
        coords,
        faces,
        num_outer,
        num_hollow,
    })
}

/// The three hollow-face branches. Equal counts walk the outer ring and stop
/// one edge short, which is the cut seam. Unequal counts step whichever ring
/// is ahead by the stored angle, fraction or radians as `makeAngles` left it.
fn stitch_hollow_faces(
    num_outer: usize,
    num_hollow: usize,
    angles: &[Angle],
    hollow_angles: &[Angle],
) -> Option<Vec<[i32; 3]>> {
    let num_outer_i = i32::try_from(num_outer).ok()?;
    let num_hollow_i = i32::try_from(num_hollow).ok()?;
    let num_total = num_outer_i.checked_add(num_hollow_i)?;
    let mut faces = Vec::new();
    if num_outer == num_hollow {
        let last = num_outer_i.checked_sub(1)?;
        let mut coord_index = 0_i32;
        while coord_index < last {
            faces.push([coord_index, coord_index + 1, num_total - coord_index - 1]);
            faces.push([
                coord_index + 1,
                num_total - coord_index - 2,
                num_total - coord_index - 1,
            ]);
            coord_index += 1;
        }
    } else if num_outer < num_hollow {
        let mut j = 0_i32;
        let max_j = num_outer_i - 1;
        let mut index = 0_i32;
        while index < num_hollow_i {
            if j < max_j {
                let ahead = stored_angle(angles, j + 1)?;
                let here = stored_angle(angles, j)?;
                let inner = stored_angle(hollow_angles, index)?;
                if ahead - inner < inner - here + 0.000001 {
                    faces.push([num_total - index - 1, j, j + 1]);
                    j += 1;
                }
            }
            faces.push([j, num_total - index - 2, num_total - index - 1]);
            index += 1;
        }
    } else {
        let mut j = 0_i32;
        let max_j = num_hollow_i - 1;
        let mut index = 0_i32;
        while index < num_outer_i {
            if j < max_j {
                let ahead = stored_angle(hollow_angles, j + 1)?;
                let here = stored_angle(hollow_angles, j)?;
                let outer = stored_angle(angles, index)?;
                if ahead - outer < outer - here + 0.000001 {
                    faces.push([index, num_total - j - 2, num_total - j - 1]);
                    j += 1;
                }
            }
            faces.push([num_total - j - 1, index, index + 1]);
            index += 1;
        }
    }
    Some(faces)
}

fn stored_angle(angles: &[Angle], index: i32) -> Option<f32> {
    let index = usize::try_from(index).ok()?;
    angles.get(index).map(|angle| angle.angle)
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
    if profile.num_hollow > 0 {
        // The layer stores the hollow ring reversed. Walk it from the same ray
        // as the first outer vertex.
        let first = centre + profile.num_outer;
        previous = zero;
        for j in 0..profile.num_hollow {
            let index = first + profile.num_hollow - 1 - j;
            let coord = profile.coords[index];
            let mut angle = f64::atan2(f64::from(coord[1]), f64::from(coord[0]));
            while angle < previous - 1.0e-4 {
                angle += 2.0 * std::f64::consts::PI;
            }
            while j == 0 && angle > zero + std::f64::consts::PI {
                angle -= 2.0 * std::f64::consts::PI;
            }
            previous = angle;
            angles[index] = (angle - zero) as f32;
        }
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

struct LinearPath {
    path_begin: f32,
    path_end: f32,
    twist_begin: f32,
    twist_end: f32,
    taper_x: f32,
    taper_y: f32,
    shear_x: f32,
    shear_y: f32,
    steps: i32,
}

struct CircularPath {
    path_begin: f32,
    path_end: f32,
    hole_x: f32,
    hole_y: f32,
    shear_x: f32,
    shear_y: f32,
    twist_begin: f32,
    twist_end: f32,
    taper_x: f32,
    taper_y: f32,
    skew: f32,
    radius: f32,
    revolutions: f32,
}

fn circular_needs_end_faces(path: &CircularPath) -> bool {
    let twist_total = path.twist_end - path.twist_begin;
    path.path_begin != 0.0
        || path.path_end != 1.0
        || path.taper_x != 0.0
        || path.taper_y != 0.0
        || path.skew != 0.0
        || twist_total != 0.0
        || path.radius != 0.0
}

/// One node per path step, `steps` at most.
///
/// [`straight_rings`] builds `steps` from the protocol twist bytes (at most
/// 59 with both twist arms), so the vector holds at most 60 nodes. A direct
/// caller with an arbitrary `steps` walks that many times and grows the node
/// vector past memory: finding F062's 38 bytes carry a step count of
/// 1,610,612,770, and the first allocation that does not fit is
/// 2^27 × 48 = 6,442,450,944 bytes.
fn build_linear_path(path: &LinearPath) -> Vec<PathNode> {
    let taper_x = path.taper_x.clamp(-0.999, 0.999);
    let taper_y = path.taper_y.clamp(-0.999, 0.999);
    let steps = add_twist_steps(path.steps, path.twist_begin, path.twist_end);
    if steps <= 0 {
        return Vec::new();
    }
    let length = path.path_end - path.path_begin;
    let steps_f = steps as f32;
    let step_size = length / steps_f;
    let percent_multiplier = step_size * 0.999999;
    let mut x_offset = path.shear_x * path.path_begin;
    let mut y_offset = path.shear_y * path.path_begin;
    let mut z_offset = -0.5_f32;
    let x_increment = path.shear_x * length / steps_f;
    let y_increment = path.shear_y * length / steps_f;
    let mut percent = path.path_begin;
    z_offset += percent;
    let twist_total = path.twist_end - path.twist_begin;
    let mut step = 0_i32;
    let mut done = false;
    let mut nodes = Vec::new();
    while !done {
        let x_scale = taper_scale(taper_x, percent);
        let y_scale = taper_scale(taper_y, percent);
        let twist = path.twist_begin + twist_total * percent;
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
            if percent > path.path_end {
                done = true;
            }
        } else {
            done = true;
        }
    }
    nodes
}

/// `Path.Create` for `PathType.Circular`.
///
/// `Create` doubles its `steps` argument when the twist passes 1.5π or 3π,
/// then never reads that argument. The loop uses `stepsPerRevolution` only,
/// so the multiply is omitted. Shear can make the first step index negative.
/// The loop stops at [`CIRCULAR_LAYER_CAP`]. The published vertex cap is
/// `physics.prim-points`.
fn build_circular_path(path: &CircularPath) -> Vec<PathNode> {
    let two_pi = 2.0 * (std::f64::consts::PI as f32);
    let revolutions = path.revolutions;
    let step_size = two_pi / (STEPS_PER_REVOLUTION as f32);
    if step_size == 0.0 || !revolutions.is_finite() || revolutions == 0.0 {
        return Vec::new();
    }
    let start_angle = (two_pi * path.path_begin * revolutions) - path.shear_y * 0.9;
    let end_angle = (two_pi * path.path_end * revolutions) - path.shear_y * 0.9;
    if !start_angle.is_finite() || !end_angle.is_finite() {
        return Vec::new();
    }
    let mut step = (start_angle / step_size) as i32;
    let mut angle = start_angle;
    let y_path_scale = path.hole_y * 0.5;
    let path_length = path.path_end - path.path_begin;
    let total_skew = path.skew * 2.0 * path_length;
    let skew_start = path.path_begin * 2.0 * path.skew - path.skew;
    let shear_x_factor = path.shear_x * (0.25 + 0.5 * (0.5 - path.hole_y));
    let y_shear = 1.0 + path.shear_y.abs() * 0.25;
    let radius_term = 0.5 - y_path_scale;
    let twist_total = path.twist_end - path.twist_begin;
    let mut done = false;
    let mut nodes = Vec::new();
    while !done {
        if nodes.len() >= CIRCULAR_LAYER_CAP {
            return Vec::new();
        }
        let percent = angle / (two_pi * revolutions);
        if !percent.is_finite() || !angle.is_finite() {
            return Vec::new();
        }
        let percent_angles = (angle - start_angle) / (end_angle - start_angle);
        let mut x_scale = (1.0 - path.skew.abs()) * path.hole_x;
        let mut y_scale = path.hole_y;
        if path.taper_x > 0.01 {
            x_scale *= 1.0 - percent * path.taper_x;
        } else if path.taper_x < -0.01 {
            x_scale *= 1.0 + (1.0 - percent) * path.taper_x;
        }
        if path.taper_y > 0.01 {
            y_scale *= 1.0 - percent * path.taper_y;
        } else if path.taper_y < -0.01 {
            y_scale *= 1.0 + (1.0 - percent) * path.taper_y;
        }
        // Radius 0 takes the `< 0.001` arm. The product is 1.
        let mut radius_scale = 1.0;
        if path.radius > 0.001 {
            radius_scale = 1.0 - path.radius * percent;
        } else if path.radius < 0.001 {
            radius_scale = 1.0 + path.radius * (1.0 - percent);
        }
        let twist = path.twist_begin + twist_total * percent;
        let mut x_offset = 0.5 * (skew_start + total_skew * percent_angles);
        x_offset += (f64::from(angle).sin() as f32) * shear_x_factor;
        let y_offset = y_shear * (f64::from(angle).cos() as f32) * radius_term * radius_scale;
        let z_offset = (f64::from(angle + path.shear_y).sin() as f32) * radius_term * radius_scale;
        let mut rotation = quat_axis_x(angle + path.shear_y);
        // The product is the four-float constructor. It is not normalised.
        if twist_total != 0.0 || path.twist_begin != 0.0 {
            rotation = mul_quat_quat(rotation, quat_axis_z(twist));
        }
        nodes.push(PathNode {
            position: [x_offset, y_offset, z_offset],
            rotation,
            x_scale,
            y_scale,
            percent,
            turn: angle + path.shear_y,
            twist,
        });
        // `0.01` in the C# test is a double.
        if f64::from(angle) >= f64::from(end_angle) - 0.01 {
            done = true;
        } else {
            step += 1;
            angle = step_size * (step as f32);
            if angle > end_angle {
                angle = end_angle;
            }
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
    sides: i32,
    has_profile_cut: bool,
    has_hollow: bool,
) -> Option<()> {
    let mut start_vert = coords_len + 1;
    let end_vert = coords_len.checked_add(num_verts)?;
    if sides < 5 || has_profile_cut || has_hollow {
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

fn quat_axis_x(angle: f32) -> Quat {
    quat_axis([1.0, 0.0, 0.0], angle)
}

fn quat_axis_z(angle: f32) -> Quat {
    quat_axis([0.0, 0.0, 1.0], angle)
}

/// `Quat` operator `*`. The four-float constructor stores the product as-is.
fn mul_quat_quat(q1: Quat, q2: Quat) -> Quat {
    Quat {
        x: q1.w * q2.x + q1.x * q2.w + q1.y * q2.z - q1.z * q2.y,
        y: q1.w * q2.y - q1.x * q2.z + q1.y * q2.w + q1.z * q2.x,
        z: q1.w * q2.z + q1.x * q2.y - q1.y * q2.x + q1.z * q2.w,
        w: q1.w * q2.w - q1.x * q2.x - q1.y * q2.y - q1.z * q2.z,
    }
}

fn quat_axis(axis: [f32; 3], angle: f32) -> Quat {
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
    fn straight_extrusions_match_the_pinned_profiles() {
        let path = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../fixtures/jolt-file/straight/extrude.txt");
        let text = std::fs::read_to_string(&path).expect("straight fixture");
        let cases = parse_straight(&text);
        assert_eq!(cases.len(), 4);
        let box_mesh = match_case(&cases[0], PROFILE_SQUARE, false);
        let prism = match_case(&cases[1], PROFILE_EQUILATERAL, false);
        let cylinder = match_case(&cases[2], PROFILE_CIRCLE, true);
        let high = match_case(&cases[3], PROFILE_CIRCLE, true);
        assert_eq!(box_mesh.case_name, "box");
        assert_eq!(prism.case_name, "prism");
        assert_eq!(cylinder.case_name, "cylinder");
        assert_eq!(high.case_name, "cylinder-high");
        assert_eq!(cases[0].lod, 16);
        assert_eq!(cases[2].lod, 16);
        assert_eq!(cases[3].lod, 32);
        assert_eq!(high.rings.outer_vertex_count, 25);
        // A square and a triangle are simple faces. The medium circle is a
        // centre plus a fan, and the side stitch skips that centre.
        assert!(box_mesh.rings.layer_vertex_count < cylinder.rings.layer_vertex_count);
        assert!(prism.rings.layer_vertex_count < box_mesh.rings.layer_vertex_count);
        assert_eq!(box_mesh.rings.layer_count, 2);
        assert_eq!(prism.rings.layer_count, 2);
        assert_eq!(cylinder.rings.layer_count, 2);
        assert_ne!(box_mesh.rings.faces, cut_box_faces());
    }

    #[test]
    fn circular_extrusions_match_the_pinned_profiles() {
        let path = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../fixtures/jolt-file/circular/extrude.txt");
        let text = std::fs::read_to_string(&path).expect("circular fixture");
        let cases = parse_circular(&text);
        assert_eq!(cases.len(), 4);
        let torus = match_circular(&cases[0], PROFILE_CIRCLE, PATH_CURVE1, 100, 150, true);
        let tube = match_circular(&cases[1], PROFILE_SQUARE, PATH_CURVE1, 100, 150, false);
        let sphere = match_circular(&cases[2], PROFILE_HALF_CIRCLE, PATH_CURVE1, 100, 100, true);
        let high = match_circular(&cases[3], PROFILE_CIRCLE, PATH_CURVE1, 100, 150, true);
        assert_eq!(torus.case_name, "torus");
        assert_eq!(tube.case_name, "tube");
        assert_eq!(sphere.case_name, "sphere");
        assert_eq!(high.case_name, "torus-high");
        assert_eq!(cases[0].lod, 16);
        assert_eq!(cases[3].lod, 32);
        assert_eq!(high.rings.outer_vertex_count, 25);
        // Twenty-four path steps plus the closing sample. The profile side
        // count is the LOD, not that step count.
        assert_eq!(torus.rings.layer_count, 25);
        assert_eq!(tube.rings.layer_count, 25);
        assert_eq!(sphere.rings.layer_count, 25);
        assert!(torus.rings.layer_vertex_count > tube.rings.layer_vertex_count);
        assert!(sphere.rings.faces.len() > tube.rings.faces.len());
    }

    #[test]
    fn parameter_sweep_matches_the_pinned_profiles() {
        let path = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../fixtures/jolt-file/sweep/extrude.txt");
        let text = std::fs::read_to_string(&path).expect("sweep fixture");
        let cases = parse_sweep(&text);
        assert_eq!(cases.len(), 10);
        let matched: Vec<Matched> = cases.iter().map(match_sweep).collect();
        assert_eq!(matched[0].case_name, "taper-box");
        assert_eq!(matched[1].case_name, "twist-box");
        assert_eq!(matched[2].case_name, "shear-box");
        assert_eq!(matched[3].case_name, "path-cut-box");
        assert_eq!(matched[4].case_name, "skew-torus");
        assert_eq!(matched[5].case_name, "radius-torus");
        assert_eq!(matched[6].case_name, "turn-torus");
        assert_eq!(matched[7].case_name, "twist-torus");
        assert_eq!(matched[8].case_name, "shear-torus");
        assert_eq!(matched[9].case_name, "taper-skew-torus");
        assert_eq!(matched[9].rings.layer_count, 25);
        assert_eq!(matched[0].rings.layer_count, 2);
        assert!(matched[1].rings.layer_count > 2);
        assert!(matched[6].rings.layer_count > 25);
        assert_ne!(matched[2].rings.vertices, matched[0].rings.vertices);
        assert_ne!(matched[8].rings.layer_turns, matched[4].rings.layer_turns);
    }

    fn match_sweep(fixture: &SweepCase) -> Matched {
        assert_eq!(fixture.hollow, 0);
        assert_eq!(fixture.profile_end, 0);
        assert_eq!(
            fixture.size_bits,
            [2.0f32.to_bits(), 3.0f32.to_bits(), 4.0f32.to_bits()]
        );
        match fixture.name.as_str() {
            "taper-box" => {
                assert_eq!(fixture.path_curve, PATH_STRAIGHT);
                assert_eq!(fixture.profile_curve, PROFILE_SQUARE);
                assert_eq!(fixture.path_scale_x, 50);
                assert_eq!(fixture.path_scale_y, 150);
                assert_eq!(fixture.path_shear_x, 0);
                assert_eq!(fixture.path_shear_y, 0);
                assert_eq!(fixture.path_twist, 0);
                assert_eq!(fixture.path_begin, 0);
                assert_eq!(fixture.bottom_cap, "flip v1 with v3");
            }
            "twist-box" => {
                assert_eq!(fixture.path_curve, PATH_STRAIGHT);
                assert_eq!(fixture.path_twist, 100);
                assert_eq!(fixture.path_twist_begin, 0);
                assert_eq!(fixture.path_scale_x, 100);
                assert_eq!(fixture.path_scale_y, 100);
                assert_eq!(fixture.bottom_cap, "flip v1 with v3");
            }
            "shear-box" => {
                assert_eq!(fixture.path_curve, PATH_STRAIGHT);
                assert_eq!(fixture.path_shear_x, 40);
                assert_eq!(fixture.path_shear_y, 216);
                assert_eq!(fixture.path_twist, 0);
                assert_eq!(fixture.path_scale_x, 100);
                assert_eq!(fixture.bottom_cap, "flip v1 with v3");
            }
            "path-cut-box" => {
                assert_eq!(fixture.path_curve, PATH_STRAIGHT);
                assert_eq!(fixture.path_begin, 12500);
                assert_eq!(fixture.path_end, 12500);
                assert_eq!(fixture.path_scale_x, 100);
                assert_eq!(fixture.path_twist, 0);
                assert_eq!(fixture.bottom_cap, "flip v1 with v3");
            }
            "skew-torus" => {
                assert_eq!(fixture.path_curve, PATH_CURVE1);
                assert_eq!(fixture.profile_curve, PROFILE_CIRCLE);
                assert_eq!(fixture.path_scale_x, 100);
                assert_eq!(fixture.path_scale_y, 150);
                assert_eq!(fixture.path_skew, 40);
                assert_eq!(fixture.path_twist, 0);
                assert_eq!(fixture.path_revolutions, 0);
                assert_eq!(fixture.bottom_cap, "flip v1 with v3");
            }
            "radius-torus" => {
                assert_eq!(fixture.path_curve, PATH_CURVE1);
                assert_eq!(fixture.path_radius_offset, 40);
                assert_eq!(fixture.path_skew, 0);
                assert_eq!(fixture.path_scale_y, 150);
                assert_eq!(fixture.bottom_cap, "flip v1 with v3");
            }
            "turn-torus" => {
                assert_eq!(fixture.path_curve, PATH_CURVE1);
                assert_eq!(fixture.path_revolutions, 66);
                assert_eq!(fixture.path_skew, 0);
                assert_eq!(fixture.path_twist, 0);
                assert_eq!(fixture.bottom_cap, "none");
            }
            "twist-torus" => {
                assert_eq!(fixture.path_curve, PATH_CURVE1);
                assert_eq!(fixture.path_twist, 50);
                assert_eq!(fixture.path_twist_begin, 0);
                assert_eq!(fixture.path_skew, 0);
                assert_eq!(fixture.bottom_cap, "flip v1 with v3");
            }
            "shear-torus" => {
                assert_eq!(fixture.path_curve, PATH_CURVE1);
                assert_eq!(fixture.path_shear_y, 40);
                assert_eq!(fixture.path_shear_x, 0);
                assert_eq!(fixture.path_skew, 0);
                assert_eq!(fixture.path_twist, 0);
                assert_eq!(fixture.path_revolutions, 0);
                assert_eq!(fixture.bottom_cap, "none");
            }
            "taper-skew-torus" => {
                assert_eq!(fixture.path_curve, PATH_CURVE1);
                assert_eq!(fixture.profile_curve, PROFILE_CIRCLE);
                assert_eq!(fixture.path_scale_x, 100);
                assert_eq!(fixture.path_scale_y, 150);
                assert_eq!(fixture.path_skew, 40);
                assert_eq!(fixture.path_taper_x, 100);
                assert_eq!(fixture.path_taper_y, -100);
                assert_eq!(fixture.path_twist, 0);
                assert_eq!(fixture.path_revolutions, 0);
                assert_eq!(fixture.bottom_cap, "flip v1 with v3");
            }
            other => panic!("unexpected sweep case {other}"),
        }
        let size = [
            f32::from_bits(fixture.size_bits[0]),
            f32::from_bits(fixture.size_bits[1]),
            f32::from_bits(fixture.size_bits[2]),
        ];
        let got = if fixture.path_curve == PATH_STRAIGHT || fixture.path_curve == PATH_FLEXIBLE {
            straight_rings(&StraightPrim {
                profile_begin: fixture.profile_begin,
                profile_end: fixture.profile_end,
                path_begin: fixture.path_begin,
                path_end: fixture.path_end,
                profile_curve: fixture.profile_curve,
                path_curve: fixture.path_curve,
                profile_hollow: fixture.hollow,
                path_scale_x: fixture.path_scale_x,
                path_scale_y: fixture.path_scale_y,
                path_shear_x: fixture.path_shear_x,
                path_shear_y: fixture.path_shear_y,
                path_twist: fixture.path_twist,
                path_twist_begin: fixture.path_twist_begin,
                size,
                lod: LOD_MEDIUM as f32,
            })
            .expect("sweep straight extrusion")
        } else {
            circular_rings(&CircularPrim {
                profile_begin: fixture.profile_begin,
                profile_end: fixture.profile_end,
                path_begin: fixture.path_begin,
                path_end: fixture.path_end,
                profile_curve: fixture.profile_curve,
                path_curve: fixture.path_curve,
                path_scale_x: fixture.path_scale_x,
                path_scale_y: fixture.path_scale_y,
                path_shear_x: fixture.path_shear_x,
                path_shear_y: fixture.path_shear_y,
                path_twist: fixture.path_twist,
                path_twist_begin: fixture.path_twist_begin,
                path_taper_x: fixture.path_taper_x,
                path_taper_y: fixture.path_taper_y,
                path_skew: fixture.path_skew,
                path_radius_offset: fixture.path_radius_offset,
                path_revolutions: fixture.path_revolutions,
                profile_hollow: fixture.hollow,
                size,
                lod: LOD_MEDIUM as f32,
            })
            .expect("sweep circular extrusion")
        };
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
        assert_eq!(digest(&got), fixture.digest);
        Matched {
            case_name: fixture.name.clone(),
            rings: got,
        }
    }

    struct SweepCase {
        name: String,
        profile_begin: u16,
        profile_end: u16,
        path_begin: u16,
        path_end: u16,
        profile_curve: u8,
        path_curve: u8,
        path_scale_x: u8,
        path_scale_y: u8,
        path_shear_x: u8,
        path_shear_y: u8,
        path_twist: i8,
        path_twist_begin: i8,
        path_taper_x: i8,
        path_taper_y: i8,
        path_skew: i8,
        path_radius_offset: i8,
        path_revolutions: u8,
        hollow: u16,
        bottom_cap: String,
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

    fn parse_sweep(text: &str) -> Vec<SweepCase> {
        let mut lines = text.lines();
        assert_eq!(lines.next(), Some("format 1"));
        assert_eq!(lines.next(), Some("method TryGetPrimProfileRings"));
        assert_eq!(lines.next(), Some("source Meshmerizer.cs 786-814"));
        assert_eq!(lines.next(), Some("source_extrude Meshmerizer.cs 821-947"));
        assert_eq!(lines.next(), Some("source_profile PrimMesher.cs 608"));
        assert_eq!(lines.next(), Some("source_angles PrimMesher.cs 503"));
        assert_eq!(lines.next(), Some("source_path PrimMesher.cs 1240"));
        assert_eq!(lines.next(), Some("source_create PrimMesher.cs 1263"));
        assert_eq!(lines.next(), Some("source_mesh PrimMesher.cs 1453"));
        assert_eq!(lines.next(), Some("source_extrude_fn PrimMesher.cs 1703"));
        assert_eq!(lines.next(), Some("path mixed"));
        assert_eq!(lines.next(), Some("winding v1 v2 v3"));
        assert_eq!(lines.next(), Some("bottom_cap per-case"));
        assert_eq!(lines.next(), Some("cases 10"));
        let mut cases = Vec::new();
        for name in [
            "taper-box",
            "twist-box",
            "shear-box",
            "path-cut-box",
            "skew-torus",
            "radius-torus",
            "turn-torus",
            "twist-torus",
            "shear-torus",
            "taper-skew-torus",
        ] {
            let expected = format!("case {name}");
            assert_eq!(lines.next(), Some(expected.as_str()));
            cases.push(read_sweep_case(&mut lines, name));
        }
        assert_eq!(lines.next(), None);
        cases
    }

    fn read_sweep_case<'a>(lines: &mut impl Iterator<Item = &'a str>, name: &str) -> SweepCase {
        let profile_begin = keyed_u16(lines.next(), "profile_begin");
        let profile_end = keyed_u16(lines.next(), "profile_end");
        let path_begin = keyed_u16(lines.next(), "path_begin");
        let path_end = keyed_u16(lines.next(), "path_end");
        let profile_curve = keyed_u16(lines.next(), "profile_curve") as u8;
        let path_curve = keyed_u16(lines.next(), "path_curve") as u8;
        let path_scale_x = keyed_u16(lines.next(), "path_scale_x") as u8;
        let path_scale_y = keyed_u16(lines.next(), "path_scale_y") as u8;
        let path_shear_x = keyed_u16(lines.next(), "path_shear_x") as u8;
        let path_shear_y = keyed_u16(lines.next(), "path_shear_y") as u8;
        let path_twist = keyed_i8(lines.next(), "path_twist");
        let path_twist_begin = keyed_i8(lines.next(), "path_twist_begin");
        let path_taper_x = keyed_i8(lines.next(), "path_taper_x");
        let path_taper_y = keyed_i8(lines.next(), "path_taper_y");
        let path_skew = keyed_i8(lines.next(), "path_skew");
        let path_radius_offset = keyed_i8(lines.next(), "path_radius_offset");
        let path_revolutions = keyed_u16(lines.next(), "path_revolutions") as u8;
        let hollow = keyed_u16(lines.next(), "hollow");
        let bottom_cap = keyed_string(lines.next(), "bottom_cap");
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
        SweepCase {
            name: name.to_owned(),
            profile_begin,
            profile_end,
            path_begin,
            path_end,
            profile_curve,
            path_curve,
            path_scale_x,
            path_scale_y,
            path_shear_x,
            path_shear_y,
            path_twist,
            path_twist_begin,
            path_taper_x,
            path_taper_y,
            path_skew,
            path_radius_offset,
            path_revolutions,
            hollow,
            bottom_cap,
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

    fn keyed_i8(line: Option<&str>, key: &str) -> i8 {
        keyed_string(line, key).parse().expect(key)
    }

    #[test]
    fn hollow_and_cut_seams_match_the_pinned_profiles() {
        let path = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../fixtures/jolt-file/hollow/extrude.txt");
        let text = std::fs::read_to_string(&path).expect("hollow fixture");
        let cases = parse_hollow(&text);
        assert_eq!(cases.len(), 5);
        let box_hollow = match_hollow(&cases[0], PATH_STRAIGHT, 1, 100, 100, 0, "flip v1 with v3");
        let cut_hollow = match_hollow(
            &cases[1],
            PATH_STRAIGHT,
            1,
            100,
            100,
            9375,
            "flip v1 with v3",
        );
        let square_hole =
            match_hollow(&cases[2], PATH_STRAIGHT, 32, 100, 100, 0, "flip v1 with v3");
        let round_hole = match_hollow(&cases[3], PATH_STRAIGHT, 17, 100, 100, 0, "flip v1 with v3");
        let torus_hollow = match_hollow(&cases[4], PATH_CURVE1, 0, 100, 150, 0, "none");
        assert_eq!(box_hollow.case_name, "box-hollow");
        assert_eq!(cut_hollow.case_name, "box-cut-hollow");
        assert_eq!(square_hole.case_name, "circle-square-hollow");
        assert_eq!(round_hole.case_name, "square-circle-hollow");
        assert_eq!(torus_hollow.case_name, "torus-hollow");
        assert!(round_hole.rings.outer_vertex_count < round_hole.rings.hollow_vertex_count);
        assert_eq!(box_hollow.rings.layer_count, 2);
        assert_eq!(cut_hollow.rings.layer_count, 2);
        assert_eq!(square_hole.rings.layer_count, 2);
        assert_eq!(torus_hollow.rings.layer_count, 25);
        assert!(box_hollow.rings.hollow_vertex_count > 0);
        assert!(cut_hollow.rings.hollow_vertex_count > 0);
        assert!(square_hole.rings.hollow_vertex_count > 0);
        assert!(torus_hollow.rings.hollow_vertex_count > 0);
        assert!(!box_hollow.rings.has_centre);
        assert_ne!(
            square_hole.rings.hollow_vertex_count,
            square_hole.rings.outer_vertex_count
        );
        // The cut keeps the equal-count stitch and moves the opened corner.
        assert_ne!(cut_hollow.rings.vertices, box_hollow.rings.vertices);
    }

    fn match_hollow(
        fixture: &HollowCase,
        path_curve: u8,
        profile_curve: u8,
        path_scale_x: u8,
        path_scale_y: u8,
        profile_begin: u16,
        bottom_cap: &str,
    ) -> Matched {
        assert_eq!(fixture.profile_begin, profile_begin);
        assert_eq!(fixture.profile_end, 0);
        assert_eq!(fixture.path_begin, 0);
        assert_eq!(fixture.path_end, 0);
        assert_eq!(fixture.profile_curve, profile_curve);
        assert_eq!(fixture.path_curve, path_curve);
        assert_eq!(fixture.path_scale_x, path_scale_x);
        assert_eq!(fixture.path_scale_y, path_scale_y);
        assert_eq!(fixture.hollow, 27500);
        assert_eq!(fixture.bottom_cap, bottom_cap);
        assert_eq!(
            fixture.size_bits,
            [2.0f32.to_bits(), 3.0f32.to_bits(), 4.0f32.to_bits()]
        );
        let size = [
            f32::from_bits(fixture.size_bits[0]),
            f32::from_bits(fixture.size_bits[1]),
            f32::from_bits(fixture.size_bits[2]),
        ];
        let got = if path_curve == PATH_STRAIGHT {
            straight_rings(&StraightPrim {
                profile_begin: fixture.profile_begin,
                profile_end: fixture.profile_end,
                path_begin: fixture.path_begin,
                path_end: fixture.path_end,
                profile_curve: fixture.profile_curve,
                path_curve: fixture.path_curve,
                profile_hollow: fixture.hollow,
                path_scale_x: 100,
                path_scale_y: 100,
                path_shear_x: 0,
                path_shear_y: 0,
                path_twist: 0,
                path_twist_begin: 0,
                size,
                lod: LOD_MEDIUM as f32,
            })
            .expect("hollow straight extrusion")
        } else {
            circular_rings(&CircularPrim {
                profile_begin: fixture.profile_begin,
                profile_end: fixture.profile_end,
                path_begin: fixture.path_begin,
                path_end: fixture.path_end,
                profile_curve: fixture.profile_curve,
                path_curve: fixture.path_curve,
                path_scale_x: fixture.path_scale_x,
                path_scale_y: fixture.path_scale_y,
                path_shear_x: 0,
                path_shear_y: 0,
                path_twist: 0,
                path_twist_begin: 0,
                path_taper_x: 0,
                path_taper_y: 0,
                path_skew: 0,
                path_radius_offset: 0,
                path_revolutions: 0,
                profile_hollow: fixture.hollow,
                size,
                lod: LOD_MEDIUM as f32,
            })
            .expect("hollow circular extrusion")
        };
        assert_eq!(got.layer_count, fixture.layer_count);
        assert_eq!(got.layer_vertex_count, fixture.layer_vertex_count);
        assert_eq!(got.has_centre, fixture.has_centre);
        assert_eq!(got.outer_vertex_count, fixture.outer_vertex_count);
        assert_eq!(got.hollow_vertex_count, fixture.hollow_vertex_count);
        assert!(got.hollow_vertex_count > 0);
        assert_eq!(bits_of(&got.profile_angles), fixture.angles);
        assert_eq!(bits_of(&got.layer_turns), fixture.turns);
        assert_eq!(bits_of(&got.layer_twists), fixture.twists);
        assert_eq!(vertex_bits(&got.vertices), fixture.vertices);
        assert_eq!(got.faces, fixture.faces);
        assert_eq!(digest(&got), fixture.digest);
        Matched {
            case_name: fixture.name.clone(),
            rings: got,
        }
    }

    struct HollowCase {
        name: String,
        profile_begin: u16,
        profile_end: u16,
        path_begin: u16,
        path_end: u16,
        profile_curve: u8,
        path_curve: u8,
        path_scale_x: u8,
        path_scale_y: u8,
        hollow: u16,
        bottom_cap: String,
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

    fn parse_hollow(text: &str) -> Vec<HollowCase> {
        let mut lines = text.lines();
        assert_eq!(lines.next(), Some("format 1"));
        assert_eq!(lines.next(), Some("method TryGetPrimProfileRings"));
        assert_eq!(lines.next(), Some("source Meshmerizer.cs 786-814"));
        assert_eq!(lines.next(), Some("source_extrude Meshmerizer.cs 821-947"));
        assert_eq!(lines.next(), Some("source_profile PrimMesher.cs 608"));
        assert_eq!(lines.next(), Some("source_hollow PrimMesher.cs 675-918"));
        assert_eq!(lines.next(), Some("source_angles PrimMesher.cs 503"));
        assert_eq!(lines.next(), Some("source_path PrimMesher.cs 1240"));
        assert_eq!(lines.next(), Some("source_mesh PrimMesher.cs 1453"));
        assert_eq!(lines.next(), Some("source_extrude_fn PrimMesher.cs 1703"));
        assert_eq!(lines.next(), Some("source_measure PrimMesher.cs 1618-1656"));
        assert_eq!(lines.next(), Some("path mixed"));
        assert_eq!(lines.next(), Some("winding v1 v2 v3"));
        assert_eq!(lines.next(), Some("bottom_cap per-case"));
        assert_eq!(lines.next(), Some("cases 5"));
        let mut cases = Vec::new();
        for name in [
            "box-hollow",
            "box-cut-hollow",
            "circle-square-hollow",
            "square-circle-hollow",
            "torus-hollow",
        ] {
            let expected = format!("case {name}");
            assert_eq!(lines.next(), Some(expected.as_str()));
            cases.push(read_hollow_case(&mut lines, name));
        }
        assert_eq!(lines.next(), None);
        cases
    }

    fn read_hollow_case<'a>(lines: &mut impl Iterator<Item = &'a str>, name: &str) -> HollowCase {
        let profile_begin = keyed_u16(lines.next(), "profile_begin");
        let profile_end = keyed_u16(lines.next(), "profile_end");
        let path_begin = keyed_u16(lines.next(), "path_begin");
        let path_end = keyed_u16(lines.next(), "path_end");
        let profile_curve = keyed_u16(lines.next(), "profile_curve") as u8;
        let path_curve = keyed_u16(lines.next(), "path_curve") as u8;
        let path_scale_x = keyed_u16(lines.next(), "path_scale_x") as u8;
        let path_scale_y = keyed_u16(lines.next(), "path_scale_y") as u8;
        let hollow = keyed_u16(lines.next(), "hollow");
        let bottom_cap = keyed_string(lines.next(), "bottom_cap");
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
        HollowCase {
            name: name.to_owned(),
            profile_begin,
            profile_end,
            path_begin,
            path_end,
            profile_curve,
            path_curve,
            path_scale_x,
            path_scale_y,
            hollow,
            bottom_cap,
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

    #[test]
    fn a_straight_path_is_not_a_circular_extrusion() {
        let mut shape = closed_circle();
        shape.path_curve = PATH_STRAIGHT;
        assert!(circular_rings(&shape).is_none());
        shape.path_curve = PATH_CURVE1;
        shape.lod = LOD_HIGH as f32;
        let high = circular_rings(&shape).expect("high detail");
        assert_eq!(high.outer_vertex_count, 25);
    }

    fn closed_circle() -> CircularPrim {
        CircularPrim {
            profile_begin: 0,
            profile_end: 0,
            path_begin: 0,
            path_end: 0,
            profile_curve: PROFILE_CIRCLE,
            path_curve: PATH_CURVE1,
            path_scale_x: 100,
            path_scale_y: 150,
            path_shear_x: 0,
            path_shear_y: 0,
            path_twist: 0,
            path_twist_begin: 0,
            path_taper_x: 0,
            path_taper_y: 0,
            path_skew: 0,
            path_radius_offset: 0,
            path_revolutions: 0,
            profile_hollow: 0,
            size: [2.0, 3.0, 4.0],
            lod: LOD_MEDIUM as f32,
        }
    }

    fn match_circular(
        fixture: &CircularCase,
        profile_curve: u8,
        path_curve: u8,
        path_scale_x: u8,
        path_scale_y: u8,
        has_centre: bool,
    ) -> Matched {
        assert_eq!(fixture.profile_begin, 0);
        assert_eq!(fixture.profile_end, 0);
        assert_eq!(fixture.path_begin, 0);
        assert_eq!(fixture.path_end, 0);
        assert_eq!(fixture.profile_curve, profile_curve);
        assert_eq!(fixture.path_curve, path_curve);
        assert_eq!(fixture.path_scale_x, path_scale_x);
        assert_eq!(fixture.path_scale_y, path_scale_y);
        assert_eq!(fixture.hollow, 0);
        assert_eq!(
            fixture.size_bits,
            [2.0f32.to_bits(), 3.0f32.to_bits(), 4.0f32.to_bits()]
        );
        let got = circular_rings(&CircularPrim {
            profile_begin: fixture.profile_begin,
            profile_end: fixture.profile_end,
            path_begin: fixture.path_begin,
            path_end: fixture.path_end,
            profile_curve: fixture.profile_curve,
            path_curve: fixture.path_curve,
            path_scale_x: fixture.path_scale_x,
            path_scale_y: fixture.path_scale_y,
            path_shear_x: 0,
            path_shear_y: 0,
            path_twist: 0,
            path_twist_begin: 0,
            path_taper_x: 0,
            path_taper_y: 0,
            path_skew: 0,
            path_radius_offset: 0,
            path_revolutions: 0,
            profile_hollow: fixture.hollow,
            size: [
                f32::from_bits(fixture.size_bits[0]),
                f32::from_bits(fixture.size_bits[1]),
                f32::from_bits(fixture.size_bits[2]),
            ],
            lod: fixture.lod as f32,
        })
        .expect("circular extrusion");
        assert_eq!(got.layer_count, fixture.layer_count);
        assert_eq!(got.layer_vertex_count, fixture.layer_vertex_count);
        assert_eq!(got.has_centre, has_centre);
        assert_eq!(got.has_centre, fixture.has_centre);
        assert_eq!(got.outer_vertex_count, fixture.outer_vertex_count);
        assert_eq!(got.hollow_vertex_count, 0);
        assert_eq!(got.hollow_vertex_count, fixture.hollow_vertex_count);
        assert_eq!(bits_of(&got.profile_angles), fixture.angles);
        assert_eq!(bits_of(&got.layer_turns), fixture.turns);
        assert_eq!(bits_of(&got.layer_twists), fixture.twists);
        assert_eq!(vertex_bits(&got.vertices), fixture.vertices);
        assert_eq!(got.faces, fixture.faces);
        assert_eq!(digest(&got), fixture.digest);
        Matched {
            case_name: fixture.name.clone(),
            rings: got,
        }
    }

    struct CircularCase {
        name: String,
        profile_begin: u16,
        profile_end: u16,
        path_begin: u16,
        path_end: u16,
        profile_curve: u8,
        path_curve: u8,
        path_scale_x: u8,
        path_scale_y: u8,
        hollow: u16,
        size_bits: [u32; 3],
        lod: i32,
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

    fn parse_circular(text: &str) -> Vec<CircularCase> {
        let mut lines = text.lines();
        assert_eq!(lines.next(), Some("format 1"));
        assert_eq!(lines.next(), Some("method TryGetPrimProfileRings"));
        assert_eq!(lines.next(), Some("source Meshmerizer.cs 786-814"));
        assert_eq!(lines.next(), Some("source_extrude Meshmerizer.cs 919-947"));
        assert_eq!(lines.next(), Some("source_profile PrimMesher.cs 608"));
        assert_eq!(lines.next(), Some("source_angles PrimMesher.cs 503"));
        assert_eq!(lines.next(), Some("source_path PrimMesher.cs 1240"));
        assert_eq!(lines.next(), Some("source_mesh PrimMesher.cs 1453"));
        assert_eq!(lines.next(), Some("source_extrude_fn PrimMesher.cs 1703"));
        assert_eq!(lines.next(), Some("path circular"));
        assert_eq!(lines.next(), Some("winding v1 v2 v3"));
        assert_eq!(lines.next(), Some("bottom_cap none"));
        let cases_line = lines.next().expect("cases");
        let count: usize = cases_line
            .strip_prefix("cases ")
            .expect("cases")
            .parse()
            .expect("case count");
        assert_eq!(count, 4);
        let mut cases = Vec::new();
        for _ in 0..count {
            let line = lines.next().expect("case");
            let name = line.strip_prefix("case ").expect("case name");
            cases.push(read_circular_case(&mut lines, name));
        }
        assert_eq!(lines.next(), None);
        cases
    }

    fn read_circular_case<'a>(
        lines: &mut impl Iterator<Item = &'a str>,
        name: &str,
    ) -> CircularCase {
        let profile_begin = keyed_u16(lines.next(), "profile_begin");
        let profile_end = keyed_u16(lines.next(), "profile_end");
        let path_begin = keyed_u16(lines.next(), "path_begin");
        let path_end = keyed_u16(lines.next(), "path_end");
        let profile_curve = keyed_u16(lines.next(), "profile_curve") as u8;
        let path_curve = keyed_u16(lines.next(), "path_curve") as u8;
        let path_scale_x = keyed_u16(lines.next(), "path_scale_x") as u8;
        let path_scale_y = keyed_u16(lines.next(), "path_scale_y") as u8;
        let hollow = keyed_u16(lines.next(), "hollow");
        let size_bits = keyed_hex3(lines.next(), "size");
        let lod_line = lines.next().expect("lod");
        let lod: i32 = lod_line
            .strip_prefix("lod ")
            .expect("lod")
            .parse()
            .expect("lod number");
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
        CircularCase {
            name: name.to_owned(),
            profile_begin,
            profile_end,
            path_begin,
            path_end,
            profile_curve,
            path_curve,
            path_scale_x,
            path_scale_y,
            hollow,
            size_bits,
            lod,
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

    #[test]
    fn a_circular_path_is_not_a_straight_extrusion() {
        let mut shape = uncut(PROFILE_SQUARE);
        shape.path_curve = 32;
        assert!(straight_rings(&shape).is_none());
    }

    /// `ExtrudePrimShape` gives a straight half-circle the circle's sides and
    /// the upper half of the cut range (`Meshmerizer.cs` 852–864): a half
    /// cylinder whose flat face is the cut, not a refusal.
    #[test]
    fn a_straight_half_circle_is_a_half_cylinder() {
        let half = straight_rings(&uncut(PROFILE_HALF_CIRCLE)).expect("half circle");
        let full = straight_rings(&uncut(PROFILE_CIRCLE)).expect("circle");
        assert_eq!(half.layer_count, 2);
        assert_eq!(profile_range(PROFILE_HALF_CIRCLE, 0, 0), (0.5, 1.0));
        // Every point is on one side of the cut plane through the axis.
        let ys: Vec<f32> = half.vertices.iter().map(|v| v[1]).collect();
        assert!(ys.iter().all(|y| *y <= 1e-6) || ys.iter().all(|y| *y >= -1e-6));
        assert!(half.outer_vertex_count < full.outer_vertex_count);
    }

    fn uncut(profile_curve: u8) -> StraightPrim {
        StraightPrim {
            profile_begin: 0,
            profile_end: 0,
            path_begin: 0,
            path_end: 0,
            profile_curve,
            path_curve: PATH_STRAIGHT,
            profile_hollow: 0,
            path_scale_x: 100,
            path_scale_y: 100,
            path_shear_x: 0,
            path_shear_y: 0,
            path_twist: 0,
            path_twist_begin: 0,
            size: [2.0, 3.0, 4.0],
            lod: LOD_MEDIUM as f32,
        }
    }

    struct Matched {
        case_name: String,
        rings: PrimRings,
    }

    fn match_case(fixture: &StraightCase, profile_curve: u8, has_centre: bool) -> Matched {
        assert_eq!(fixture.profile_begin, 0);
        assert_eq!(fixture.profile_end, 0);
        assert_eq!(fixture.path_begin, 0);
        assert_eq!(fixture.path_end, 0);
        assert_eq!(fixture.profile_curve, profile_curve);
        assert_eq!(fixture.path_curve, PATH_STRAIGHT);
        assert_eq!(fixture.hollow, 0);
        assert_eq!(
            fixture.size_bits,
            [2.0f32.to_bits(), 3.0f32.to_bits(), 4.0f32.to_bits()]
        );
        let got = straight_rings(&StraightPrim {
            profile_begin: fixture.profile_begin,
            profile_end: fixture.profile_end,
            path_begin: fixture.path_begin,
            path_end: fixture.path_end,
            profile_curve: fixture.profile_curve,
            path_curve: fixture.path_curve,
            profile_hollow: fixture.hollow,
            path_scale_x: 100,
            path_scale_y: 100,
            path_shear_x: 0,
            path_shear_y: 0,
            path_twist: 0,
            path_twist_begin: 0,
            size: [
                f32::from_bits(fixture.size_bits[0]),
                f32::from_bits(fixture.size_bits[1]),
                f32::from_bits(fixture.size_bits[2]),
            ],
            lod: fixture.lod as f32,
        })
        .expect("straight extrusion");
        assert_eq!(got.layer_count, fixture.layer_count);
        assert_eq!(got.layer_vertex_count, fixture.layer_vertex_count);
        assert_eq!(got.has_centre, has_centre);
        assert_eq!(got.has_centre, fixture.has_centre);
        assert_eq!(got.outer_vertex_count, fixture.outer_vertex_count);
        assert_eq!(got.hollow_vertex_count, 0);
        assert_eq!(got.hollow_vertex_count, fixture.hollow_vertex_count);
        assert_eq!(bits_of(&got.profile_angles), fixture.angles);
        assert_eq!(bits_of(&got.layer_turns), fixture.turns);
        assert_eq!(bits_of(&got.layer_twists), fixture.twists);
        assert_eq!(vertex_bits(&got.vertices), fixture.vertices);
        assert_eq!(got.faces, fixture.faces);
        assert_eq!(digest(&got), fixture.digest);
        assert_eq!(got.faces[0], fixture.faces[0]);
        Matched {
            case_name: fixture.name.clone(),
            rings: got,
        }
    }

    fn cut_box_faces() -> Vec<[u32; 3]> {
        cut_box_rings(&cut_box()).expect("cut box").faces
    }

    struct StraightCase {
        name: String,
        profile_begin: u16,
        profile_end: u16,
        path_begin: u16,
        path_end: u16,
        profile_curve: u8,
        path_curve: u8,
        hollow: u16,
        size_bits: [u32; 3],
        lod: i32,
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

    fn parse_straight(text: &str) -> Vec<StraightCase> {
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
        assert_eq!(lines.next(), Some("path linear"));
        assert_eq!(lines.next(), Some("winding v1 v2 v3"));
        assert_eq!(lines.next(), Some("bottom_cap flip v1 with v3"));
        let cases_line = lines.next().expect("cases");
        let count: usize = cases_line
            .strip_prefix("cases ")
            .expect("cases")
            .parse()
            .expect("case count");
        assert_eq!(count, 4);
        let mut cases = Vec::new();
        for _ in 0..count {
            let line = lines.next().expect("case");
            let name = line.strip_prefix("case ").expect("case name");
            cases.push(read_straight_case(&mut lines, name));
        }
        assert_eq!(lines.next(), None);
        cases
    }

    fn read_straight_case<'a>(
        lines: &mut impl Iterator<Item = &'a str>,
        name: &str,
    ) -> StraightCase {
        let profile_begin = keyed_u16(lines.next(), "profile_begin");
        let profile_end = keyed_u16(lines.next(), "profile_end");
        let path_begin = keyed_u16(lines.next(), "path_begin");
        let path_end = keyed_u16(lines.next(), "path_end");
        let profile_curve = keyed_u16(lines.next(), "profile_curve") as u8;
        let path_curve = keyed_u16(lines.next(), "path_curve") as u8;
        let hollow = keyed_u16(lines.next(), "hollow");
        let size_bits = keyed_hex3(lines.next(), "size");
        let lod_line = lines.next().expect("lod");
        let lod: i32 = lod_line
            .strip_prefix("lod ")
            .expect("lod")
            .parse()
            .expect("lod number");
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
        StraightCase {
            name: name.to_owned(),
            profile_begin,
            profile_end,
            path_begin,
            path_end,
            profile_curve,
            path_curve,
            hollow,
            size_bits,
            lod,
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

    // The hull cook refuses `physics.prim-points` as well (Q391), so this
    // count is shared beyond this module's tests: take the crate-wide
    // limit-test lock instead of a module-local one.
    fn limits_lock() -> std::sync::MutexGuard<'static, ()> {
        crate::terrain::test_refusal_lock()
    }

    /// The production angle domain: the side counts the LOD switch picks
    /// (3, 4, 6, 12 and 24, at any LOD) and the angles [`profile_range`]
    /// keeps within 0..=2π. None of these calls overflows the step index,
    /// and none grows the angle vector past the side count.
    fn production_angles_stay_bounded() {
        let two_pi = 2.0 * (std::f64::consts::PI as f32);
        for sides in [3, 4, 6, 12, 24] {
            for curve in [0u8, 1, 3, 5, 0x10, 0x21, 0x31, 0xff] {
                for (begin, end) in [
                    (0u16, 0u16),
                    (9375, 0),
                    (0, 65535),
                    (65535, 65535),
                    (46875, 15625),
                ] {
                    let (start, stop) = profile_range(curve, begin, end);
                    if let Some(angles) = make_angles(sides, start * two_pi, stop * two_pi) {
                        assert!(angles.len() <= sides as usize + 3, "sides {sides}");
                    }
                }
            }
        }
    }

    /// F062: the 38 stored bytes carry, in the harness's seven-field
    /// layout, the six f32 fields and a step count of 1,610,612,770 at
    /// bytes 24..28. The twists are tiny, so `add_twist_steps` adds nothing
    /// and the loop walks the step count, pushing one 48-byte node per step:
    /// the node vector doubles past 2^27 × 48 = 6,442,450,944 bytes, the
    /// allocation the finding reported. `straight_rings` builds the step
    /// count from the protocol twist bytes, so the production path walks at
    /// most 60 nodes, and the circular arm stops at its layer cap.
    #[test]
    fn f062_build_linear_path() {
        let bytes = include_bytes!("../tests/findings/F062.bin");
        assert_eq!(bytes.len(), 38);
        let word = |at: usize| u32::from_le_bytes(bytes[at..at + 4].try_into().unwrap());
        let steps = i32::from_le_bytes(bytes[24..28].try_into().unwrap());
        assert_eq!(steps, 1_610_612_770);
        let twist_begin = f32::from_bits(word(8));
        let twist_end = f32::from_bits(word(12));
        assert!((twist_end - twist_begin).abs() < 0.01);
        // The loop count of the allocation. The bounded observation of the
        // original operation is `f062_bounded_observation` below; the
        // counts are the reproduction.
        assert!(u64::from(steps as u32) > u64::from(1_u32 << 27));
        assert_eq!(std::mem::size_of::<PathNode>(), 48);
        assert_eq!(
            (1usize << 27) * std::mem::size_of::<PathNode>(),
            6_442_450_944
        );
        // The production bound: the two twist extremes add at most 29 per
        // arm, and the extrusion that walks the worst case stays inside 60
        // layers.
        let begin = twist_radians(straight_twist_degrees(i8::MIN));
        let end = twist_radians(straight_twist_degrees(i8::MAX));
        assert!(add_twist_steps(1, begin, end) <= 30);
        assert!(add_twist_steps(30, begin, end) <= 59);
        let rings = straight_rings(&StraightPrim {
            profile_begin: 0,
            profile_end: 0,
            path_begin: 0,
            path_end: 0,
            profile_curve: PROFILE_SQUARE,
            path_curve: PATH_STRAIGHT,
            profile_hollow: 0,
            path_scale_x: 100,
            path_scale_y: 100,
            path_shear_x: 0,
            path_shear_y: 0,
            path_twist: i8::MAX,
            path_twist_begin: i8::MIN,
            size: [1.0, 1.0, 1.0],
            lod: LOD_MEDIUM as f32,
        })
        .expect("twisted box");
        assert!(rings.layer_count >= 2 && rings.layer_count <= 60);
        // The circular arm stops at its layer cap.
        let circular = circular_rings(&CircularPrim {
            profile_begin: 0,
            profile_end: 0,
            path_begin: 65535,
            path_end: 65535,
            profile_curve: PROFILE_CIRCLE,
            path_curve: PATH_CURVE1,
            path_scale_x: 0,
            path_scale_y: 150,
            path_shear_x: 255,
            path_shear_y: 255,
            path_twist: i8::MIN,
            path_twist_begin: i8::MAX,
            path_taper_x: i8::MIN,
            path_taper_y: i8::MAX,
            path_skew: i8::MAX,
            path_radius_offset: i8::MIN,
            path_revolutions: 255,
            profile_hollow: 65535,
            size: [1.0, 1.0, 1.0],
            lod: LOD_HIGH as f32,
        });
        if let Some(rings) = circular {
            assert!(rings.layer_count <= 256);
            assert!(rings.vertices.len() <= 65_536 && rings.faces.len() <= 65_536);
        }
    }

    /// F062's bounded observation: the original `build_linear_path` call
    /// with the stored step count, in a child capped at 512 MiB of address
    /// space. The node vector doubles until a request past the cap is
    /// refused; the child dies on that request and the allocator prints its
    /// size. The 6,442,450,944-byte total the decoded counts imply is the
    /// finding's report, not this observation; `docs/found/Q402.md` keeps
    /// the two apart.
    #[cfg(target_os = "linux")]
    #[test]
    fn f062_bounded_observation() {
        let bytes = include_bytes!("../tests/findings/F062.bin");
        assert_eq!(bytes.len(), 38);
        let value = |at: usize| f32::from_le_bytes(bytes[at..at + 4].try_into().unwrap());
        let steps = i32::from_le_bytes(bytes[24..28].try_into().unwrap());
        assert_eq!(steps, 1_610_612_770);
        let path = LinearPath {
            path_begin: value(0),
            path_end: value(4),
            twist_begin: value(8),
            twist_end: value(12),
            taper_x: value(16),
            taper_y: value(20),
            shear_x: 0.0,
            shear_y: 0.0,
            steps,
        };
        // A host without `prlimit` cannot impose the cap; `observe` prints
        // the skip, and this test reports nothing.
        let Some(observation) = crate::bounded_observation::observe(
            512 * 1024 * 1024,
            "prim_rings::tests::f062_bounded_observation",
            || {
                let nodes = build_linear_path(&path);
                std::hint::black_box(&nodes);
            },
        ) else {
            return;
        };
        assert!(
            !observation.timed_out,
            "the budgeted child must report inside the wall-clock budget, not run past it: {observation:?}"
        );
        assert!(
            !observation.completed_inside_budget(),
            "the node vector must not finish inside the cap: {observation:?}"
        );
        assert!(
            observation.aborted(),
            "the child must die on SIGABRT at the refused allocation: {observation:?}"
        );
        let refused = observation.refused_allocation().unwrap_or_else(|| {
            panic!("the child must die on the refused allocation: {observation:?}")
        });
        assert!(
            refused >= 32 * 1024 * 1024,
            "the node vector must grow well past a small budget first: {refused}"
        );
        println!(
            "f062 observed: the refused node allocation was {refused} bytes under the 512 MiB cap"
        );
    }

    /// True when the build panics on integer overflow: the debug profile
    /// and a `-C overflow-checks=on` run. The Q402 overflow findings ran
    /// under such a build; a plain release build wraps the same add and
    /// the builder returns instead.
    fn integer_overflow_panics() -> bool {
        let max = std::hint::black_box(i32::MAX);
        std::panic::catch_unwind(move || max + 1).is_err()
    }

    /// F064: the 24 stored bytes are the harness's six f32 fields — path
    /// begin 0, path end 1.3×10^33, twist begin 8.8×10^-44, twist end
    /// −1.48×10^20, taper x 8.1×10^-41, taper y −1.49×10^20 — with the step
    /// count fixed at 1. The twist difference saturates the step cast to
    /// `i32::MAX`, and `1 + i32::MAX` overflows: the panic the finding
    /// reported. `straight_rings` builds the twists from `i8` protocol
    /// bytes, so the production difference stays within about 8 radians.
    #[test]
    fn f064_build_linear_path() {
        let bytes = include_bytes!("../tests/findings/F064.bin");
        assert_eq!(bytes.len(), 24);
        let value = |at: usize| f32::from_le_bytes(bytes[at..at + 4].try_into().unwrap());
        let path = LinearPath {
            path_begin: value(0),
            path_end: value(4),
            twist_begin: value(8),
            twist_end: value(12),
            taper_x: value(16),
            taper_y: value(20),
            shear_x: 0.0,
            shear_y: 0.0,
            steps: 1,
        };
        if integer_overflow_panics() {
            assert!(
                std::panic::catch_unwind(|| build_linear_path(&path)).is_err(),
                "the saturated twist add must not return"
            );
        } else {
            // Without overflow checks the saturated add wraps and the
            // builder returns; assert the documented outcome instead of
            // discarding it: the call returns, and the wrapped step
            // count — `1 + i32::MAX` wraps to `i32::MIN` — is negative,
            // so the node vector stops at the `steps <= 0` guard and
            // stays empty, inside the 60-node production bound.
            let nodes = std::panic::catch_unwind(|| build_linear_path(&path))
                .expect("the wrapped build must return");
            assert!(
                nodes.is_empty(),
                "the wrapped step count must stop the node vector, got {} nodes",
                nodes.len()
            );
        }
        // The production twist domain: `i8` bytes through both arms add at
        // most 29 steps each.
        let begin = twist_radians(straight_twist_degrees(i8::MIN));
        let end = twist_radians(straight_twist_degrees(i8::MAX));
        assert!(add_twist_steps(1, begin, end) <= 30);
        let rings = straight_rings(&StraightPrim {
            profile_begin: 0,
            profile_end: 0,
            path_begin: 0,
            path_end: 0,
            profile_curve: PROFILE_SQUARE,
            path_curve: PATH_STRAIGHT,
            profile_hollow: 0,
            path_scale_x: 100,
            path_scale_y: 100,
            path_shear_x: 0,
            path_shear_y: 0,
            path_twist: i8::MAX,
            path_twist_begin: i8::MIN,
            size: [1.0, 1.0, 1.0],
            lod: LOD_MEDIUM as f32,
        })
        .expect("twisted box");
        assert!(rings.layer_count >= 2 && rings.layer_count <= 60);
    }

    /// F083: the 20 stored bytes are the harness's `LinearPath`: path begin
    /// −3.7×10^-30, path end −0.727, twist begin −2.62×10^16, twist end
    /// −6.8×10^-35, taper x −5.95×10^35, with the step count fixed at 1.
    /// The twist difference saturates the step cast and `1 + i32::MAX`
    /// overflows: the panic the finding reported.
    #[test]
    fn f083_build_linear_path() {
        let bytes = include_bytes!("../tests/findings/F083.bin");
        assert_eq!(bytes.len(), 20);
        let value = |at: usize| f32::from_le_bytes(bytes[at..at + 4].try_into().unwrap());
        let path = LinearPath {
            path_begin: value(0),
            path_end: value(4),
            twist_begin: value(8),
            twist_end: value(12),
            taper_x: value(16),
            taper_y: 0.0,
            shear_x: 0.0,
            shear_y: 0.0,
            steps: 1,
        };
        if integer_overflow_panics() {
            assert!(
                std::panic::catch_unwind(|| build_linear_path(&path)).is_err(),
                "the saturated twist add must not return"
            );
        } else {
            // Without overflow checks the saturated add wraps and the
            // builder returns; assert the documented outcome instead of
            // discarding it: the call returns, and the wrapped step
            // count — `1 + i32::MAX` wraps to `i32::MIN` — is negative,
            // so the node vector stops at the `steps <= 0` guard and
            // stays empty, inside the 60-node production bound.
            let nodes = std::panic::catch_unwind(|| build_linear_path(&path))
                .expect("the wrapped build must return");
            assert!(
                nodes.is_empty(),
                "the wrapped step count must stop the node vector, got {} nodes",
                nodes.len()
            );
        }
    }

    /// F066: the 12 stored bytes are the harness's `build_profile` call:
    /// side count 648, profile start 1.13×10^19 and profile end
    /// 1.37×10^19 (both far past 2π in radians), hollow fixed at 0. The
    /// start step saturates to `i32::MAX` and the first `step += 1`
    /// overflows: the panic the finding reported. `profile_sides` picks 3,
    /// 4, 6, 12 or 24 and `profile_range` keeps the angles within 0..=2π.
    #[test]
    fn f066_build_profile() {
        let bytes = include_bytes!("../tests/findings/F066.bin");
        assert_eq!(bytes.len(), 12);
        let sides = i32::from_le_bytes(bytes[0..4].try_into().unwrap());
        let start = f32::from_bits(u32::from_le_bytes(bytes[4..8].try_into().unwrap()));
        let end = f32::from_bits(u32::from_le_bytes(bytes[8..12].try_into().unwrap()));
        assert_eq!(sides, 648);
        let two_pi = 2.0 * std::f32::consts::PI;
        assert!(start > two_pi && end > start);
        if integer_overflow_panics() {
            assert!(
                std::panic::catch_unwind(|| build_profile(sides, start, end, 0.0, sides)).is_err(),
                "the saturated step add must not return"
            );
        } else {
            // Without overflow checks the saturated add wraps and the
            // builder returns; assert the documented outcome instead of
            // discarding it: the call returns `None` — the wrapped step
            // walks past the `sides + 2` sample cap inside the angle
            // builder, which refuses instead of growing a ring toward
            // the side count.
            let profile = std::panic::catch_unwind(|| build_profile(sides, start, end, 0.0, sides))
                .expect("the wrapped build must return");
            assert!(
                profile.is_none(),
                "the wrapped walk must stop at the cap check"
            );
        }
        production_angles_stay_bounded();
    }

    /// F071: the 20 stored bytes are the harness's `build_profile` call:
    /// side count 12,540, profile start 5.89×10^10, profile end
    /// 7.26×10^15, hollow 1.12×10^-33 and hollow side count 14,296. The
    /// hollow arm asks `make_angles` first: the start step saturates to
    /// `i32::MAX` and the first `step += 1` overflows — the panic the
    /// finding reported.
    #[test]
    fn f071_build_profile() {
        let bytes = include_bytes!("../tests/findings/F071.bin");
        assert_eq!(bytes.len(), 20);
        let sides = i32::from(u16::from_le_bytes(bytes[0..2].try_into().unwrap()));
        let start = f32::from_le_bytes(bytes[2..6].try_into().unwrap());
        let end = f32::from_le_bytes(bytes[6..10].try_into().unwrap());
        let hollow = f32::from_le_bytes(bytes[10..14].try_into().unwrap());
        let hollow_sides = i32::from(u16::from_le_bytes(bytes[14..16].try_into().unwrap()));
        assert_eq!(sides, 12_540);
        assert_eq!(hollow_sides, 14_296);
        assert!(hollow > 0.0);
        assert!(end > start);
        if integer_overflow_panics() {
            assert!(
                std::panic::catch_unwind(|| build_profile(sides, start, end, hollow, hollow_sides))
                    .is_err(),
                "the saturated step add must not return"
            );
        } else {
            // Without overflow checks the saturated add wraps and the
            // builder returns; assert the documented outcome instead of
            // discarding it: the hollow arm's `make_angles` call returns
            // `None` — the wrapped step walks past the `sides + 2` sample
            // cap — so no profile is produced.
            let profile =
                std::panic::catch_unwind(|| build_profile(sides, start, end, hollow, hollow_sides))
                    .expect("the wrapped build must return");
            assert!(
                profile.is_none(),
                "the wrapped walk must stop at the cap check"
            );
        }
    }

    /// F067: the 12 stored bytes are the harness's `build_profile` call:
    /// side count 1,463,489,346, profile start 0.0135 and profile end
    /// 2565.08 (16,116 radians), hollow fixed at 0. The angle vector grows
    /// toward the side count before the cap check stops it: the first
    /// allocation that does not fit is 2^29 × 12 = 6,442,450,944 bytes, the
    /// size the finding reported. The production side count stays at 24 or
    /// below, so one ring stays at 25 samples.
    #[test]
    fn f067_build_profile() {
        let bytes = include_bytes!("../tests/findings/F067.bin");
        assert_eq!(bytes.len(), 12);
        let sides = i32::from_le_bytes(bytes[0..4].try_into().unwrap());
        let start = f32::from_bits(u32::from_le_bytes(bytes[4..8].try_into().unwrap()));
        let end = f32::from_bits(u32::from_le_bytes(bytes[8..12].try_into().unwrap()));
        assert_eq!(sides, 1_463_489_346);
        assert!(start.is_finite() && end > start);
        // The loop count and the reserve of the allocation. The bounded
        // observation of the original operation is
        // `f067_bounded_observation` below; the counts are the reproduction.
        assert!(u64::from(sides as u32) > u64::from(1_u32 << 29));
        assert_eq!(std::mem::size_of::<Angle>(), 12);
        assert_eq!((1usize << 29) * std::mem::size_of::<Angle>(), 6_442_450_944);
        production_angles_stay_bounded();
    }

    /// F067's bounded observation: the original `build_profile` call with
    /// the stored side count and angles, hollow fixed at 0 as the harness
    /// left it, in a child capped at 512 MiB of address space. The angle
    /// vector doubles until a request past the cap is refused; the child
    /// dies on that request and the allocator prints its size. The
    /// 6,442,450,944-byte total the decoded counts imply is the finding's
    /// report, not this observation; `docs/found/Q402.md` keeps the two
    /// apart.
    #[cfg(target_os = "linux")]
    #[test]
    fn f067_bounded_observation() {
        let bytes = include_bytes!("../tests/findings/F067.bin");
        assert_eq!(bytes.len(), 12);
        let sides = i32::from_le_bytes(bytes[0..4].try_into().unwrap());
        let start = f32::from_bits(u32::from_le_bytes(bytes[4..8].try_into().unwrap()));
        let end = f32::from_bits(u32::from_le_bytes(bytes[8..12].try_into().unwrap()));
        assert_eq!(sides, 1_463_489_346);
        assert!(start.is_finite() && end > start);
        // A host without `prlimit` cannot impose the cap; `observe` prints
        // the skip, and this test reports nothing.
        let Some(observation) = crate::bounded_observation::observe(
            512 * 1024 * 1024,
            "prim_rings::tests::f067_bounded_observation",
            || {
                let profile = build_profile(sides, start, end, 0.0, 0);
                std::hint::black_box(&profile);
            },
        ) else {
            return;
        };
        assert!(
            !observation.timed_out,
            "the budgeted child must report inside the wall-clock budget, not run past it: {observation:?}"
        );
        assert!(
            !observation.completed_inside_budget(),
            "the angle vector must not finish inside the cap: {observation:?}"
        );
        assert!(
            observation.aborted(),
            "the child must die on SIGABRT at the refused allocation: {observation:?}"
        );
        let refused = observation.refused_allocation().unwrap_or_else(|| {
            panic!("the child must die on the refused allocation: {observation:?}")
        });
        assert!(
            refused >= 32 * 1024 * 1024,
            "the angle vector must grow well past a small budget first: {refused}"
        );
        println!(
            "f067 observed: the refused angle allocation was {refused} bytes under the 512 MiB cap"
        );
    }

    /// F068: the 16 stored bytes are the harness's `make_angles` call: side
    /// count 1,591,570,300, start −8.6×10^-11 and stop 7.99×10^18. The
    /// start step truncates toward zero to 0, so the walk begins at angle 0
    /// and the angle vector grows toward the side count before the cap
    /// check stops it: the first allocation that does not fit is 2^29 × 12
    /// = 6,442,450,944 bytes, the size the finding reported.
    #[test]
    fn f068_make_angles() {
        let bytes = include_bytes!("../tests/findings/F068.bin");
        assert_eq!(bytes.len(), 16);
        let sides = i32::from_le_bytes(bytes[0..4].try_into().unwrap());
        let start = f32::from_bits(u32::from_le_bytes(bytes[4..8].try_into().unwrap()));
        let stop = f32::from_bits(u32::from_le_bytes(bytes[8..12].try_into().unwrap()));
        assert_eq!(sides, 1_591_570_300);
        assert!(start < 0.0 && stop > start);
        // The truncated start step keeps the walk inside the index space,
        // so the vector, not the add, is the finding. The bounded
        // observation of the original operation is
        // `f068_bounded_observation` below; the counts are the reproduction.
        let step_size = 2.0 * std::f64::consts::PI / f64::from(sides);
        assert_eq!((f64::from(start) / step_size) as i32, 0);
        assert!(u64::from(sides as u32) > u64::from(1_u32 << 29));
        assert_eq!(std::mem::size_of::<Angle>(), 12);
        assert_eq!((1usize << 29) * std::mem::size_of::<Angle>(), 6_442_450_944);
        production_angles_stay_bounded();
    }

    /// F068's bounded observation: the original `make_angles` call with the
    /// stored side count and angles, in a child capped at 512 MiB of address
    /// space. The angle vector doubles until a request past the cap is
    /// refused; the child dies on that request and the allocator prints its
    /// size. The 6,442,450,944-byte total the decoded counts imply is the
    /// finding's report, not this observation; `docs/found/Q402.md` keeps
    /// the two apart.
    #[cfg(target_os = "linux")]
    #[test]
    fn f068_bounded_observation() {
        let bytes = include_bytes!("../tests/findings/F068.bin");
        assert_eq!(bytes.len(), 16);
        let sides = i32::from_le_bytes(bytes[0..4].try_into().unwrap());
        let start = f32::from_bits(u32::from_le_bytes(bytes[4..8].try_into().unwrap()));
        let stop = f32::from_bits(u32::from_le_bytes(bytes[8..12].try_into().unwrap()));
        assert_eq!(sides, 1_591_570_300);
        assert!(start < 0.0 && stop > start);
        // A host without `prlimit` cannot impose the cap; `observe` prints
        // the skip, and this test reports nothing.
        let Some(observation) = crate::bounded_observation::observe(
            512 * 1024 * 1024,
            "prim_rings::tests::f068_bounded_observation",
            || {
                let angles = make_angles(sides, start, stop);
                std::hint::black_box(&angles);
            },
        ) else {
            return;
        };
        assert!(
            !observation.timed_out,
            "the budgeted child must report inside the wall-clock budget, not run past it: {observation:?}"
        );
        assert!(
            !observation.completed_inside_budget(),
            "the angle vector must not finish inside the cap: {observation:?}"
        );
        assert!(
            observation.aborted(),
            "the child must die on SIGABRT at the refused allocation: {observation:?}"
        );
        let refused = observation.refused_allocation().unwrap_or_else(|| {
            panic!("the child must die on the refused allocation: {observation:?}")
        });
        assert!(
            refused >= 32 * 1024 * 1024,
            "the angle vector must grow well past a small budget first: {refused}"
        );
        println!(
            "f068 observed: the refused angle allocation was {refused} bytes under the 512 MiB cap"
        );
    }

    /// F079: the 36 stored bytes are the harness's `make_angles` call: side
    /// count 46,274 (its two low bytes), start 1.78×10^12 and stop
    /// 5.44×10^30. The start step saturates to `i32::MAX` and the first
    /// `step += 1` overflows: the panic the finding reported.
    #[test]
    fn f079_make_angles() {
        let bytes = include_bytes!("../tests/findings/F079.bin");
        assert_eq!(bytes.len(), 36);
        let sides = i32::from(u16::from_le_bytes(bytes[0..2].try_into().unwrap()));
        let start = f32::from_le_bytes(bytes[2..6].try_into().unwrap());
        let stop = f32::from_le_bytes(bytes[6..10].try_into().unwrap());
        assert_eq!(sides, 46_274);
        assert!(start > 0.0 && stop > start);
        if integer_overflow_panics() {
            assert!(
                std::panic::catch_unwind(|| make_angles(sides, start, stop)).is_err(),
                "the saturated step add must not return"
            );
        } else {
            // Without overflow checks the saturated add wraps and the
            // builder returns; assert the documented outcome instead of
            // discarding it: the call returns `None` — the wrapped step
            // walks past the `sides + 2` sample cap inside the trig arm,
            // which refuses instead of growing the angle vector toward
            // the side count.
            let angles = std::panic::catch_unwind(|| make_angles(sides, start, stop))
                .expect("the wrapped build must return");
            assert!(
                angles.is_none(),
                "the wrapped walk must stop at the cap check"
            );
        }
        production_angles_stay_bounded();
    }

    /// F086: the 43 stored bytes are the harness's text call: side count
    /// 17, start 7.24×10^18 and stop 2.2×10^19. Side 17 takes the trig
    /// arm; the start step saturates to `i32::MAX` and the first
    /// `step += 1` overflows — the panic the finding reported, on the line
    /// the finding names.
    #[test]
    fn f086_make_angles() {
        let bytes = include_bytes!("../tests/findings/F086.bin");
        assert_eq!(bytes.len(), 43);
        let text = String::from_utf8_lossy(bytes);
        let parts: Vec<&str> = text.split_whitespace().collect();
        assert_eq!(parts.len(), 3);
        let sides: i32 = parts[0].parse().unwrap_or(0);
        let start: f32 = parts[1].parse().unwrap_or(0.0);
        let stop: f32 = parts[2].parse().unwrap_or(0.0);
        assert_eq!(sides, 17);
        assert!(stop > start);
        if integer_overflow_panics() {
            assert!(
                std::panic::catch_unwind(|| make_angles(sides, start, stop)).is_err(),
                "the saturated step add must not return"
            );
        } else {
            // Without overflow checks the saturated add wraps and the
            // builder returns; assert the documented outcome instead of
            // discarding it: the call returns `None` — the wrapped step
            // walks past the `sides + 2` sample cap inside the trig arm,
            // which refuses instead of growing the angle vector toward
            // the side count.
            let angles = std::panic::catch_unwind(|| make_angles(sides, start, stop))
                .expect("the wrapped build must return");
            assert!(
                angles.is_none(),
                "the wrapped walk must stop at the cap check"
            );
        }
        production_angles_stay_bounded();
    }
}
