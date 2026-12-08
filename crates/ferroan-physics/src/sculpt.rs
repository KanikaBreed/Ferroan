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
//   Source/OpenSim.Region.PhysicsModules.Meshing/Meshmerizer/SculptMap.cs
//   (constructor 46-129, ToRows 131-161)
//   Source/OpenSim.Region.PhysicsModules.Meshing/Meshmerizer/SculptMesh.cs
//   (_SculptMesh 275-440, Scale 580-588)
//   Source/OpenSim.Region.PhysicsModules.Meshing/Meshmerizer/Meshmerizer.cs
//   (empty sculpt data 669-674, type and mirror and invert 709-733)
//   and the missing-image box
//   Source/OpenSim.Region.PhysicsModules.Jolt/JoltScene.cs
//   (null mesh 1608-1613, box half extents 1223 and 1271-1275)
//   KanikaBreed/OpenSim-Tranquillity @ 41f18f983bb2bfc82e033fed410d361ba57d5aa4
// The mesher remains available under BSD-3-Clause. The Jolt scene file remains
// available under MPL-2.0. Both form part of Ferroan's GPL-3.0-or-later work.
// Ferroan changes: Copyright (c) 2026 Ferroan contributors.
// SPDX-License-Identifier: BSD-3-Clause

//! Sampled sculpt vertices. JPEG 2000 stays on P3.10b. Nothing is cooked.

use ferroan_diag::{Kind, PHYSICS_PRIM_POINTS, refuse};

/// `JoltScene.MeshLod`.
pub const SCULPT_LOD: i32 = 32;

/// Output vertices and triangles share `physics.prim-points`.
const PRIM_POINTS: usize = 65_536;

/// Source pixels, counted before the scaled copy. A 64×64 map does not scale.
/// A 128×128 map does. Larger maps are refused before that copy grows.
const SCULPT_PIXELS: usize = 512 * 512;

const MIRROR_BIT: u8 = 128;
const INVERT_BIT: u8 = 64;

/// Low three bits of the sculpt type byte, after `Meshmerizer`'s switch.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SculptKind {
    Sphere = 1,
    Torus = 2,
    Plane = 3,
    Cylinder = 4,
}

/// One decoded sculpt image. `rgb` is `width * height * 3`, row major, no alpha.
#[derive(Clone, Debug)]
pub struct SculptImage {
    pub width: u32,
    pub height: u32,
    pub rgb: Vec<u8>,
}

/// Physics sculpt: viewer mode is off, so there are no normals or UVs.
#[derive(Clone, Debug, PartialEq)]
pub struct SculptMesh {
    pub coords: Vec<[f32; 3]>,
    pub faces: Vec<[u32; 3]>,
}

/// `CookPrimShape` half extents when the sculpt image is missing.
#[must_use]
pub fn missing_sculpt_box(size: [f32; 3]) -> [f32; 3] {
    [size[0] * 0.5, size[1] * 0.5, size[2] * 0.5]
}

/// Map the type byte the way `Meshmerizer` does, then build the mesh.
pub fn sculpt_from_type_byte(
    image: &SculptImage,
    sculpt_type: u8,
    lod: i32,
    size: [f32; 3],
) -> Option<SculptMesh> {
    let kind = match sculpt_type & 0x07 {
        1 => SculptKind::Sphere,
        2 => SculptKind::Torus,
        4 => SculptKind::Cylinder,
        _ => SculptKind::Plane,
    };
    sculpt_mesh(
        image,
        kind,
        lod,
        sculpt_type & MIRROR_BIT != 0,
        sculpt_type & INVERT_BIT != 0,
        size,
    )
}

/// `SculptMap` plus `SculptMesh` at `viewerMode` false, then `Scale`.
pub fn sculpt_mesh(
    image: &SculptImage,
    kind: SculptKind,
    lod: i32,
    mirror: bool,
    invert: bool,
    size: [f32; 3],
) -> Option<SculptMesh> {
    let rows = sample_rows(image, lod, mirror)?;
    build_mesh(rows, kind, mirror, invert, size)
}

