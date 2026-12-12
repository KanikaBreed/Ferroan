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
//   Source/OpenSim.Framework/TerrainData.cs
//     (GetHeight, FromCompressedTerrainSerializationV2D,
//      FromCompressedTerrainSerializationV2DGZip, GetPatchMinMax, GetPatchBlock)
//   Source/OpenSim.Region.Framework/Scenes/ScenePresence.cs (MakeRootAgent)
//   KanikaBreed/OpenSim-Tranquillity @ c70fee205f64ee8672a8d607cef6a733931da951
//   Source/OpenSim.Framework/TerrainData.cs
//     (GetDatabaseBlob, ToCompressedTerrainSerializationV2DGzip)
//   KanikaBreed/OpenSim-Tranquillity @ c401bceecd1684832ae8ba86a31b5ee01a4ded7b
//   Source/Phlox.ScriptEngine/LSLSystemAPI.cs
//     (TriangleNormal, NormalToSlope, CellCorners and TriangleNormalAt,
//      10210-10251: the four triangle helpers llGroundSlope's answer runs,
//      ported from Halcyon's TerrainChannel.cs as the pin's own comments
//      name them; GroundPoint's clamp is the frame handler's own, inline in
//      frame.rs's scene_ground_slope)
//   OpenSim-NGC/OpenSim-Tranquillity @ 7dbaf74dd6d4c520d31875b7e37a31fade29323a
//
// Copyright (c) InWorldz Halcyon Developers
// Copyright (c) Contributors, http://opensimulator.org/
//
// Ported from LSL_Api.cs
// Massively adapted by InWorldz, LLC in March 2011
//
// Copyright (c) 2015, InWorldz Halcyon Developers
// All rights reserved.
//
// Redistribution and use in source and binary forms, with or without
// modification, are permitted provided that the following conditions are met:
//
//   * Redistributions of source code must retain the above copyright notice, this
//     list of conditions and the following disclaimer.
//
//   * Redistributions in binary form must reproduce the above copyright notice,
//     this list of conditions and the following disclaimer in the documentation
//     and/or other materials provided with the distribution.
//
//   * Neither the name of halcyon nor the names of its
//     contributors may be used to endorse or promote products derived from
//     this software without specific prior written permission.
//
// THIS SOFTWARE IS PROVIDED BY THE COPYRIGHT HOLDERS AND CONTRIBUTORS "AS IS"
// AND ANY EXPRESS OR IMPLIED WARRANTIES, INCLUDING, BUT NOT LIMITED TO, THE
// IMPLIED WARRANTIES OF MERCHANTABILITY AND FITNESS FOR A PARTICULAR PURPOSE ARE
// DISCLAIMED. IN NO EVENT SHALL THE COPYRIGHT HOLDER OR CONTRIBUTORS BE LIABLE
// FOR ANY DIRECT, INDIRECT, INCIDENTAL, SPECIAL, EXEMPLARY, OR CONSEQUENTIAL
// DAMAGES (INCLUDING, BUT NOT LIMITED TO, PROCUREMENT OF SUBSTITUTE GOODS OR
// SERVICES; LOSS OF USE, DATA, OR PROFITS; OR BUSINESS INTERRUPTION) HOWEVER
// CAUSED AND ON ANY THEORY OF LIABILITY, WHETHER IN CONTRACT, STRICT LIABILITY,
// OR TORT (INCLUDING NEGLIGENCE OR OTHERWISE) ARISING IN ANY WAY OUT OF THE USE
// OF THIS SOFTWARE, EVEN IF ADVISED OF THE POSSIBILITY OF SUCH DAMAGE.
//
// Cite LSLSystemAPI.cs 1-7 and 9-37. The full Halcyon terms are also in
// licenses/Halcyon.txt.
//
// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT

//! Heightmap stored the way `TerrainData` serializes it: Y outer, X inner.
//! A truncated or unknown blob fails closed. C# would `ClearLand()` to 21
//! and keep running; this row refuses to start on a damaged store.

use std::io::{Read, Write};

use ferroan_diag::{Kind, TERRAIN_BLOB, TERRAIN_EDGE};
use flate2::Compression;
use flate2::read::GzDecoder;
use flate2::write::GzEncoder;

use crate::error::TerrainError;

/// `TerrainData.DefaultTerrainHeight`.
pub const DEFAULT_HEIGHT: f32 = 21.0;

/// `Constants.MaximumRegionSize`.
pub const MAX_EDGE: i32 = 4096;

