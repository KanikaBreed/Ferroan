// Copyright (c) Contributors, http://opensimulator.org/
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
// The mesh asset decode is ported from Meshmerizer.cs and Mesh.cs. Cite
// those files' lines 1-26. The text is licenses/OpenSimulator-BSD-3-Clause.txt.
// `UInt16ToFloat` is ported from OpenMetaverse UtilsConversions.cs lines
// 2813-2825. That file's notice follows.

// Copyright (c) 2006-2016, openmetaverse.co
// Copyright (c) Contributors, http://opensimulator.org/
// See CONTRIBUTORS.TXT for a full list of copyright holders.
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

// Ported to Rust for Ferroan from
//   Source/OpenSim.Region.PhysicsModules.Meshing/Meshmerizer/Meshmerizer.cs
//   (lines 418-446, 506-543 and 581-617, and AddSubMesh at 252-290,
//   and the triangle store in Mesh.cs Add at 101-148)
//   KanikaBreed/OpenSim-Tranquillity @ 41f18f983bb2bfc82e033fed410d361ba57d5aa4
//   and
//   OpenMetaverse.Types/UtilsConversions.cs UInt16ToFloat
//   OpenSim-NGC/libopenmetaverse @ a3596616c1c8cf23d2cfb9c71e0b0b4dd36d7d6b.
// The decode remains available under BSD-3-Clause and forms part of Ferroan's
// GPL-3.0-or-later work.
// Ferroan changes: Copyright (c) 2026 Ferroan contributors.
// SPDX-License-Identifier: BSD-3-Clause

//! Mesh-asset decode.
//!
//! Triangle bytes come from the old physics shape, then `physics_mesh`, then
//! medium LOD, then high LOD. `physics_convex` is a separate read and is not
//! scaled. A collapsed triangle is not stored.
//!
//! An inflated block past `llsd.parsed-bytes` is refused before that buffer
//! grows. Vertices, triangles and hull points share `physics.mesh-points`
//! and are counted before those buffers grow. `None` is a refused asset.
//! An empty mesh is a decode that stored nothing.

use ferroan_diag::{Kind, LLSD_PARSED_BYTES, PHYSICS_MESH_POINTS, refuse};
use ferroan_llsd::{Llsd, MAX_PARSED_BYTES, from_binary};

const TRIANGLE_KEYS: [&str; 4] = ["physics_shape", "physics_mesh", "medium_lod", "high_lod"];

/// Vertices, triangles and hull points in one asset. One submesh addresses
/// vertices with a `u16`. `docs/LIMITS.md` lists this as `physics.mesh-points`.
pub(crate) const MESH_POINTS: usize = 65_536;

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

    /// Count points that will be stored. Past [`MESH_POINTS`] the asset is
    /// refused and `used` stays where it was.
    fn charge(&mut self, more: usize) -> Option<()> {
        let Some(next) = self.used.checked_add(more) else {
            self.refuse_overflow();
            return None;
        };
        if next > MESH_POINTS {
            self.refused = true;
            refuse(
                PHYSICS_MESH_POINTS,
                Kind::Hard,
                MESH_POINTS as u64,
                u64::try_from(next).unwrap_or(u64::MAX),
                "physics.mesh",
            );
            return None;
        }
        self.used = next;
        Some(())
    }

    fn refuse_overflow(&mut self) {
        self.refused = true;
        refuse(
            PHYSICS_MESH_POINTS,
            Kind::Hard,
            MESH_POINTS as u64,
            u64::MAX,
            "physics.mesh",
        );
    }

    /// Drop a count that was charged and then not stored. A short convex list
    /// takes Pin9's catch path and must not consume the triangle budget.
    fn refund(&mut self, more: usize) {
        self.used = self.used.saturating_sub(more);
    }
}

/// One decoded asset. Hulls and the bounding hull stay `None` when the asset
/// has none. Triangles are already scaled by the prim size.
#[derive(Clone, Debug, PartialEq)]
pub struct DecodedMesh {
    pub triangles: Vec<[[f32; 3]; 3]>,
    pub hulls: Option<Vec<Vec<[f32; 3]>>>,
    pub bounds: Option<Vec<[f32; 3]>>,
}

impl DecodedMesh {
    fn empty() -> Self {
        Self {
            triangles: Vec::new(),
            hulls: None,
            bounds: None,
        }
    }
}

