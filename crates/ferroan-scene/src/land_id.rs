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
// Ported to Rust for Ferroan from:
//   Source/OpenSim.Framework/Util.cs (BuildFakeParcelID, BytesToUInt64Big)
//   Source/OpenSim.Region.CoreModules/World/Land/LandManagementModule.cs (GetLandObjectClippedXY)
//   Source/OpenSim.Region.CoreModules/World/Land/LandObject.cs (UpdateGeometryValues)
//   OpenSim-NGC/OpenSim-Tranquillity @ 7dbaf74dd6d4c520d31875b7e37a31fade29323a
// Ferroan changes: Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT

//! The fake parcel id and the two land lookups the `RemoteParcelRequest` cap
//! resolves a point with, at Pin10 `7dbaf74dd6`.
//!
//! `build_fake_parcel_id` packs a region handle and a metre position into the
//! sixteen bytes `Util.BuildFakeParcelID` builds (`Util.cs` 2484-2495): the
//! handle little-endian at bytes 0-7, x little-endian at 8-9, y little-endian
//! at 12-13, zeros elsewhere. `uuid::Uuid::from_bytes` renders those bytes to
//! the same string the pinned `OpenMetaverse.UUID` does — the probe in
//! `tools/parcel-id-oracle` confirms the big-endian rendering, so the cap's
//! LLSD reply matches `LLSDxmlEncode2` byte for byte.
//!
//! `clipped_cell` is `GetLandObjectClippedXY`'s index arithmetic
//! (`LandManagementModule.cs` 985-1018): round each axis to a whole metre,
//! clamp into the region, then divide by the four-metre land unit. It is the
//! round-and-clamp form, distinct from the truncating `GetLandObject` that
//! [`crate::parcels::ParcelMap::at_metres`] follows.
//!
//! `last_cell` is the `lastX`/`lastY` walk of `LandObject.UpdateGeometryValues`
//! (`LandObject.cs` 1203-1253): the bitmap is walked x outer, y inner and the
//! last marked cell kept, which is what a parcel's `LandData.FakeID` packs.

use uuid::Uuid;

/// `Constants.LandUnit`: one land cell is four metres.
const LAND_UNIT: i32 = 4;

/// `Util.BuildFakeParcelID(ulong, uint, uint)`, `Util.cs` 2484-2495.
///
/// The region handle goes in little-endian at bytes 0-7, x little-endian at
/// bytes 8-9 and y little-endian at bytes 12-13; bytes 10-11 and 14-15 stay
/// zero. The result is the UUID whose string form the cap replies with.
pub fn build_fake_parcel_id(region_handle: u64, x: u32, y: u32) -> Uuid {
    let bytes = [
        region_handle as u8,
        (region_handle >> 8) as u8,
        (region_handle >> 16) as u8,
        (region_handle >> 24) as u8,
        (region_handle >> 32) as u8,
        (region_handle >> 40) as u8,
        (region_handle >> 48) as u8,
        (region_handle >> 56) as u8,
        x as u8,
        (x >> 8) as u8,
        0,
        0,
        y as u8,
        (y >> 8) as u8,
        0,
        0,
    ];
    Uuid::from_bytes(bytes)
}

/// `Util.BytesToUInt64Big`, `Util.cs` 2476-2481: big-endian over the first
/// eight bytes, and zero when fewer than eight arrive.
/// `LandManagementModule.cs` 2227 reads the request's `region_handle`
/// OSDBinary with it, behind the `tmp is OSDBinary` type test at 2223, so a
/// wrong-typed element never reaches the cast. The short-input rule and the
/// first-eight-bytes rule are recorded by `tools/parcel-id-oracle` in
/// `fixtures/parcel-id/cases.txt` ("b2u" lines), and are not this port's
/// reading of them alone.
pub fn bytes_to_u64_big(bytes: &[u8]) -> u64 {
    if bytes.len() < 8 {
        return 0;
    }
    ((bytes[0] as u64) << 56)
        | ((bytes[1] as u64) << 48)
        | ((bytes[2] as u64) << 40)
        | ((bytes[3] as u64) << 32)
        | ((bytes[4] as u64) << 24)
        | ((bytes[5] as u64) << 16)
        | ((bytes[6] as u64) << 8)
        | (bytes[7] as u64)
}