/// Eight-byte header plus one float for every cell of a 4096 metre map.
pub const BLOB_CAP: usize = 8 + 4096 * 4096 * 4;

const PATCH: i32 = 16;
const REVISION_V2: i32 = 22;
/// `DBTerrainRevision.Variable2DGzip`, the revision `GetDatabaseBlob` writes.
pub const REVISION_V2_GZIP: i32 = 23;

/// One region's heightmap. Index is `y * width + x`.
///
/// `patch_tainted` is `TerrainData`'s 16 m taint bits, clear on construction
/// the way a decoded blob calls `ClearTaint`. `save_pending` is
/// `TerrainModule.m_tainted`: the patch check sets it, and the terrain tick
/// clears it and stores the row.
#[derive(Clone, Debug)]
pub struct Heightmap {
    width: i32,
    height: i32,
    cells: Vec<f32>,
    patch_tainted: Vec<bool>,
    save_pending: bool,
}

impl Heightmap {
    /// A map of `width * height` cells, `y * width + x`. The caller checks
    /// the edges and the length. Patch taints start clear. That matches a
    /// decoded blob (`ClearTaint`) and `TerrainData(int, int, int)`. Pin8's
    /// `PinHeadIsland` writes through the indexer, so a newly generated
    /// island starts tainted and the first tick after startup stores the
    /// same row again. `from_cells` does not taint.
    pub(crate) fn from_cells(width: i32, height: i32, cells: Vec<f32>) -> Self {
        Self::with_cells(width, height, cells)
    }

    fn with_cells(width: i32, height: i32, cells: Vec<f32>) -> Self {
        let patches_x = width / PATCH;
        let patches_y = height / PATCH;
        let count = if patches_x > 0 && patches_y > 0 {
            usize::try_from(patches_x)
                .unwrap_or(0)
                .saturating_mul(usize::try_from(patches_y).unwrap_or(0))
        } else {
            0
        };
        Self {
            width,
            height,
            cells,
            patch_tainted: vec![false; count],
            save_pending: false,
        }
    }

    /// `TerrainData.Clone` (`TerrainData.cs` 327–333) builds a new map and
    /// copies the heightfield. The new map's taints start clear. Derived
    /// `Clone` would copy `patch_tainted` and `save_pending`.
    pub(crate) fn baked_copy(&self) -> Self {
        Self::with_cells(self.width, self.height, self.cells.clone())
    }

    /// `TerrainData.GetDatabaseBlob`: revision 23 and
    /// `ToCompressedTerrainSerializationV2DGzip`. The plain stream is the X
    /// and Y sizes, then every cell (Y outer, X inner) after
    /// `MathF.Round(h, 3, MidpointRounding.AwayFromZero)`. C# copies its
    /// gzip member out before the trailer is written; this one is complete,
    /// which `GZipStream` reads the same.
    pub fn to_blob(&self) -> Result<(i32, Vec<u8>), TerrainError> {
        let mut plain = Vec::with_capacity(8 + self.cells.len() * 4);
        plain.extend_from_slice(&self.width.to_le_bytes());
        plain.extend_from_slice(&self.height.to_le_bytes());
        for value in &self.cells {
            plain.extend_from_slice(&round3_away(*value).to_le_bytes());
        }
        let mut encoder = GzEncoder::new(Vec::new(), Compression::default());
        encoder
            .write_all(&plain)
            .map_err(|error| TerrainError::Store(format!("gzip: {error}")))?;
        let blob = encoder
            .finish()
            .map_err(|error| TerrainError::Store(format!("gzip: {error}")))?;
        Ok((REVISION_V2_GZIP, blob))
    }

    pub fn width(&self) -> i32 {
        self.width
    }

    pub fn height(&self) -> i32 {
        self.height
    }

    pub fn cells(&self) -> &[f32] {
        &self.cells
    }

    /// `TerrainData`'s setter. `MergeWithBounding` writes that field, so a
    /// non-finite sum is stored. IEEE-equal cells, including −0 and +0, stay.
    /// A change sets the 16 m patch taint (`x / 16 + (y / 16) * patches_x`).
    /// NaN is never equal to NaN, so writing it taints again.
    pub(crate) fn assign_cell(&mut self, x: i32, y: i32, value: f32) {
        if x < 0 || y < 0 || x >= self.width || y >= self.height {
            return;
        }
        let index = (y as usize) * (self.width as usize) + (x as usize);
        let Some(cell) = self.cells.get_mut(index) else {
            return;
        };
        if *cell != value {
            *cell = value;
            self.taint_patch(x, y);
        }
    }