fn sample_rows(image: &SculptImage, lod: i32, mirror: bool) -> Option<Vec<Vec<[f32; 3]>>> {
    if lod < 1 || image.width == 0 || image.height == 0 {
        return None;
    }
    let src_w = image.width;
    let src_h = image.height;
    let src_pixels = (src_w as usize).checked_mul(src_h as usize)?;
    if image.rgb.len() != src_pixels.checked_mul(3)? {
        return None;
    }
    if src_pixels > SCULPT_PIXELS {
        refuse(
            PHYSICS_PRIM_POINTS,
            Kind::Hard,
            SCULPT_PIXELS as u64,
            src_pixels as u64,
            "physics.sculpt",
        );
        return None;
    }
    let lod_u = lod as u32;
    let num = lod_u.checked_mul(lod_u)?;
    let small = src_pixels <= num as usize;
    let mut width = src_w;
    let mut height = src_h;
    let mut needs_scaling = false;
    let cap = num.checked_mul(4)?;
    loop {
        let area = width.checked_mul(height)?;
        if area <= cap {
            break;
        }
        width >>= 1;
        height >>= 1;
        needs_scaling = true;
        if width == 0 || height == 0 {
            return None;
        }
    }
    let scaled_w = width;
    let scaled_h = height;
    if width.checked_mul(height)? > num {
        width >>= 1;
        height >>= 1;
        if width == 0 || height == 0 {
            return None;
        }
    }
    let bitmap = if needs_scaling {
        nearest(&image.rgb, src_w, src_h, scaled_w, scaled_h)?
    } else {
        image.rgb.clone()
    };
    let bitmap_w = if needs_scaling { scaled_w } else { src_w };
    let bitmap_h = if needs_scaling { scaled_h } else { src_h };
    let samples_x = width + 1;
    let samples_y = height + 1;
    let mut red = Vec::new();
    let mut green = Vec::new();
    let mut blue = Vec::new();
    let count = (samples_x as usize).checked_mul(samples_y as usize)?;
    red.try_reserve(count).ok()?;
    green.try_reserve(count).ok()?;
    blue.try_reserve(count).ok()?;
    for y in 0..samples_y {
        for x in 0..samples_x {
            let (px, py) = if small {
                (
                    if x < width { x } else { x - 1 },
                    if y < height { y } else { y - 1 },
                )
            } else {
                (
                    if x < width { x * 2 } else { x * 2 - 1 },
                    if y < height { y * 2 } else { y * 2 - 1 },
                )
            };
            if px >= bitmap_w || py >= bitmap_h {
                return None;
            }
            let index = (py as usize * bitmap_w as usize + px as usize) * 3;
            red.push(bitmap[index]);
            green.push(bitmap[index + 1]);
            blue.push(bitmap[index + 2]);
        }
    }
    let pix_scale = 1.0_f32 / 255.0;
    let mut rows = Vec::with_capacity(samples_y as usize);
    let mut ndx = 0;
    for _row in 0..samples_y {
        let mut row = Vec::with_capacity(samples_x as usize);
        for _col in 0..samples_x {
            let x = f32::from(red[ndx]) * pix_scale - 0.5;
            let y = f32::from(green[ndx]) * pix_scale - 0.5;
            let z = f32::from(blue[ndx]) * pix_scale - 0.5;
            let x = if mirror { -x } else { x };
            row.push([x, y, z]);
            ndx += 1;
        }
        rows.push(row);
    }
    Some(rows)
}