/// `GetLandObjectClippedXY`'s cell arithmetic, `LandManagementModule.cs`
/// 985-1018. `(int)MathF.Round(x)` rounds half to even; the cap reaches this
/// with whole-metre values (it casts the LLSD real to `uint` first), so the
/// tie mode is not exercised there, but it is kept faithful here.
///
/// `size_x` and `size_y` are the region's extent in metres. The result is the
/// four-metre cell index, clamped into `0..size/4 - 1`; the caller's own
/// bounds check answers nothing for an empty cell, as the C# `try`/`catch`
/// around `m_landList[m_landIDList[avx, avy]]` does.
pub fn clipped_cell(x: f32, y: f32, size_x: i32, size_y: i32) -> (usize, usize) {
    let mut avx = x.round_ties_even() as i32;
    if avx < 0 {
        avx = 0;
    } else {
        if avx >= size_x {
            avx = size_x - 1;
        }
        avx /= LAND_UNIT;
    }

    let mut avy = y.round_ties_even() as i32;
    if avy < 0 {
        avy = 0;
    } else {
        if avy >= size_y {
            avy = size_y - 1;
        }
        avy /= LAND_UNIT;
    }

    (avx as usize, avy as usize)
}

/// The `lastX`/`lastY` a parcel's `LandData.FakeID` packs, from
/// `LandObject.UpdateGeometryValues` (`LandObject.cs` 1203-1253): the cells
/// are walked x outer, y inner and the last marked cell is kept. `cells` is
/// the region's flat `y * width + x` map, `height` its cell rows.
///
/// Crate-private, because the walk reads `width * height` cells and no caller
/// outside this crate may supply those dimensions. Its one caller,
/// `ParcelMap::parcel_fake_id`, passes the width and the height of the same map
/// it hands over as `cells`, and `ParcelMap::empty` — the only constructor —
/// checks each region side with `height::check_edge`: 16 to 4096 metres in
/// steps of 16, the `terrain.edge` row of `docs/LIMITS.md`, reported through
/// ferroan-diag when refused. The walk therefore reads at most 1024 × 1024
/// cells, a bound the region's own extent already carries, so this adds no
/// limit id of its own.
///
/// Returns nothing when no cell carries `local_id`, which a parcel reached by
/// a lookup never is.
pub(crate) fn last_cell(
    cells: &[u32],
    width: usize,
    height: usize,
    local_id: i32,
) -> Option<(usize, usize)> {
    let id = u32::try_from(local_id).ok()?;
    let mut last: Option<(usize, usize)> = None;
    for x in 0..width {
        for y in 0..height {
            if cells[y * width + x] == id {
                last = Some((x, y));
            }
        }
    }
    last
}

#[cfg(test)]
mod tests {
    use super::*;

    // Values printed by tools/parcel-id-oracle (UtopiaSkye.OpenMetaverse 1.2.9,
    // the version Directory.Build.props pins) at runtime 10.0.15. The handle
    // 281474976776192 is 0x0001000000010000, (256*256 << 32) | (256*256).
    #[test]
    fn fake_ids_match_the_pinned_uuid() {
        assert_eq!(
            build_fake_parcel_id(281474976776192, 4, 8).to_string(),
            "00000100-0000-0100-0400-000008000000"
        );
        // 1099511628032256 is (1000*256 << 32) | (1001*256) = 0x0003E8000003E900.
        assert_eq!(
            build_fake_parcel_id(1099511628032256, 4, 8).to_string(),
            "00e90300-00e8-0300-0400-000008000000"
        );
        // x = 256 carries into the next byte pair (0x0100).
        assert_eq!(
            build_fake_parcel_id(281474976776192, 256, 0).to_string(),
            "00000100-0000-0100-0001-000000000000"
        );
        // The extent walk packs lastX * 4, lastY * 4.
        assert_eq!(
            build_fake_parcel_id(281474976776192, 12, 0).to_string(),
            "00000100-0000-0100-0c00-000000000000"
        );
        assert_eq!(
            Uuid::nil().to_string(),
            "00000000-0000-0000-0000-000000000000"
        );
    }

    #[test]
    fn fake_id_bytes_are_the_pinned_packing() {
        // Util.cs 2486-2492: handle LE 0-7, x LE 8-9, y LE 12-13, zeros else.
        let id = build_fake_parcel_id(0x0001000000010000, 0x0408, 0x0204);
        assert_eq!(
            id.as_bytes(),
            &[
                0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x00, 0x08, 0x04, 0, 0, 0x04, 0x02, 0, 0,
            ]
        );
    }