/// Decode one mesh asset the way `CreateMeshFromPrimMesher` does.
///
/// `None` is a refused asset. An empty mesh is a successful decode that
/// stored nothing. The cooked body is P3.73.
pub fn decode_mesh_asset(asset: &[u8], size: [f32; 3]) -> Option<DecodedMesh> {
    if asset.is_empty() {
        return None;
    }
    let (header, header_len) = match from_binary(asset) {
        Ok(parsed) => parsed,
        Err(_) => return Some(DecodedMesh::empty()),
    };
    if !header.is_map() {
        return None;
    }
    let mut budget = PointBudget::new();
    let mut decoded = DecodedMesh::empty();
    if header.has("physics_convex") {
        match read_convex(&header, asset, header_len, &mut budget) {
            ConvexOutcome::Read(read) => {
                decoded.hulls = read.hulls;
                decoded.bounds = read.bounds;
            }
            ConvexOutcome::Skip => {}
            ConvexOutcome::Stop => return None,
        }
    }
    if budget.refused {
        return None;
    }
    let key = TRIANGLE_KEYS.into_iter().find(|key| header.has(key))?;
    let block = header.get(key);
    let offset = as_i32(block.get("offset"));
    let bytes = as_i32(block.get("size"));
    // `physOffset` is the header end plus the block offset, in unchecked
    // 32-bit addition. A negative sum returns false before the copy.
    let phys_offset = (header_len as i32).wrapping_add(offset);
    if phys_offset < 0 || bytes == 0 {
        return None;
    }
    let payload = slice_at(asset, phys_offset, bytes)?;
    let inflated = match inflate(payload) {
        Ok(bytes) => bytes,
        Err(_) => return None,
    };
    let (mesh_osd, _) = from_binary(&inflated).ok()?;
    let Llsd::Array(submeshes) = mesh_osd else {
        return Some(decoded);
    };
    let mut coords = Vec::new();
    let mut faces = Vec::new();
    for sub in &submeshes {
        if !sub.is_map() {
            continue;
        }
        add_submesh(sub, size, &mut coords, &mut faces, &mut budget)?;
    }
    decoded.triangles = stored_triangles(&coords, &faces)?;
    Some(decoded)
}

struct ConvexRead {
    hulls: Option<Vec<Vec<[f32; 3]>>>,
    bounds: Option<Vec<[f32; 3]>>,
}

enum ConvexOutcome {
    Read(ConvexRead),
    /// Pin9 catches a bad convex block and continues. Hulls stay unset.
    Skip,
    /// A limit refused the asset, or a point buffer did not fit.
    Stop,
}

enum GatherFail {
    /// The position bytes ran out. The catch leaves the hull list unset.
    Short,
    /// `physics.mesh-points`, or a reservation that did not fit.
    Abort,
}

enum InflateError {
    Bad,
    Refused,
}

fn read_convex(
    header: &Llsd,
    asset: &[u8],
    header_len: usize,
    budget: &mut PointBudget,
) -> ConvexOutcome {
    let block = header.get("physics_convex");
    let offset = as_i32(block.get("offset"));
    let bytes = as_i32(block.get("size"));
    // A failed convex copy is caught and leaves the hulls unset. A negative
    // size, a negative offset, or a short block all take that path.
    let phys_offset = (header_len as i32).wrapping_add(offset);
    if bytes <= 0 || phys_offset < 0 {
        return ConvexOutcome::Skip;
    }
    let Some(payload) = slice_at(asset, phys_offset, bytes) else {
        return ConvexOutcome::Skip;
    };
    let inflated = match inflate(payload) {
        Ok(bytes) => bytes,
        Err(InflateError::Bad) => return ConvexOutcome::Skip,
        Err(InflateError::Refused) => {
            budget.refused = true;
            return ConvexOutcome::Stop;
        }
    };
    let Ok((value, _)) = from_binary(&inflated) else {
        return ConvexOutcome::Skip;
    };
    if !value.is_map() {
        return ConvexOutcome::Read(ConvexRead {
            hulls: None,
            bounds: None,
        });
    }
    let mut min = [-0.5f32, -0.5, -0.5];
    let mut max = [0.5f32, 0.5, 0.5];
    if value.has("Min") {
        min = as_vec3(value.get("Min"));
    }
    if value.has("Max") {
        max = as_vec3(value.get("Max"));
    }
    let bounds = if value.has("BoundingVerts") {
        match quantized_points(as_bytes(value.get("BoundingVerts")), min, max, budget) {
            Ok(points) => Some(points),
            Err(GatherFail::Short) => return ConvexOutcome::Skip,
            Err(GatherFail::Abort) => return ConvexOutcome::Stop,
        }
    } else {
        None
    };
    // A short hull list throws after the bounding hull is stored. The catch
    // leaves that hull in place and the hull list unset. A point-budget
    // refusal is the asset, not that catch.
    let hulls = if value.has("HullList") {
        match hull_list(
            as_bytes(value.get("HullList")),
            as_bytes(value.get("Positions")),
            min,
            max,
            budget,
        ) {
            Ok(hulls) => Some(hulls),
            Err(GatherFail::Short) => {
                return ConvexOutcome::Read(ConvexRead {
                    hulls: None,
                    bounds,
                });
            }
            Err(GatherFail::Abort) => return ConvexOutcome::Stop,
        }
    } else {
        None
    };
    ConvexOutcome::Read(ConvexRead { hulls, bounds })
}