/// `SKSamplingOptions.Default` at SkiaSharp 4.153.1 is nearest, no mipmap.
///
/// Pin9 draws the source into the scaled rectangle (`SculptMap.cs` 72–76).
/// Skia samples a destination pixel at its centre and floors that source
/// coordinate. An exact integer is the boundary between two pixels, and
/// nearest selects the pixel to the left (`roundDownAtInteger`).
///
/// The caller [`sample_rows`] checks `src.len()` against `src_w * src_h * 3`
/// before it calls, and halves the source until the destination fits, so the
/// destination never passes the source and every index below stays inside
/// `src`. A direct caller breaks both: finding F078 passed a 1024-byte slice
/// with a 64×64 claim and panicked on the first row past the slice; finding
/// F087 passed a destination height of 8,388,672 and its 536,875,008-iteration
/// copy ran past 20 s. Neither is reachable: `sample_rows` is the only caller
/// and no packet, asset or script path reaches `sculpt_mesh` yet.
fn nearest(src: &[u8], src_w: u32, src_h: u32, dst_w: u32, dst_h: u32) -> Option<Vec<u8>> {
    let claimed = (src_w as usize)
        .checked_mul(src_h as usize)
        .and_then(|pixels| pixels.checked_mul(3));
    debug_assert_eq!(Some(src.len()), claimed);
    debug_assert!(dst_w <= src_w && dst_h <= src_h);
    if dst_w == 0 || dst_h == 0 {
        return None;
    }
    let mut out = Vec::new();
    let count = (dst_w as usize)
        .checked_mul(dst_h as usize)?
        .checked_mul(3)?;
    out.try_reserve(count).ok()?;
    for y in 0..dst_h {
        for x in 0..dst_w {
            let sx = nearest_index(x, src_w, dst_w)?;
            let sy = nearest_index(y, src_h, dst_h)?;
            let index = (sy as usize * src_w as usize + sx as usize) * 3;
            out.extend_from_slice(&src[index..index + 3]);
        }
    }
    Some(out)
}

/// Source pixel for one axis of a nearest `DrawBitmap` into a smaller rectangle.
fn nearest_index(dst: u32, src_len: u32, dst_len: u32) -> Option<u32> {
    if dst_len == 0 || src_len == 0 || dst >= dst_len {
        return None;
    }
    // Widths stay inside the pixel cap (at most 512*512), under 2^24, so the
    // `u32` to `f32` cast is exact. `f32::from` does not accept `u32`.
    // Skia stores the forward scale `dst / src` and samples
    // `(dst + 0.5) / forward` (`SculptMap.cs` 72–76). Dividing by the
    // destination first is a different rounding: 326→81 column 40 is an
    // exact 163 and would step left, while the forward scale stays just
    // above 163.
    let forward = (dst_len as f32) / (src_len as f32);
    let mapped = (dst as f32 + 0.5) * (1.0 / forward);
    if !mapped.is_finite() {
        return None;
    }
    // Exact integers are the shared edge. Skia steps to the pixel on the left.
    let index = if mapped > 0.0 && mapped == mapped.floor() {
        mapped - 1.0
    } else {
        mapped.floor()
    };
    if index < 0.0 || index >= src_len as f32 {
        return None;
    }
    u32::try_from(index as u64).ok()
}