    /// `TerrainData` indexer: `m_taints.Set(x / 16 + (y / 16) * m_taintSizeX)`.
    /// A map with no 16 m patch (the edge divides to zero) has nowhere to
    /// record it. `TerrainTaintsArray.Set` would throw; this load does not.
    fn taint_patch(&mut self, x: i32, y: i32) {
        let patches_x = self.width / PATCH;
        let patches_y = self.height / PATCH;
        if patches_x <= 0 || patches_y <= 0 {
            return;
        }
        let px = x / PATCH;
        let py = y / PATCH;
        if px < 0 || py < 0 || px >= patches_x || py >= patches_y {
            return;
        }
        let index = (py as usize) * (patches_x as usize) + (px as usize);
        if let Some(patch) = self.patch_tainted.get_mut(index) {
            *patch = true;
        }
    }

    /// `EventManager_TerrainCheckUpdatesAsync` for the save flag. Every
    /// tainted patch is cleared. If one was set, `m_tainted` becomes true.
    /// The client patch send in that method is not this path.
    pub fn check_terrain_updates(&mut self) {
        let mut changed = false;
        for patch in &mut self.patch_tainted {
            if *patch {
                *patch = false;
                changed = true;
            }
        }
        if changed {
            self.save_pending = true;
        }
    }

    /// The terrain tick reads `m_tainted` and clears it before `SaveTerrain`.
    pub(crate) fn take_terrain_tick(&mut self) -> bool {
        let pending = self.save_pending;
        self.save_pending = false;
        pending
    }

    #[cfg(test)]
    pub(crate) fn taints_are_clear(&self) -> bool {
        !self.save_pending && self.patch_tainted.iter().all(|tainted| !*tainted)
    }

    #[cfg(test)]
    pub(crate) fn any_patch_tainted(&self) -> bool {
        self.patch_tainted.iter().any(|tainted| *tainted)
    }

    #[cfg(test)]
    pub(crate) fn decompress_v2(blob: &[u8]) -> Result<Vec<u8>, TerrainError> {
        gunzip(blob)
    }

    /// `TerrainData.CreateFromDatabaseBlobFactory` for revisions 22 and 23.
    ///
    /// `width` and `height` are the region size. A blob that names a smaller
    /// map leaves the rest at 21. A larger blob is clipped to the region.
    pub fn from_blob(
        revision: i32,
        blob: &[u8],
        width: i32,
        height: i32,
    ) -> Result<Self, TerrainError> {
        check_edge(width)?;
        check_edge(height)?;
        if blob.len() > BLOB_CAP {
            refuse_blob(blob.len());
            return Err(TerrainError::Blob);
        }
        let plain = match revision {
            REVISION_V2 => blob.to_vec(),
            REVISION_V2_GZIP => gunzip(blob)?,
            other => return Err(TerrainError::Revision(other)),
        };
        if plain.len() > BLOB_CAP {
            refuse_blob(plain.len());
            return Err(TerrainError::Blob);
        }
        decode_v2(&plain, width, height)
    }

    /// `TerrainData.GetHeight`. Edges clamp. Interior cells split on `dy > dx`.
    pub fn height_at(&self, x: f32, y: f32) -> f32 {
        let mix = self.width - 1;
        let miy = self.height - 1;
        if x <= 0.0 {
            return self.edge_y(0, y, miy);
        }
        let ix = x as i32;
        if ix >= mix {
            return self.edge_y(mix, y, miy);
        }
        let dx = x - ix as f32;
        if y <= 0.0 {
            let h = self.cell(ix, 0);
            return h + (self.cell(ix + 1, 0) - h) * dx;
        }
        let iy = y as i32;
        if iy >= miy {
            let h = self.cell(ix, miy);
            return h + (self.cell(ix + 1, miy) - h) * dx;
        }
        let dy = y - iy as f32;
        let h0 = self.cell(ix, iy);
        if dy > dx {
            let h2 = self.cell(ix, iy + 1);
            let h1 = (h2 - h0) * dy;
            let h2 = (self.cell(ix + 1, iy + 1) - h2) * dx;
            h0 + h1 + h2
        } else {
            let h2 = self.cell(ix + 1, iy);
            let h1 = (h2 - h0) * dx;
            let h2 = (self.cell(ix + 1, iy + 1) - h2) * dy;
            h0 + h1 + h2
        }
    }