fn add_submesh(
    sub: &Llsd,
    size: [f32; 3],
    coords: &mut Vec<[f32; 3]>,
    faces: &mut Vec<[u16; 3]>,
    budget: &mut PointBudget,
) -> Option<()> {
    if sub.has("NoGeometry") && as_bool(sub.get("NoGeometry")) {
        return Some(());
    }
    let domain = sub.get("PositionDomain");
    let min = as_vec3(domain.get("Min"));
    let max = as_vec3(domain.get("Max"));
    let offset = coords.len() as u16;
    let positions = as_bytes(sub.get("Position"));
    let verts = positions.len() / 6;
    budget.charge(verts)?;
    coords.try_reserve_exact(verts).ok()?;
    let mut i = 0;
    while i < positions.len() {
        let point = read_point(positions, i, min, max)?;
        coords.push([point[0] * size[0], point[1] * size[1], point[2] * size[2]]);
        i += 6;
    }
    let corners = as_bytes(sub.get("TriangleList"));
    let tris = corners.len() / 6;
    // Collapsed corners still occupy a face slot, so they count here.
    budget.charge(tris)?;
    faces.try_reserve_exact(tris).ok()?;
    let mut i = 0;
    while i < corners.len() {
        let v1 = read_u16(corners, i)?.wrapping_add(offset);
        let v2 = read_u16(corners, i + 2)?.wrapping_add(offset);
        let v3 = read_u16(corners, i + 4)?.wrapping_add(offset);
        faces.push([v1, v2, v3]);
        i += 6;
    }
    Some(())
}

fn stored_triangles(coords: &[[f32; 3]], faces: &[[u16; 3]]) -> Option<Vec<[[f32; 3]; 3]>> {
    let mut triangles = Vec::new();
    // Face records were charged in `add_submesh`, including ones this drops.
    triangles.try_reserve_exact(faces.len()).ok()?;
    for face in faces {
        let v1 = *coords.get(face[0] as usize)?;
        let v2 = *coords.get(face[1] as usize)?;
        let v3 = *coords.get(face[2] as usize)?;
        if v1 == v2 || v1 == v3 || v2 == v3 {
            continue;
        }
        triangles.push([v1, v2, v3]);
    }
    Some(triangles)
}

fn hull_list(
    list: &[u8],
    positions: &[u8],
    min: [f32; 3],
    max: [f32; 3],
    budget: &mut PointBudget,
) -> Result<Vec<Vec<[f32; 3]>>, GatherFail> {
    let mut total = 0usize;
    for count in list {
        let count = if *count == 0 {
            256
        } else {
            usize::from(*count)
        };
        total = match total.checked_add(count) {
            Some(next) => next,
            None => {
                budget.refuse_overflow();
                return Err(GatherFail::Abort);
            }
        };
    }
    if budget.charge(total).is_none() {
        return Err(GatherFail::Abort);
    }
    let mut hulls = Vec::new();
    if hulls.try_reserve_exact(list.len()).is_err() {
        budget.refund(total);
        return Err(GatherFail::Abort);
    }
    let mut pos = 0usize;
    for count in list {
        let count = if *count == 0 {
            256
        } else {
            usize::from(*count)
        };
        let mut hull = Vec::new();
        if hull.try_reserve_exact(count).is_err() {
            budget.refund(total);
            return Err(GatherFail::Abort);
        }
        for _ in 0..count {
            let Some(point) = read_point(positions, pos, min, max) else {
                budget.refund(total);
                return Err(GatherFail::Short);
            };
            hull.push(point);
            pos += 6;
        }
        hulls.push(hull);
    }
    Ok(hulls)
}

fn quantized_points(
    bytes: &[u8],
    min: [f32; 3],
    max: [f32; 3],
    budget: &mut PointBudget,
) -> Result<Vec<[f32; 3]>, GatherFail> {
    let count = bytes.len() / 6;
    if budget.charge(count).is_none() {
        return Err(GatherFail::Abort);
    }
    let mut points = Vec::new();
    if points.try_reserve_exact(count).is_err() {
        budget.refund(count);
        return Err(GatherFail::Abort);
    }
    let mut i = 0;
    while i < bytes.len() {
        let Some(point) = read_point(bytes, i, min, max) else {
            budget.refund(count);
            return Err(GatherFail::Short);
        };
        points.push(point);
        i += 6;
    }
    Ok(points)
}