    #[test]
    fn clipped_cells_match_the_probe() {
        // 256 m region, 64 x 64 cells. tools/parcel-id-oracle "clip" lines.
        assert_eq!(clipped_cell(0.0, 0.0, 256, 256), (0, 0));
        assert_eq!(clipped_cell(255.0, 255.0, 256, 256), (63, 63));
        assert_eq!(clipped_cell(256.0, 256.0, 256, 256), (63, 63));
        assert_eq!(clipped_cell(300.0, 5.0, 256, 256), (63, 1));
        assert_eq!(clipped_cell(-1.0, 7.0, 256, 256), (0, 1));
        assert_eq!(clipped_cell(127.0, 129.0, 256, 256), (31, 32));
        assert_eq!(clipped_cell(128.0, 128.0, 256, 256), (32, 32));
    }

    /// `Util.BytesToUInt64Big`, `Util.cs` 2476-2481, as
    /// `tools/parcel-id-oracle` records it. Every case below is one of the
    /// oracle's `b2u` lines in `fixtures/parcel-id/cases.txt`, printed by the
    /// transcription of the pin in that tool and not computed here, so the
    /// short-input rule and the first-eight-bytes rule are the recorded ones.
    /// The three handles read back from their own big-endian eight bytes and
    /// none is byte-palindromic, so a little-endian reader differs on all
    /// three; a 0- and a 7-byte OSDBinary answer 0, so a reader that
    /// zero-pads on either side differs on both; and the two 11-byte inputs
    /// answer from their first eight bytes, so a reader that takes the last
    /// eight or the whole array differs on both.
    #[test]
    fn bytes_to_u64_big_matches_the_pin() {
        // b2u handle=281474976776192 len=8 bytes=0001000000010000
        // value=281474976776192. The oracle records this input twice, once as
        // the round trip of the first handle and once in the length sweep
        // below (`b2u len=8 bytes=0001000000010000 value=281474976776192`);
        // the two lines agree, so one assertion stands for both.
        assert_eq!(
            bytes_to_u64_big(&[0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00]),
            281_474_976_776_192
        );
        // b2u handle=1099511628032256 len=8 bytes=0003e8000003e900
        // value=1099511628032256
        assert_eq!(
            bytes_to_u64_big(&[0x00, 0x03, 0xE8, 0x00, 0x00, 0x03, 0xE9, 0x00]),
            1_099_511_628_032_256
        );
        // b2u handle=1125899907104768 len=8 bytes=0004000000040000
        // value=1125899907104768
        assert_eq!(
            bytes_to_u64_big(&[0x00, 0x04, 0x00, 0x00, 0x00, 0x04, 0x00, 0x00]),
            1_125_899_907_104_768
        );
        // b2u len=0 bytes= value=0
        assert_eq!(bytes_to_u64_big(&[]), 0);
        // b2u len=7 bytes=01020304050607 value=0
        assert_eq!(bytes_to_u64_big(&[1, 2, 3, 4, 5, 6, 7]), 0);
        // b2u len=11 bytes=ffffffffffffffffaabbcc value=18446744073709551615
        let mut eleven = [0u8; 11];
        eleven[..8].fill(0xFF);
        eleven[8..].copy_from_slice(&[0xAA, 0xBB, 0xCC]);
        assert_eq!(bytes_to_u64_big(&eleven), u64::MAX);
        // b2u len=11 bytes=0102030405060708090a0b value=72623859790382856
        assert_eq!(
            bytes_to_u64_big(&[1, 2, 3, 4, 5, 6, 7, 8, 9, 0x0A, 0x0B]),
            72_623_859_790_382_856
        );
    }

    #[test]
    fn last_cell_keeps_the_final_marked_cell() {
        // tools/parcel-id-oracle "extent": a 4x4 walk with cells
        // (1,1)(1,2)(1,3)(2,1)(2,2)(2,3)(3,0) marked ends at (3, 0).
        let mut cells = [0u32; 16];
        for i in [3, 5, 6, 9, 10, 13, 14] {
            cells[i] = 1;
        }
        assert_eq!(last_cell(&cells, 4, 4, 1), Some((3, 0)));
        // A plain 2x2 rectangle ends at its last cell (1, 1).
        assert_eq!(last_cell(&[1, 1, 1, 1], 2, 2, 1), Some((1, 1)));
        // No cell carries the id.
        assert_eq!(last_cell(&[0; 16], 4, 4, 1), None);
        assert_eq!(last_cell(&[1; 16], 4, 4, 7), None);
    }
}