    /// `GetPatchMinMax`, including the last cell of the first column.
    pub(crate) fn patch_min_max(&self, px: i32, py: i32) -> (f32, f32) {
        let x0 = px * PATCH;
        let y0 = py * PATCH;
        let mut min = self.cell(x0, y0);
        let mut max = min;
        for x in x0..x0 + PATCH {
            for y in y0..y0 + PATCH {
                let value = self.cell(x, y);
                if value > max {
                    max = value;
                } else if value < min {
                    min = value;
                }
            }
        }
        (min, max)
    }

    /// `GetPatchBlock`: Y outer, X inner, after the DC and scale.
    pub(crate) fn patch_block(&self, px: i32, py: i32, sub: f32, premult: f32) -> [f32; 256] {
        let mut block = [0.0; 256];
        let mut k = 0;
        let x0 = px * PATCH;
        let y0 = py * PATCH;
        for y in y0..y0 + PATCH {
            for x in x0..x0 + PATCH {
                block[k] = (self.cell(x, y) - sub) * premult;
                k += 1;
            }
        }
        block
    }

    fn edge_y(&self, x: i32, y: f32, miy: i32) -> f32 {
        if y <= 0.0 {
            return self.cell(x, 0);
        }
        let iy = y as i32;
        // The right edge compares `y`, the top edge compares `iy`. Both are C#.
        if x == self.width - 1 {
            if y >= miy as f32 {
                return self.cell(x, miy);
            }
        } else if iy >= miy {
            return self.cell(x, miy);
        }
        let dy = y - iy as f32;
        let h = self.cell(x, iy);
        h + (self.cell(x, iy + 1) - h) * dy
    }

    fn cell(&self, x: i32, y: i32) -> f32 {
        let index = (y as usize) * (self.width as usize) + (x as usize);
        self.cells.get(index).copied().unwrap_or(DEFAULT_HEIGHT)
    }

    /// Integer cell under a standing avatar, `y * width + x`. Out of range is 0.
    /// [`Heightmap::height_at`] still interpolates.
    pub fn standing_cell(&self, x: i32, y: i32) -> f32 {
        self.cell_height(x, y)
    }

    pub(crate) fn cell_height(&self, x: i32, y: i32) -> f32 {
        if x < 0 || y < 0 || x >= self.width || y >= self.height {
            return 0.0;
        }
        let index = (y as usize) * (self.width as usize) + (x as usize);
        self.cells.get(index).copied().unwrap_or(0.0)
    }

    /// `TerrainChannel.CalculateNormalAt`, as the pin's `TriangleNormalAt`
    /// runs it (`LSLSystemAPI.cs` 10244-10251 at Pin10, from Halcyon's
    /// `TerrainChannel.cs` as the pin's comments name it): the normal of the
    /// triangle the point is in. Cells split like [/] — the upper-left
    /// (NW) triangle when `xOffset + (1 - yOffset) < 1`, the lower-right
    /// (SE) otherwise, the comparison strict, so a point exactly on the
    /// diagonal takes the SE triangle. The cell's four corners are
    /// `CellCorners` (10229-10238): the point's cell and its east and north
    /// neighbours, the last column and row repeating themselves, which is
    /// what makes `TriangleNormal`'s zero-delta arms reachable at the right
    /// and top edges.
    ///
    /// The point must already be held on the map: `GroundPoint`
    /// (`LSLSystemAPI.cs` 10200-10207) clamps it into
    /// `[0, Width - 0.01] × [0, Height - 0.01]` before the call, and that
    /// clamp is the frame handler's, not this one's. A NaN offset survives
    /// the pin's `Math.Clamp` and reaches the `(int)` casts, where the
    /// runtime's answer is undefined and Rust's cast saturates to 0 and reads
    /// cell 0 — a divergence recorded in `docs/found/Q457.md`, and the
    /// recording carries no NaN case.
    pub(crate) fn triangle_normal_at(&self, x: f32, y: f32) -> [f32; 3] {
        let cx = x as i32;
        let cy = y as i32;
        let x1 = (cx + 1).min(self.width - 1);
        let y1 = (cy + 1).min(self.height - 1);
        let p0 = [cx as f32, cy as f32, self.cell(cx, cy)];
        let p1 = [x1 as f32, cy as f32, self.cell(x1, cy)];
        let p2 = [cx as f32, y1 as f32, self.cell(cx, y1)];
        let p3 = [x1 as f32, y1 as f32, self.cell(x1, y1)];
        let x_offset = x - cx as f32;
        let y_offset = y - cy as f32;
        if x_offset + (1.0 - y_offset) < 1.0 {
            triangle_normal(&sub(&p2, &p3), &sub(&p0, &p2))
        } else {
            triangle_normal(&sub(&p0, &p1), &sub(&p1, &p3))
        }
    }
}