fn read_point(bytes: &[u8], at: usize, min: [f32; 3], max: [f32; 3]) -> Option<[f32; 3]> {
    Some([
        u16_to_float(read_u16(bytes, at)?, min[0], max[0]),
        u16_to_float(read_u16(bytes, at + 2)?, min[1], max[1]),
        u16_to_float(read_u16(bytes, at + 4)?, min[2], max[2]),
    ])
}

fn u16_to_float(val: u16, lower: f32, upper: f32) -> f32 {
    let one_over = 1.0f32 / f32::from(u16::MAX);
    let delta = (upper - lower) * one_over;
    let mut fval = f32::from(val) * delta;
    fval += lower;
    if fval.abs() < delta {
        fval = 0.0;
    }
    fval
}

fn read_u16(bytes: &[u8], at: usize) -> Option<u16> {
    let end = at.checked_add(2)?;
    let slice = bytes.get(at..end)?;
    Some(u16::from_le_bytes([slice[0], slice[1]]))
}

fn slice_at(asset: &[u8], offset: i32, size: i32) -> Option<&[u8]> {
    let offset = usize::try_from(offset).ok()?;
    let size = usize::try_from(size).ok()?;
    let end = offset.checked_add(size)?;
    asset.get(offset..end)
}

fn inflate(block: &[u8]) -> Result<Vec<u8>, InflateError> {
    if block.len() < 2 {
        return Err(InflateError::Bad);
    }
    let mut decoder = flate2::read::DeflateDecoder::new(&block[2..]);
    let mut out = Vec::new();
    let mut buf = [0u8; 8192];
    loop {
        let n = match std::io::Read::read(&mut decoder, &mut buf) {
            Ok(0) => break,
            Ok(n) => n,
            Err(_) => return Err(InflateError::Bad),
        };
        let Some(next) = out.len().checked_add(n) else {
            refuse(
                LLSD_PARSED_BYTES,
                Kind::Hard,
                MAX_PARSED_BYTES as u64,
                u64::MAX,
                "physics.mesh",
            );
            return Err(InflateError::Refused);
        };
        if next > MAX_PARSED_BYTES {
            refuse(
                LLSD_PARSED_BYTES,
                Kind::Hard,
                MAX_PARSED_BYTES as u64,
                u64::try_from(next).unwrap_or(u64::MAX),
                "physics.mesh",
            );
            return Err(InflateError::Refused);
        }
        out.extend_from_slice(&buf[..n]);
    }
    Ok(out)
}

/// `OSD.AsInteger` at the pinned OpenMetaverse. Reals use `Math.Round`
/// (nearest even). Numeric strings use `Math.Floor`. Anything else is 0.
fn as_i32(value: &Llsd) -> i32 {
    match value {
        Llsd::Integer(n) => *n,
        Llsd::Real(n) => real_as_i32(*n),
        Llsd::Boolean(flag) => i32::from(*flag),
        Llsd::String(text) => string_as_i32(text),
        _ => 0,
    }
}

fn real_as_i32(value: f64) -> i32 {
    // StructuredData.cs OSDReal.AsInteger, lines 1258-1266.
    if value.is_nan() {
        return 0;
    }
    if value > f64::from(i32::MAX) {
        return i32::MAX;
    }
    if value < f64::from(i32::MIN) {
        return i32::MIN;
    }
    value.round_ties_even() as i32
}

fn string_as_i32(text: &str) -> i32 {
    // StructuredData.cs OSDString.AsInteger, lines 1481-1487: the default
    // Double.TryParse, then Floor, else 0. The file oracle sets the invariant
    // culture, whose thousands separator is a comma (`Program.cs` 23). A
    // non-finite value is 0. Values outside Int32 take the ends; the C# cast
    // of those doubles is unspecified.
    let Some(value) = invariant_float(text) else {
        return 0;
    };
    if !value.is_finite() {
        return 0;
    }
    let floored = value.floor();
    if floored > f64::from(i32::MAX) {
        return i32::MAX;
    }
    if floored < f64::from(i32::MIN) {
        return i32::MIN;
    }
    floored as i32
}