fn build_mesh(
    mut rows: Vec<Vec<[f32; 3]>>,
    kind: SculptKind,
    mirror: bool,
    mut invert: bool,
    size: [f32; 3],
) -> Option<SculptMesh> {
    if rows.is_empty() || rows[0].is_empty() {
        return None;
    }
    if mirror {
        invert = !invert;
    }
    if kind != SculptKind::Plane {
        if rows.len().is_multiple_of(2) {
            for row in &mut rows {
                let first = *row.first()?;
                row.push(first);
            }
        } else {
            for row in &mut rows {
                let last = *row.last()?;
                *row.first_mut()? = last;
            }
        }
    }
    let width = rows[0].len();
    let top = *rows.first()?.get(width / 2)?;
    let bottom = *rows.last()?.get(width / 2)?;
    if kind == SculptKind::Sphere {
        if rows.len().is_multiple_of(2) {
            let count = rows[0].len();
            rows.insert(0, vec![top; count]);
            rows.push(vec![bottom; count]);
        } else {
            let count = rows[0].len();
            let last = rows.len() - 1;
            for i in 0..count {
                rows[0][i] = top;
                rows[last][i] = bottom;
            }
        }
    }
    if kind == SculptKind::Torus {
        let first = rows.first()?.clone();
        rows.push(first);
    }
    let coords_down = rows.len();
    let coords_across = rows[0].len();
    if coords_down < 2 || coords_across < 2 {
        return None;
    }
    let coord_count = coords_down.checked_mul(coords_across)?;
    let face_count = (coords_down - 1)
        .checked_mul(coords_across - 1)?
        .checked_mul(2)?;
    let total = coord_count.checked_add(face_count)?;
    if total > PRIM_POINTS {
        refuse(
            PHYSICS_PRIM_POINTS,
            Kind::Hard,
            PRIM_POINTS as u64,
            u64::try_from(total).unwrap_or(u64::MAX),
            "physics.sculpt",
        );
        return None;
    }
    let mut coords = Vec::with_capacity(coord_count);
    let mut faces = Vec::with_capacity(face_count);
    for (image_y, row) in rows.iter().enumerate() {
        for (image_x, point) in row.iter().enumerate() {
            let p4 = image_y * coords_across + image_x;
            coords.push(*point);
            if image_y > 0 && image_x > 0 {
                let p3 = p4 - 1;
                let p2 = p4 - coords_across;
                let p1 = p3 - coords_across;
                if invert {
                    faces.push([p1 as u32, p4 as u32, p3 as u32]);
                    faces.push([p1 as u32, p2 as u32, p4 as u32]);
                } else {
                    faces.push([p1 as u32, p3 as u32, p4 as u32]);
                    faces.push([p1 as u32, p4 as u32, p2 as u32]);
                }
            }
        }
    }
    for coord in &mut coords {
        coord[0] *= size[0];
        coord[1] *= size[1];
        coord[2] *= size[2];
    }
    Some(SculptMesh { coords, faces })
}

#[cfg(test)]
mod tests {
    use super::{
        SCULPT_LOD, SculptImage, SculptKind, missing_sculpt_box, nearest, nearest_index,
        sculpt_from_type_byte, sculpt_mesh,
    };

    fn image(width: u32, height: u32) -> SculptImage {
        let mut rgb = Vec::new();
        for y in 0..height {
            for x in 0..width {
                rgb.push(((x.wrapping_mul(17) + y.wrapping_mul(3)) & 255) as u8);
                rgb.push(((y.wrapping_mul(13) + 40) & 255) as u8);
                rgb.push(((x.wrapping_mul(5) + y.wrapping_mul(7) + 9) & 255) as u8);
            }
        }
        SculptImage { width, height, rgb }
    }

    #[test]
    fn nearest_scale_follows_the_forward_ratio() {
        // Pin9 draws 326×148 into 81×37 and 934×48 into 233×12 at LOD 32.
        // Column 40 of 326→81 is source 163. Column 116 of 934→233 is 467.
        // The first destination pixel is source 2, not 0: its centre is half a
        // pixel into a scale of 81/326.
        assert_eq!(nearest_index(40, 326, 81), Some(163));
        assert_eq!(nearest_index(116, 934, 233), Some(467));
        assert_eq!(nearest_index(0, 326, 81), Some(2));
    }

    #[test]
    fn a_source_past_the_pixel_cap_is_refused() {
        let image = SculptImage {
            width: 513,
            height: 513,
            rgb: vec![0; 513 * 513 * 3],
        };
        assert!(
            sculpt_mesh(&image, SculptKind::Plane, 32, false, false, [1.0, 1.0, 1.0]).is_none()
        );
    }

    #[test]
    fn a_missing_image_is_the_half_extent_box() {
        let half = missing_sculpt_box([2.0, 3.0, 4.0]);
        assert_eq!(half[0].to_bits(), 0x3F800000);
        assert_eq!(half[1].to_bits(), 0x3FC00000);
        assert_eq!(half[2].to_bits(), 0x40000000);
    }