/// `TerrainChannel.TriangleNormal` (`LSLSystemAPI.cs` 10210-10218): the cross
/// product of two edge deltas, with Halcyon's two zero-delta arms. An arm
/// answers when a delta is exactly zero — the right and top edges' repeated
/// corner columns and rows make that reachable there — and the first arm's Y
/// is `delta2.Y * -delta1.Z` over a zero `delta1.Z`, a signed zero the
/// recording's exact text carries. The array equality is the pin's
/// component-wise `Vector3` equality: a delta built by subtracting corner
/// coordinates and heights is never `-0.0` in a component, so the two agree
/// on every input the callers produce.
fn triangle_normal(d1: &[f32; 3], d2: &[f32; 3]) -> [f32; 3] {
    if *d1 == [0.0; 3] {
        return [0.0, d2[1] * -d1[2], 1.0];
    }
    if *d2 == [0.0; 3] {
        return [d1[0] * -d1[2], 0.0, 1.0];
    }
    [
        d1[1] * d2[2] - d1[2] * d2[1],
        d1[2] * d2[0] - d1[0] * d2[2],
        d1[0] * d2[1] - d1[1] * d2[0],
    ]
}

/// `TerrainChannel.NormalToSlope` (`LSLSystemAPI.cs` 10221-10226): the
/// downhill vector of the normal, not normalised. A zero Z answers 1;
/// otherwise Z is the squared horizontal length over `-Z` — the pin writes
/// the divisor as `-1f * normal.Z`, and `-normal[2]` is that product bit for
/// bit, both being exact sign flips — so flat ground's `(0, 0, 1)` normal
/// answers the slope `(0, 0, -0)`: `0.0 / -1.0` is negative zero in .NET and
/// in Rust alike, and the recording's exact text carries the sign.
pub(crate) fn normal_to_slope(normal: [f32; 3]) -> [f32; 3] {
    let mut slope = normal;
    slope[2] = if normal[2] == 0.0 {
        1.0
    } else {
        (normal[0] * normal[0] + normal[1] * normal[1]) / -normal[2]
    };
    slope
}

/// One corner vector minus another, component by component: the pin's
/// `Vector3 - Vector3`.
fn sub(a: &[f32; 3], b: &[f32; 3]) -> [f32; 3] {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

/// `MakeRootAgent` with no appearance and no physics: half-height is 0.8.
/// The avatar is lifted only when `height + 0.01 + 0.8` is above the start Z.
pub fn movement_z(start_z: f32, ground: f32) -> f32 {
    let lifted = ground + 0.01 + 0.8;
    if lifted > start_z { lifted } else { start_z }
}

/// `MathF.Round(x, 3, MidpointRounding.AwayFromZero)` in .NET 10: scale by
/// 1000 in `float`, add `0.5` less one ulp with the sign of the value,
/// truncate, and divide. Values at or beyond 1e8 are returned unchanged.
pub(crate) fn round3_away(x: f32) -> f32 {
    if x.is_nan() || x.abs() >= 1.0e8 {
        return x;
    }
    let scaled = x * 1000.0;
    let half = f32::from_bits(0.5f32.to_bits() - 1);
    (scaled + half.copysign(scaled)).trunc() / 1000.0
}

pub(crate) fn check_edge(side: i32) -> Result<(), TerrainError> {
    if (16..=MAX_EDGE).contains(&side) && side % PATCH == 0 {
        return Ok(());
    }
    ferroan_diag::refuse(
        TERRAIN_EDGE,
        Kind::Hard,
        MAX_EDGE as u64,
        u64::try_from(side).unwrap_or(u64::MAX),
        "terrain",
    );
    Err(TerrainError::Edge)
}

pub(crate) fn refuse_blob(observed: usize) {
    ferroan_diag::refuse(
        TERRAIN_BLOB,
        Kind::Hard,
        BLOB_CAP as u64,
        observed as u64,
        "terrain",
    );
}

fn gunzip(blob: &[u8]) -> Result<Vec<u8>, TerrainError> {
    let mut decoder = GzDecoder::new(blob);
    let mut out = Vec::new();
    let mut buf = [0u8; 8192];
    loop {
        match decoder.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => {
                if out.len().saturating_add(n) > BLOB_CAP {
                    refuse_blob(out.len().saturating_add(n));
                    return Err(TerrainError::Blob);
                }
                out.extend_from_slice(&buf[..n]);
            }
            // ToCompressedTerrainSerializationV2DGzip copies the member and
            // calls ToArray before GZipStream.Dispose writes the trailer.
            // A complete heightmap is the blob a region saved.
            Err(_) if v2_complete(&out) => break,
            Err(_) => return Err(TerrainError::Damaged),
        }
    }
    if !v2_complete(&out) {
        return Err(TerrainError::Damaged);
    }
    Ok(out)
}