/// Invariant `Double.TryParse`: `NumberStyles.Float | AllowThousands`.
///
/// A trailing run of U+0000 is dropped first, then leading and trailing
/// numeric whitespace. That whitespace is only tab, line feed, vertical tab,
/// form feed, carriage return and space. U+00A0 is not whitespace. A NUL
/// that still sits before a trailing space therefore fails, and a NUL after
/// whitespace is accepted. A comma is a group separator only in the integer
/// portion,
/// and only after a digit. Later groups may be empty or any width, and a
/// trailing comma is kept. A leading comma, or a comma in the fraction or
/// the exponent, fails.
fn invariant_float(text: &str) -> Option<f64> {
    let bytes = text.as_bytes();
    let mut end = bytes.len();
    while end > 0 && bytes[end - 1] == 0 {
        end -= 1;
    }
    while end > 0 && is_numeric_white(bytes[end - 1]) {
        end -= 1;
    }
    let mut start = 0;
    while start < end && is_numeric_white(bytes[start]) {
        start += 1;
    }
    if start == end {
        return None;
    }
    let trimmed = text.get(start..end)?;
    let plain = strip_invariant_groups(trimmed)?;
    plain.parse::<f64>().ok()
}

/// Whitespace accepted by `NumberStyles.AllowLeadingWhite` and
/// `AllowTrailingWhite`. U+00A0 is not in this set.
fn is_numeric_white(byte: u8) -> bool {
    matches!(byte, b'\t' | b'\n' | 0x0B | 0x0C | b'\r' | b' ')
}

fn strip_invariant_groups(text: &str) -> Option<String> {
    let bytes = text.as_bytes();
    let mut index = 0;
    let mut out = String::with_capacity(text.len());
    if bytes[0] == b'+' || bytes[0] == b'-' {
        out.push(bytes[0] as char);
        index = 1;
    }
    let mut seen_digit = false;
    while index < bytes.len() {
        let byte = bytes[index];
        if byte.is_ascii_digit() {
            seen_digit = true;
            out.push(byte as char);
            index += 1;
            continue;
        }
        if byte == b',' {
            if !seen_digit {
                return None;
            }
            index += 1;
            continue;
        }
        break;
    }
    if index < bytes.len() {
        let rest = &text[index..];
        if rest.as_bytes().contains(&b',') {
            return None;
        }
        out.push_str(rest);
    }
    if out.is_empty() || out == "+" || out == "-" {
        return None;
    }
    Some(out)
}

fn as_bool(value: &Llsd) -> bool {
    match value {
        Llsd::Boolean(flag) => *flag,
        Llsd::Integer(n) => *n != 0,
        _ => false,
    }
}

fn as_vec3(value: &Llsd) -> [f32; 3] {
    let Llsd::Array(items) = value else {
        return [0.0, 0.0, 0.0];
    };
    if items.len() != 3 {
        return [0.0, 0.0, 0.0];
    }
    [as_f32(&items[0]), as_f32(&items[1]), as_f32(&items[2])]
}

fn as_f32(value: &Llsd) -> f32 {
    match value {
        Llsd::Real(n) => *n as f32,
        Llsd::Integer(n) => *n as f32,
        _ => 0.0,
    }
}

fn as_bytes(value: &Llsd) -> &[u8] {
    match value {
        Llsd::Binary(bytes) => bytes,
        _ => &[],
    }
}

#[cfg(test)]
mod tests {
    use super::{DecodedMesh, decode_mesh_asset};

    #[test]
    fn mesh_assets_match_the_pinned_decode() {
        let root =
            std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/jolt-file");
        let manifest = std::fs::read_to_string(root.join("manifest.txt")).expect("manifest");
        assert!(manifest.contains(
            "compile OpenSim.Region.PhysicsModules.Meshing/Meshmerizer/Meshmerizer.cs\n"
        ));
        assert!(
            manifest
                .contains("compile OpenSim.Region.PhysicsModules.Meshing/Meshmerizer/Mesh.cs\n")
        );
        assert!(manifest.lines().any(|line| line == "mesh"));
        let text = std::fs::read_to_string(root.join("mesh/decode.txt")).expect("decode");
        assert!(text.contains("decode Meshmerizer.cs 418-446\n"));
        assert!(text.contains("decode Meshmerizer.cs 506-543\n"));
        assert!(text.contains("decode Meshmerizer.cs 581-617\n"));
        assert!(text.contains("holder Mesh.cs\n"));
        assert!(text.contains("triangles scaled\n"));
        assert!(text.contains("convex unscaled\n"));
        assert!(text.contains("native not_called\n"));

        let mut cases = text.split("\ncase ");
        let _header = cases.next().expect("header");
        let mut bodies = Vec::new();
        for case_body in cases {
            let (name, body) = case_body.split_once('\n').expect("case name");
            let size = parse_size(body);
            let asset = parse_asset(body);
            let expected = result_section(body);
            let got = match decode_mesh_asset(&asset, size) {
                None => "result none\n".to_string(),
                Some(decoded) => format_mesh(&decoded),
            };
            assert_eq!(got, expected, "case {name}");
            bodies.push((name.to_string(), expected));
        }
        let tri = |name: &str| {
            bodies
                .iter()
                .find(|(case, _)| case == name)
                .expect("case")
                .1
                .lines()
                .find(|line| line.starts_with("tri "))
                .expect("triangle")
                .to_string()
        };
        assert_ne!(tri("physics-shape"), tri("physics-mesh"));
        assert_ne!(tri("physics-mesh"), tri("medium-lod"));
        assert_ne!(tri("medium-lod"), tri("high-lod"));
        assert_eq!(tri("offset-string"), tri("offset-real"));
        assert_eq!(tri("offset-grouped"), tri("offset-string"));
        assert_eq!(tri("offset-irregular"), tri("offset-grouped"));
        assert_eq!(tri("offset-nul"), tri("offset-grouped"));
        assert_eq!(tri("offset-nbsp"), tri("offset-grouped"));
        assert_eq!(tri("offset-string"), tri("physics-shape"));
        assert_eq!(tri("high-lod"), tri("hull-zero"));
        assert_eq!(tri("physics-shape"), tri("bad-convex"));
        assert_eq!(tri("physics-shape"), tri("no-geometry"));
        assert_eq!(tri("physics-shape"), tri("collapsed"));
        let hull_zero = bodies
            .iter()
            .find(|(case, _)| case == "hull-zero")
            .expect("hull-zero");
        assert_eq!(
            hull_zero
                .1
                .lines()
                .filter(|line| line.starts_with("v "))
                .count(),
            256
        );
        assert!(
            bodies
                .iter()
                .any(|(case, body)| case == "convex-only" && body == "result none\n")
        );
        assert!(bodies.iter().any(|(case, body)| case == "not-array"
            && body.contains("hull\n")
            && !body.contains("tri ")));
    }