    #[test]
    fn sculpt_vertices_match_the_pinned_maps() {
        let path = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../fixtures/jolt-file/sculpt/vertices.txt");
        let text = std::fs::read_to_string(&path).expect("sculpt fixture");
        assert!(text.contains("filter nearest\n"));
        assert!(text.contains("mipmap none\n"));
        assert!(text.contains("cubic false\n"));
        let mut cases = text.split("case ").skip(1);
        let mut seen = 0;
        for case in &mut cases {
            seen += 1;
            let mut lines = case.lines();
            let name = lines.next().expect("name");
            if name == "missing" {
                assert_eq!(lines.next(), Some("mesh null"));
                assert_eq!(lines.next(), Some("kind bbox(fallback)"));
                let half = lines.next().expect("half");
                let words: Vec<&str> = half.split_whitespace().collect();
                assert_eq!(words[0], "half");
                let got = missing_sculpt_box([2.0, 3.0, 4.0]);
                assert_eq!(format!("{:08X}", got[0].to_bits()), words[1]);
                assert_eq!(format!("{:08X}", got[1].to_bits()), words[2]);
                assert_eq!(format!("{:08X}", got[2].to_bits()), words[3]);
                continue;
            }
            let width = value(lines.next().expect("width"), "width");
            let height = value(lines.next().expect("height"), "height");
            let kind = match lines.next().expect("kind") {
                "kind plane" => SculptKind::Plane,
                "kind sphere" => SculptKind::Sphere,
                "kind torus" => SculptKind::Torus,
                "kind cylinder" => SculptKind::Cylinder,
                other => panic!("kind {other}"),
            };
            let mirror = lines.next() == Some("mirror true");
            let invert = lines.next() == Some("invert true");
            let vertex_count = value(lines.next().expect("verts"), "vertex_count");
            let face_count = value(lines.next().expect("faces"), "face_count");
            let first = bits3(lines.next().expect("first"), "first");
            let edge_line = lines.next().expect("edge");
            let mut edge_words = edge_line.split_whitespace();
            assert_eq!(edge_words.next(), Some("edge"));
            let edge_index: usize = edge_words
                .next()
                .expect("index")
                .parse()
                .expect("edge index");
            let edge = [
                u32::from_str_radix(edge_words.next().expect("x"), 16).expect("x"),
                u32::from_str_radix(edge_words.next().expect("y"), 16).expect("y"),
                u32::from_str_radix(edge_words.next().expect("z"), 16).expect("z"),
            ];
            let edge_prev = bits3(lines.next().expect("edge_prev"), "edge_prev");
            let face = lines.next().expect("face");
            let face_words: Vec<&str> = face.split_whitespace().collect();
            assert_eq!(face_words[0], "face");
            let want_face = [
                face_words[1].parse::<u32>().expect("v1"),
                face_words[2].parse::<u32>().expect("v2"),
                face_words[3].parse::<u32>().expect("v3"),
            ];
            let digest = lines
                .next()
                .expect("digest")
                .strip_prefix("digest ")
                .expect("digest");
            let mesh = sculpt_from_type_byte(
                &image(width, height),
                type_byte(kind, mirror, invert),
                SCULPT_LOD,
                [2.0, 3.0, 4.0],
            )
            .expect(name);
            assert_eq!(mesh.coords.len(), vertex_count as usize, "{name}");
            assert_eq!(mesh.faces.len(), face_count as usize, "{name}");
            assert_eq!(mesh.coords[0].map(f32::to_bits), first, "{name}");
            assert_eq!(
                mesh.coords[edge_index].map(f32::to_bits),
                edge,
                "{name} edge"
            );
            assert_eq!(
                mesh.coords[edge_index - 1].map(f32::to_bits),
                edge_prev,
                "{name} edge_prev"
            );
            assert_eq!(mesh.faces[0], want_face, "{name}");
            assert_eq!(digest_mesh(&mesh), digest, "{name}");
        }
        assert_eq!(seen, 11);
    }

    fn type_byte(kind: SculptKind, mirror: bool, invert: bool) -> u8 {
        let mut byte = kind as u8;
        if mirror {
            byte |= super::MIRROR_BIT;
        }
        if invert {
            byte |= super::INVERT_BIT;
        }
        byte
    }