fn v2_complete(plain: &[u8]) -> bool {
    if plain.len() < 8 {
        return false;
    }
    let Ok(x_bytes) = plain[0..4].try_into() else {
        return false;
    };
    let Ok(y_bytes) = plain[4..8].try_into() else {
        return false;
    };
    let sx = i32::from_le_bytes(x_bytes);
    let sy = i32::from_le_bytes(y_bytes);
    if sx <= 0 || sy <= 0 {
        return false;
    }
    let need = 8_u64.saturating_add((sx as u64).saturating_mul(sy as u64).saturating_mul(4));
    plain.len() as u64 >= need && need <= BLOB_CAP as u64
}

fn decode_v2(plain: &[u8], width: i32, height: i32) -> Result<Heightmap, TerrainError> {
    if plain.len() < 8 {
        return Err(TerrainError::Damaged);
    }
    let hm_x = i32::from_le_bytes(plain[0..4].try_into().map_err(|_| TerrainError::Damaged)?);
    let hm_y = i32::from_le_bytes(plain[4..8].try_into().map_err(|_| TerrainError::Damaged)?);
    if hm_x <= 0 || hm_y <= 0 {
        return Err(TerrainError::Damaged);
    }
    let floats = (hm_x as u64).saturating_mul(hm_y as u64);
    if floats.saturating_mul(4).saturating_add(8) > BLOB_CAP as u64 {
        refuse_blob(BLOB_CAP.saturating_add(1));
        return Err(TerrainError::Blob);
    }
    Ok(Heightmap::with_cells(
        width,
        height,
        read_clipped(plain, width, height)?,
    ))
}