    fn parse_size(body: &str) -> [f32; 3] {
        let line = body
            .lines()
            .find_map(|line| line.strip_prefix("size "))
            .expect("size");
        let mut words = line.split(' ');
        let bits = |words: &mut std::str::Split<'_, char>| {
            f32::from_bits(u32::from_str_radix(words.next().expect("bits"), 16).expect("float"))
        };
        [bits(&mut words), bits(&mut words), bits(&mut words)]
    }

    fn parse_asset(body: &str) -> Vec<u8> {
        let line = body
            .lines()
            .find(|line| line.starts_with("asset"))
            .expect("asset");
        let Some(hex) = line.strip_prefix("asset ") else {
            return Vec::new();
        };
        let mut bytes = Vec::with_capacity(hex.len() / 2);
        let digits = hex.as_bytes();
        let mut i = 0;
        while i + 1 < digits.len() {
            let pair = std::str::from_utf8(&digits[i..i + 2]).expect("hex");
            bytes.push(u8::from_str_radix(pair, 16).expect("byte"));
            i += 2;
        }
        bytes
    }

    fn result_section(body: &str) -> String {
        let mut out = String::new();
        let mut started = false;
        for line in body.lines() {
            if line.starts_with("result ") {
                started = true;
            }
            if started && !line.is_empty() {
                out.push_str(line);
                out.push('\n');
            }
        }
        out
    }

    fn format_mesh(decoded: &DecodedMesh) -> String {
        let mut text = String::from("result mesh\n");
        for triangle in &decoded.triangles {
            text.push_str("tri");
            for point in triangle {
                write_point_inline(&mut text, point);
            }
            text.push('\n');
        }
        if let Some(hulls) = &decoded.hulls {
            for hull in hulls {
                text.push_str("hull\n");
                for point in hull {
                    text.push_str("v ");
                    text.push_str(&format!(
                        "{:08X} {:08X} {:08X}\n",
                        point[0].to_bits(),
                        point[1].to_bits(),
                        point[2].to_bits()
                    ));
                }
            }
        }
        if let Some(bounds) = &decoded.bounds {
            text.push_str("bounds\n");
            for point in bounds {
                text.push_str("v ");
                text.push_str(&format!(
                    "{:08X} {:08X} {:08X}\n",
                    point[0].to_bits(),
                    point[1].to_bits(),
                    point[2].to_bits()
                ));
            }
        }
        text
    }

    fn write_point_inline(text: &mut String, point: &[f32; 3]) {
        for value in point {
            text.push(' ');
            text.push_str(&format!("{:08X}", value.to_bits()));
        }
    }

    #[test]
    fn real_offsets_round_ties_even_and_strings_floor() {
        use ferroan_llsd::Llsd;
        assert_eq!(super::as_i32(&Llsd::Real(11.5)), 12);
        assert_eq!(super::as_i32(&Llsd::Real(12.5)), 12);
        assert_eq!(super::as_i32(&Llsd::Real(-11.5)), -12);
        assert_eq!(super::as_i32(&Llsd::Real(f64::NAN)), 0);
        assert_eq!(super::as_i32(&Llsd::Real(f64::INFINITY)), i32::MAX);
        assert_eq!(super::as_i32(&Llsd::String("12".to_string())), 12);
        assert_eq!(super::as_i32(&Llsd::String("-1.2".to_string())), -2);
        assert_eq!(super::as_i32(&Llsd::String(" 1,024 ".to_string())), 1024);
        assert_eq!(super::as_i32(&Llsd::String("\t1,024\n".to_string())), 1024);
        assert_eq!(super::as_i32(&Llsd::String("\u{00A0}1,024".to_string())), 0);
        assert_eq!(super::as_i32(&Llsd::String("1,024\u{00A0}".to_string())), 0);
        assert_eq!(super::as_i32(&Llsd::String("1,024\0".to_string())), 1024);
        assert_eq!(super::as_i32(&Llsd::String("1,024 \0".to_string())), 1024);
        assert_eq!(super::as_i32(&Llsd::String("1,024\0 ".to_string())), 0);
        assert_eq!(super::as_i32(&Llsd::String("\x001,024".to_string())), 0);
        assert_eq!(super::as_i32(&Llsd::String("1,024.9".to_string())), 1024);
        assert_eq!(super::as_i32(&Llsd::String("+1,024".to_string())), 1024);
        assert_eq!(super::as_i32(&Llsd::String("-1,024.2".to_string())), -1025);
        assert_eq!(super::as_i32(&Llsd::String("10,24".to_string())), 1024);
        assert_eq!(super::as_i32(&Llsd::String("1,02,4".to_string())), 1024);
        assert_eq!(super::as_i32(&Llsd::String("1,,024".to_string())), 1024);
        assert_eq!(super::as_i32(&Llsd::String("1024,".to_string())), 1024);
        assert_eq!(super::as_i32(&Llsd::String(",1024".to_string())), 0);
        assert_eq!(super::as_i32(&Llsd::String("1.0,24".to_string())), 0);
        assert_eq!(super::as_i32(&Llsd::String("1,024e0".to_string())), 1024);
        assert_eq!(super::as_i32(&Llsd::String("nope".to_string())), 0);
        assert_eq!(super::as_i32(&Llsd::Integer(7)), 7);
        assert_eq!(super::as_i32(&Llsd::Boolean(true)), 1);
    }

    #[test]
    fn a_position_list_past_the_point_budget_is_refused() {
        let _guard = limits_lock();
        let before = limit_hits("physics.mesh-points");
        let bytes = limit_hits("llsd.parsed-bytes");
        let accepted = decode_mesh_asset(&positions_asset(65_536), [1.0, 1.0, 1.0]);
        assert!(accepted.is_some());
        assert!(accepted.expect("mesh").triangles.is_empty());
        assert_eq!(limit_hits("physics.mesh-points"), before);
        assert!(decode_mesh_asset(&positions_asset(65_537), [1.0, 1.0, 1.0]).is_none());
        assert_eq!(limit_hits("physics.mesh-points"), before + 1);
        assert_eq!(limit_hits("llsd.parsed-bytes"), bytes);
    }

    #[test]
    fn a_short_hull_list_does_not_consume_the_point_budget() {
        let _guard = limits_lock();
        let before = limit_hits("physics.mesh-points");
        let decoded = decode_mesh_asset(&short_hull_asset(), [1.0, 1.0, 1.0]).expect("triangle");
        assert_eq!(decoded.triangles.len(), 1);
        assert!(decoded.hulls.is_none());
        assert_eq!(limit_hits("physics.mesh-points"), before);
    }

    #[test]
    fn an_inflate_past_the_parsed_byte_cap_is_refused() {
        let _guard = limits_lock();
        let before = limit_hits("llsd.parsed-bytes");
        let points = limit_hits("physics.mesh-points");
        let payload = zlib_zeros(super::MAX_PARSED_BYTES + 1);
        let asset = blocks_asset(&[("physics_shape", payload)]);
        assert!(decode_mesh_asset(&asset, [1.0, 1.0, 1.0]).is_none());
        assert_eq!(limit_hits("llsd.parsed-bytes"), before + 1);
        assert_eq!(limit_hits("physics.mesh-points"), points);
    }

    fn positions_asset(points: usize) -> Vec<u8> {
        use ferroan_llsd::Llsd;
        let mut sub = Llsd::new_map();
        let mut domain = Llsd::new_map();
        domain.insert("Min", reals([0.0, 0.0, 0.0]));
        domain.insert("Max", reals([1.0, 1.0, 1.0]));
        sub.insert("PositionDomain", domain);
        sub.insert("Position", Llsd::Binary(vec![0u8; points * 6]));
        sub.insert("TriangleList", Llsd::Binary(Vec::new()));
        let raw = ferroan_llsd::to_binary(&Llsd::Array(vec![sub]));
        blocks_asset(&[("physics_shape", zlib_wrap(&raw))])
    }

    fn short_hull_asset() -> Vec<u8> {
        use ferroan_llsd::Llsd;
        let mut sub = Llsd::new_map();
        let mut domain = Llsd::new_map();
        domain.insert("Min", reals([0.0, 0.0, 0.0]));
        domain.insert("Max", reals([1.0, 1.0, 1.0]));
        sub.insert("PositionDomain", domain);
        // Three distinct points and one triangle. A zero hull byte means 256.
        let mut positions = Vec::new();
        positions.extend_from_slice(&0u16.to_le_bytes());
        positions.extend_from_slice(&0u16.to_le_bytes());
        positions.extend_from_slice(&0u16.to_le_bytes());
        positions.extend_from_slice(&u16::MAX.to_le_bytes());
        positions.extend_from_slice(&0u16.to_le_bytes());
        positions.extend_from_slice(&0u16.to_le_bytes());
        positions.extend_from_slice(&0u16.to_le_bytes());
        positions.extend_from_slice(&u16::MAX.to_le_bytes());
        positions.extend_from_slice(&0u16.to_le_bytes());
        sub.insert("Position", Llsd::Binary(positions));
        sub.insert("TriangleList", Llsd::Binary(vec![0, 0, 1, 0, 2, 0]));
        let shape = zlib_wrap(&ferroan_llsd::to_binary(&Llsd::Array(vec![sub])));
        let mut convex = Llsd::new_map();
        convex.insert("HullList", Llsd::Binary(vec![0u8; 256]));
        convex.insert("Positions", Llsd::Binary(Vec::new()));
        let hulls = zlib_wrap(&ferroan_llsd::to_binary(&convex));
        blocks_asset(&[("physics_shape", shape), ("physics_convex", hulls)])
    }

    fn reals(values: [f64; 3]) -> ferroan_llsd::Llsd {
        ferroan_llsd::Llsd::Array(values.into_iter().map(ferroan_llsd::Llsd::Real).collect())
    }

    fn blocks_asset(parts: &[(&str, Vec<u8>)]) -> Vec<u8> {
        use ferroan_llsd::Llsd;
        let mut header = Llsd::new_map();
        let mut cursor = 0i32;
        let mut body = Vec::new();
        for (key, payload) in parts {
            let mut block = Llsd::new_map();
            block.insert("offset", cursor);
            block.insert("size", i32::try_from(payload.len()).expect("size"));
            header.insert(*key, block);
            cursor = cursor
                .checked_add(i32::try_from(payload.len()).expect("cursor"))
                .expect("cursor");
            body.extend_from_slice(payload);
        }
        let mut all = ferroan_llsd::to_binary(&header);
        all.extend_from_slice(&body);
        all
    }

    fn zlib_wrap(raw: &[u8]) -> Vec<u8> {
        use std::io::Write;
        let mut enc = flate2::write::DeflateEncoder::new(Vec::new(), flate2::Compression::fast());
        enc.write_all(raw).expect("deflate");
        let deflated = enc.finish().expect("deflate");
        let mut out = Vec::with_capacity(deflated.len() + 2);
        out.extend_from_slice(&[0x78, 0x9C]);
        out.extend_from_slice(&deflated);
        out
    }

    fn zlib_zeros(len: usize) -> Vec<u8> {
        use std::io::Write;
        let mut enc = flate2::write::DeflateEncoder::new(Vec::new(), flate2::Compression::fast());
        let chunk = [0u8; 8192];
        let mut left = len;
        while left > 0 {
            let n = left.min(chunk.len());
            enc.write_all(&chunk[..n]).expect("deflate");
            left -= n;
        }
        let deflated = enc.finish().expect("deflate");
        let mut out = Vec::with_capacity(deflated.len() + 2);
        out.extend_from_slice(&[0x78, 0x9C]);
        out.extend_from_slice(&deflated);
        out
    }

    fn limit_hits(id: &str) -> u64 {
        let needle = format!("ferroan_limit_hits_total{{limit=\"{id}\",action=\"refuse\"}} ");
        ferroan_diag::metrics()
            .lines()
            .find_map(|line| line.strip_prefix(&needle)?.parse().ok())
            .unwrap_or(0)
    }

    // The shape cooks refuse `physics.mesh-points` as well (Q391), so this
    // count is shared beyond this module's tests: take the crate-wide
    // limit-test lock instead of a module-local one.
    fn limits_lock() -> std::sync::MutexGuard<'static, ()> {
        crate::terrain::test_refusal_lock()
    }
}