    fn value(line: &str, key: &str) -> u32 {
        line.strip_prefix(key)
            .expect(key)
            .trim()
            .parse()
            .expect(key)
    }

    fn bits3(line: &str, key: &str) -> [u32; 3] {
        let rest = line.strip_prefix(key).expect(key);
        let mut words = rest.split_whitespace();
        [
            u32::from_str_radix(words.next().expect("x"), 16).expect("x"),
            u32::from_str_radix(words.next().expect("y"), 16).expect("y"),
            u32::from_str_radix(words.next().expect("z"), 16).expect("z"),
        ]
    }

    fn digest_mesh(mesh: &super::SculptMesh) -> String {
        use sha2::{Digest, Sha256};
        let mut hasher = Sha256::new();
        for coord in &mesh.coords {
            for value in coord {
                hasher.update(value.to_le_bytes());
            }
        }
        for face in &mesh.faces {
            for index in face {
                hasher.update(index.to_le_bytes());
            }
        }
        format!("{:X}", hasher.finalize())
    }

    /// F078: 1024 stored zero bytes. The harness called the private
    /// `nearest` with them as the source and a 64×64 claim: the slice needs
    /// 64·64·3 = 12,288 bytes, and the first read past it is row 3 at index
    /// 1152, the panic the finding reported. In a debug build the length
    /// `debug_assert` fires first; in release the slice panic stays for a
    /// caller that skips the check. `sample_rows` checks the length before
    /// it calls, and no asset path reaches `sculpt_mesh` yet.
    #[test]
    fn f078_nearest() {
        let bytes = include_bytes!("../tests/findings/F078.bin");
        assert_eq!(bytes.len(), 1024);
        assert!(bytes.iter().all(|byte| *byte == 0));
        assert!(
            std::panic::catch_unwind(|| nearest(bytes, 64, 64, 32, 32)).is_err(),
            "the inconsistent call must not return"
        );
        // The production path refuses the same image before sampling: the
        // stored bytes are not `width * height * 3`.
        let image = SculptImage {
            width: 64,
            height: 64,
            rgb: bytes.to_vec(),
        };
        assert!(
            sculpt_mesh(
                &image,
                SculptKind::Plane,
                SCULPT_LOD,
                false,
                false,
                [1.0, 1.0, 1.0]
            )
            .is_none()
        );
        // The full 12,288-byte image samples: at LOD 32 the 64×64 source
        // halves to a 32×32 destination, never past the source.
        let full = SculptImage {
            width: 64,
            height: 64,
            rgb: vec![0; 64 * 64 * 3],
        };
        let scaled = nearest(&full.rgb, 64, 64, 32, 32).expect("scaled");
        assert_eq!(scaled.len(), 32 * 32 * 3);
        let mesh = sculpt_mesh(
            &full,
            SculptKind::Plane,
            SCULPT_LOD,
            false,
            false,
            [1.0, 1.0, 1.0],
        )
        .expect("mesh");
        assert_eq!(mesh.coords.len(), 33 * 33);
    }