fn read_clipped(plain: &[u8], width: i32, height: i32) -> Result<Vec<f32>, TerrainError> {
    // `decode_v2` returns `TerrainError::Damaged` when `plain` is shorter
    // than eight bytes. `gunzip` does the same unless `v2_complete` already
    // saw a header. The two slices below are that header.
    debug_assert!(plain.len() >= 8);
    let mut hm_x = i32::from_le_bytes(plain[0..4].try_into().map_err(|_| TerrainError::Damaged)?);
    let mut hm_y = i32::from_le_bytes(plain[4..8].try_into().map_err(|_| TerrainError::Damaged)?);
    if hm_x <= 0 || hm_y <= 0 {
        return Err(TerrainError::Damaged);
    }
    let stored_x = hm_x as usize;
    let stored_y = hm_y as usize;
    let need = 8usize
        .checked_add(
            stored_x
                .checked_mul(stored_y)
                .and_then(|n| n.checked_mul(4))
                .ok_or(TerrainError::Damaged)?,
        )
        .ok_or(TerrainError::Damaged)?;
    if plain.len() < need {
        return Err(TerrainError::Damaged);
    }
    // `BinaryReader` reads the clipped counts in file order. It does not skip
    // to the next stored row when the blob is wider than the region.
    if hm_x > width {
        hm_x = width;
    }
    if hm_y > height {
        hm_y = height;
    }
    let len = (width as usize)
        .checked_mul(height as usize)
        .ok_or(TerrainError::Edge)?;
    let mut cells = vec![DEFAULT_HEIGHT; len];
    let mut offset = 8;
    for yy in 0..hm_y {
        for xx in 0..hm_x {
            let value = f32::from_le_bytes(
                plain
                    .get(offset..offset + 4)
                    .ok_or(TerrainError::Damaged)?
                    .try_into()
                    .map_err(|_| TerrainError::Damaged)?,
            );
            offset += 4;
            let index = (yy as usize) * (width as usize) + (xx as usize);
            if let Some(slot) = cells.get_mut(index) {
                *slot = value;
            }
        }
    }
    Ok(cells)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn flat(side: i32, height: f32) -> Heightmap {
        let n = (side as usize) * (side as usize);
        Heightmap::from_cells(side, side, vec![height; n])
    }

    #[test]
    fn an_unchanged_cell_does_not_ask_for_a_save() {
        let mut map = flat(16, 21.0);
        map.assign_cell(0, 0, 21.0);
        map.check_terrain_updates();
        assert!(!map.take_terrain_tick());

        // −0 and +0 compare equal, so the patch stays clear.
        let mut zeros = flat(16, 0.0);
        zeros.assign_cell(3, 4, -0.0);
        zeros.check_terrain_updates();
        assert!(!zeros.take_terrain_tick());

        // NaN is not equal to NaN. Writing it over NaN taints, as the indexer does.
        let mut nan = flat(16, f32::NAN);
        nan.assign_cell(0, 0, f32::NAN);
        assert!(!nan.take_terrain_tick());
        nan.check_terrain_updates();
        assert!(nan.take_terrain_tick());
        assert!(!nan.take_terrain_tick());

        let mut changed = flat(32, 21.0);
        changed.assign_cell(16, 0, 22.0);
        assert!(!changed.take_terrain_tick());
        changed.check_terrain_updates();
        assert!(changed.take_terrain_tick());
        changed.check_terrain_updates();
        assert!(!changed.take_terrain_tick());
    }

    #[test]
    fn bilinear_matches_the_interior_split() {
        let mut map = flat(16, 10.0);
        map.cells[0] = 10.0;
        map.cells[1] = 20.0;
        map.cells[16] = 30.0;
        map.cells[17] = 40.0;
        let dy_gt = map.height_at(0.2, 0.5);
        let dx_gt = map.height_at(0.5, 0.2);
        assert!((dy_gt - 22.0).abs() < 0.001);
        assert!((dx_gt - 19.0).abs() < 0.001);
        assert_eq!(map.height_at(-1.0, -1.0), 10.0);
        assert_eq!(map.height_at(100.0, 100.0), 10.0);
    }

    #[test]
    fn movement_lifts_only_when_the_ground_is_above_the_start() {
        let lifted = movement_z(10.0, 21.0);
        assert!((lifted - (21.0 + 0.01 + 0.8)).abs() < f32::EPSILON);
        assert_eq!(movement_z(30.0, 21.0), 30.0);
    }

    #[test]
    fn patch_minmax_includes_the_last_cell_of_the_first_column() {
        let mut map = flat(16, 21.0);
        map.cells[15 * 16] = 40.0;
        let (min, max) = map.patch_min_max(0, 0);
        assert_eq!(min, 21.0);
        assert_eq!(max, 40.0);
    }

    #[test]
    fn gzip_roundtrip_keeps_the_extreme_cell() {
        let mut plain = Vec::new();
        plain.extend_from_slice(&16i32.to_le_bytes());
        plain.extend_from_slice(&16i32.to_le_bytes());
        for y in 0..16 {
            for x in 0..16 {
                let h: f32 = if x == 0 && y == 15 { 40.0 } else { 21.0 };
                plain.extend_from_slice(&h.to_le_bytes());
            }
        }
        let mut gzip = Vec::new();
        {
            use flate2::Compression;
            use flate2::write::GzEncoder;
            use std::io::Write;
            let mut enc = GzEncoder::new(&mut gzip, Compression::default());
            enc.write_all(&plain).unwrap();
            enc.finish().unwrap();
        }
        let map = Heightmap::from_blob(23, &gzip, 16, 16).unwrap();
        assert_eq!(map.cells[15 * 16], 40.0);
        assert_eq!(map.cells[0], 21.0);
    }

    #[test]
    fn unknown_revision_and_short_blob_fail_closed() {
        assert!(matches!(
            Heightmap::from_blob(11, &[0; 8], 16, 16),
            Err(TerrainError::Revision(11))
        ));
        assert!(matches!(
            Heightmap::from_blob(22, &[0; 4], 16, 16),
            Err(TerrainError::Damaged)
        ));
        assert!(matches!(
            Heightmap::from_blob(22, &[0; 8], 15, 16),
            Err(TerrainError::Edge)
        ));
    }

    /// Two stored bytes. `from_blob` stops in `decode_v2` and in `gunzip`.
    #[test]
    fn f055_read_clipped() {
        let bytes = [0xd3, 0x36];
        assert!(matches!(
            Heightmap::from_blob(REVISION_V2, &bytes, 256, 256),
            Err(TerrainError::Damaged)
        ));
        assert!(matches!(
            Heightmap::from_blob(REVISION_V2_GZIP, &bytes, 256, 256),
            Err(TerrainError::Damaged)
        ));
        assert!(std::panic::catch_unwind(|| read_clipped(&bytes, 256, 256)).is_err());
    }

    /// Six stored bytes, still short of the eight-byte header.
    #[test]
    fn f056_read_clipped() {
        let bytes = [0x10, 0x00, 0x02, 0x00, 0x00, 0x00];
        assert!(matches!(
            Heightmap::from_blob(REVISION_V2, &bytes, 256, 256),
            Err(TerrainError::Damaged)
        ));
        assert!(matches!(
            Heightmap::from_blob(REVISION_V2_GZIP, &bytes, 256, 256),
            Err(TerrainError::Damaged)
        ));
        assert!(std::panic::catch_unwind(|| read_clipped(&bytes, 256, 256)).is_err());
    }

    /// The pin's own flat-ground answer (`TerrainWindMediaBoxTests.cs`
    /// 86-95, `FlatGroundHasNoSlopeAnUpNormalAndNoContour`): flat ground has
    /// no slope, an up normal and no contour. The normal is `(0, 0, 1)` and
    /// the slope's Z is `0.0 / -1.0` — negative zero, which the pin's test
    /// cannot see through its distance compare and the recording's exact text
    /// can, so this asserts the sign by bits.
    #[test]
    fn a_flat_map_answers_the_pins_flat_ground_vectors() {
        let map = flat(16, 21.0);
        let normal = map.triangle_normal_at(4.5, 4.5);
        assert_eq!(normal, [0.0, 0.0, 1.0]);
        let slope = normal_to_slope(normal);
        assert_eq!(slope[0].to_bits(), 0.0f32.to_bits());
        assert_eq!(slope[1].to_bits(), 0.0f32.to_bits());
        assert_eq!(slope[2].to_bits(), (-0.0f32).to_bits());
    }

    /// The pin's one-in-one slope (`TerrainWindMediaBoxTests.cs` 97-108,
    /// `AOneInOneSlopeGivesHalcyonsVectors`): ground rising one metre per
    /// metre east, the point at (128.3, 128.6) exactly as the pin's `At`
    /// places its prim, answers the NW triangle's normal `(-1, 0, 1)`, the
    /// slope `(-1, 0, -1)`, the contour `(0, -1, 0)` and the normal function's
    /// `(-1, 0, 1)`.
    #[test]
    fn a_one_in_one_slope_answers_the_pins_vectors() {
        let mut cells = vec![0.0f32; 256 * 256];
        for y in 0..256i32 {
            for x in 0..256i32 {
                cells[y as usize * 256 + x as usize] = x as f32;
            }
        }
        let map = Heightmap::from_cells(256, 256, cells);
        let normal = map.triangle_normal_at(128.3, 128.6);
        assert_eq!(normal, [-1.0, 0.0, 1.0]);
        let slope = normal_to_slope(normal);
        assert_eq!(slope, [-1.0, 0.0, -1.0]);
        // llGroundContour's `(-slope.y, slope.x, 0)`.
        assert_eq!([-slope[1], slope[0], 0.0], [0.0, -1.0, 0.0]);
        // llGroundNormal's `(slope.x, slope.y, 1)`.
        assert_eq!([slope[0], slope[1], 1.0], [-1.0, 0.0, 1.0]);
    }

    /// The right edge's repeated corner column: at x = 255.99 the cell's two
    /// east corners coincide, the first delta is exactly zero, and Halcyon's
    /// first arm answers the normal `(0, ±0, 1)` — here `+0`, because the
    /// arm's `delta2.Y * -delta1.Z` is `-1 * -0.0`. The slope is then
    /// `(+0, +0, -0)`, and the sign bits are the point: a mutant that drops
    /// the zero arm cross-products a zero delta and answers a different
    /// vector, and a mutant that loses the signed zeros answers text the
    /// recording refuses.
    #[test]
    fn the_right_edge_answers_the_pins_zero_delta_arm() {
        let mut cells = vec![0.0f32; 256 * 256];
        for y in 0..256i32 {
            for x in 0..256i32 {
                cells[y as usize * 256 + x as usize] = x as f32;
            }
        }
        let map = Heightmap::from_cells(256, 256, cells);
        // (255.99, 100.5): the SE triangle, the first delta zero.
        let normal = map.triangle_normal_at(255.99, 100.5);
        assert_eq!(normal[0], 0.0);
        assert_eq!(normal[1].to_bits(), 0.0f32.to_bits());
        assert_eq!(normal[2], 1.0);
        let slope = normal_to_slope(normal);
        assert_eq!(slope[0].to_bits(), 0.0f32.to_bits());
        assert_eq!(slope[1].to_bits(), 0.0f32.to_bits());
        assert_eq!(slope[2].to_bits(), (-0.0f32).to_bits());
    }
}