    /// F087: 2062 stored bytes. The harness read the source (22×20) and the
    /// destination (64×8,388,672) from the tail and called the private
    /// `nearest`: 536,875,008 pixel pairs and a 1,610,625,024-byte reserve,
    /// the copy that ran past 20 s. `sample_rows` halves the source until
    /// the destination fits, so the destination never passes the source and
    /// the source stays inside `physics.prim-points`' sculpt pixel cap
    /// (262,144). No asset path reaches `sculpt_mesh` yet.
    #[test]
    fn f087_nearest() {
        let bytes = include_bytes!("../tests/findings/F087.bin");
        assert_eq!(bytes.len(), 2062);
        let n = bytes.len();
        let word = |at: usize| u32::from_le_bytes(bytes[at..at + 4].try_into().unwrap());
        let src_w = word(n - 16);
        let src_h = word(n - 12);
        let dst_w = word(n - 8);
        let dst_h = word(n - 4);
        assert_eq!((src_w, src_h), (22, 20));
        assert_eq!((dst_w, dst_h), (64, 8_388_672));
        // The loop count and the reserve of the hang. The bounded
        // observation of the original operation is
        // `f087_bounded_observation` below; the counts are the reproduction.
        let pairs = u64::from(dst_w) * u64::from(dst_h);
        assert_eq!(pairs, 536_875_008);
        assert_eq!(pairs * 3, 1_610_625_024);
        // The production shape: the same 22×20 source with a destination
        // that halves inside it completes.
        let src = &bytes[..22 * 20 * 3];
        let scaled = nearest(src, 22, 20, 11, 10).expect("scaled");
        assert_eq!(scaled.len(), 11 * 10 * 3);
    }

    /// F087's bounded observation: the original `nearest` call with the
    /// stored source and destination, in a child capped at 1 GiB of
    /// address space. The call's reserve — 536,875,008 pixel pairs at three
    /// bytes, 1,610,625,024 bytes in total — does not fit under the cap,
    /// `try_reserve` refuses it, and the call returns `None` without
    /// copying; the child reports that on stderr. The reserve is the first
    /// step the budget stops. The pair count is inferred from the decoded
    /// dimensions, and the copy's own runtime is a separate measurement:
    /// the release copy finishes in seconds on this machine, and the
    /// fuzzer's build ran it past 20 s. `docs/found/Q402.md` keeps the
    /// observations apart from the totals. The debug build's destination
    /// guard fires before the reserve, so the observation is ignored in a
    /// debug build — `cargo test` reports it as ignored rather than letting
    /// it pass on a printed message — and runs with `--release`.
    #[cfg(target_os = "linux")]
    #[cfg_attr(
        debug_assertions,
        ignore = "release-only: the debug build's destination guard fires before the reserve; run with --release"
    )]
    #[test]
    fn f087_bounded_observation() {
        let bytes = include_bytes!("../tests/findings/F087.bin");
        assert_eq!(bytes.len(), 2062);
        let n = bytes.len();
        let word = |at: usize| u32::from_le_bytes(bytes[at..at + 4].try_into().unwrap());
        let src_w = word(n - 16);
        let src_h = word(n - 12);
        let dst_w = word(n - 8);
        let dst_h = word(n - 4);
        assert_eq!((src_w, src_h), (22, 20));
        assert_eq!((dst_w, dst_h), (64, 8_388_672));
        if cfg!(debug_assertions) {
            // Only reachable through an explicit `--ignored` run in a debug
            // build: the destination guard fires before the reserve there,
            // so the observation cannot run in this profile.
            panic!("f087's bounded observation is release-only; run it with --release");
        }
        // A host without `prlimit` cannot impose the cap; `observe` prints
        // the skip, and this test reports nothing.
        let Some(observation) = crate::bounded_observation::observe(
            1024 * 1024 * 1024,
            "sculpt::tests::f087_bounded_observation",
            || {
                let scaled = nearest(&bytes[..22 * 20 * 3], 22, 20, 64, 8_388_672);
                eprintln!(
                    "f087 child: nearest returned {}",
                    if scaled.is_some() { "Some" } else { "None" }
                );
                std::hint::black_box(&scaled);
            },
        ) else {
            return;
        };
        assert!(
            !observation.timed_out,
            "the budgeted child must report inside the wall-clock budget, not run past it: {observation:?}"
        );
        assert!(
            observation.completed_inside_budget(),
            "the call must return under the cap, not hang or abort: {observation:?}"
        );
        assert!(
            observation.stderr.contains("nearest returned None"),
            "the 1,610,625,024-byte reserve must be refused under the 1 GiB cap: {observation:?}"
        );
        println!(
            "f087 observed: the original call's reserve was refused under the 1 GiB cap and it returned None in {:.1} s",
            observation.elapsed.as_secs_f64()
        );
    }
}
