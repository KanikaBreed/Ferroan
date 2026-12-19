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
//   Source/OpenSim.Region.CoreModules/World/WorldMap/WorldMapModule.cs
//     (GenerateMaptile 1557-1662, GenerateOverlay 1699-1780 and
//      EncodeSkBitmapToJpeg 1786-1800)
//   Source/OpenSim.Framework/SkiaImageUtils.cs
//     (ResizeImageSolid 196-212, the scale at WorldMapModule.cs 1597-1599)
//   OpenSim-NGC/OpenSim-Tranquillity @ 7dbaf74dd6d4c520d31875b7e37a31fade29323a
// Ferroan changes: Copyright (c) 2026 Ferroan contributors,
// SPDX-License-Identifier: MIT

//! `WorldMapModule.GenerateMaptile`: the terrain and parcel map assets.
//!
//! The pre-encode terrain bitmap is [`create_map_tile`](crate::create_map_tile)
//! (P5.57, Q672, with its prim pass P5.57a, Q673). This module is what the pin
//! does with that bitmap at `WorldMapModule.cs` 1557-1662: delete the previous
//! terrain and parcel assets, scale a large region's bitmap to the legacy edge,
//! encode it to JPEG at quality 100, store it as a `Maptile` texture named for
//! the region, do the same for the parcel overlay at quality 95, and hand back
//! the two ids the settings row carries afterwards. The upload to the map image
//! service at 1546-1547 is P5.59 (Q675) and is not here.
//!
//! The two comparisons the row closes on are the pre-encode bitmap, under
//! [section 5 item 1](../../../docs/plans/PHASE5-REGION-FEATURES.md), and the
//! stored JPEG, decoded with one decoder against that item's encoding metric.
//! [`generate_overlay`] answers the pre-encode overlay bitmap so the first
//! comparison has its side; [`generate_map_tile`] encodes and stores.
//!
//! # Bounds
//!
//! Every size from outside is bounded before it is used. The region's two sizes
//! bound the overlay bitmap and its sale scan, and [`Bitmap::new`] already
//! refuses a side that is not positive or is past [`MAX_EDGE`](crate::bitmap::MAX_EDGE);
//! that bound is `terrain.edge` in [docs/LIMITS.md](../../../docs/LIMITS.md)
//! and this module deliberately adds no second id for it, for the reason
//! `bitmap.rs` records: no region Ferroan serves can outrun it, because
//! `RegionConfig` refuses a `SizeX` or `SizeY` other than 256. The sale scan's
//! cell count is `(size / 4)^2` of that same bound, collected into a `Vec<bool>`
//! after the bitmap's own bound is checked, so the scan cannot allocate past
//! what the bitmap would have. The JPEG the encoder answers is bounded by the
//! bitmap that produced it.

use image::codecs::jpeg::JpegEncoder;
use image::{DynamicImage, ExtendedColorType, ImageEncoder, RgbaImage};
use uuid::Uuid;

use crate::bitmap::Bitmap;
use crate::colour::Rgba;

/// `Constants.RegionSize` (`Constants.cs` 46), the legacy region edge: a
/// region whose `RegionSizeX` or `RegionSizeY` is above it has its bitmap
/// scaled to this edge before the encode (`WorldMapModule.cs` 1585-1604).
pub const REGION_SIZE: u32 = 256;

/// `Constants.LandUnit` (`Constants.cs` 56): the parcel grid the overlay scans
/// and paints in metres (`WorldMapModule.cs` 1701).
pub const LAND_UNIT: i32 = 4;

/// `AssetFlags.Maptile` (`AssetBase.cs` 40), the flag both assets carry.
pub const MAPTILE_FLAG: i32 = 1;

/// `(sbyte)AssetType.Texture`, the type both assets are stored as. Measured
/// from the pinned `UtopiaSkye.OpenMetaverse` 1.2.9 (`AssetType.Texture = 0`,
/// `Notecard = 7`, `Unknown = -1`); `fixtures/maptile/assets.txt` records the
/// type the pin's own stored asset answers and the Rust test compares this
/// constant against it.
pub const ASSET_TYPE_TEXTURE: i8 = 0;

/// The terrain tile's JPEG quality: `EncodeSkBitmapToJpeg(mapbmp, true)` at
/// `WorldMapModule.cs` 1599, 1603 and 1606, and `lossless ? 100 : 95` at 1793.
pub const TERRAIN_QUALITY: u8 = 100;

/// The parcel overlay's JPEG quality: `EncodeSkBitmapToJpeg(overlay, false)`
/// at `WorldMapModule.cs` 1771, through the same `lossless ? 100 : 95` at 1793.
pub const OVERLAY_QUALITY: u8 = 95;

/// The overlay's sale colour: `new SKColor(249, 223, 9, 192)` at
/// `WorldMapModule.cs` 1751.
const SALE_COLOUR: Rgba = Rgba {
    red: 249,
    green: 223,
    blue: 9,
    alpha: 192,
};

/// `ParcelFlags.ForSale`, the bit [`GenerateOverlay`] tests at
/// `WorldMapModule.cs` 1723. The enum is the pinned `UtopiaSkye.OpenMetaverse`
/// 1.2.9's, as [`ASSET_TYPE_TEXTURE`]'s is, so `fixtures/maptile/assets.txt`
/// records `(int)ParcelFlags.ForSale` the pin's own assembly answers and the
/// Rust test compares this constant against it beside the other four recorded
/// constants. `crates/ferroan-scene`'s `parcels::edit::flags::FOR_SALE` carries
/// the same value.
pub const PARCEL_FOR_SALE: u32 = 4;

/// One stored asset, as far as `GenerateMaptile` fills it: the `AssetBase`
/// the pin constructs at 1612-1621 and 1644-1653, then `Store`s.
///
/// `creator_id` is the fourth constructor argument, `RegionID.ToString()` —
/// the region's id in the creator field, which is what the pin passes and not
/// an agent's. `data` is the JPEG the encode answered.
#[derive(Clone, Debug, PartialEq)]
pub struct StoredAsset {
    pub id: Uuid,
    /// `"terrainImage_" + RegionID` or `"parcelImage_" + RegionID`
    /// (1614, 1646).
    pub name: String,
    /// `m_regionName`, the region's name (1618, 1650).
    pub description: String,
    pub asset_type: i8,
    pub flags: i32,
    /// `m_localV1MapAssets`, the `[Map]`/`[Startup]` `LocalV1MapAssets` key
    /// (1619, 1652 and 152-153).
    pub local: bool,
    /// `Temporary = false` (1620, 1651).
    pub temporary: bool,
    pub creator_id: String,
    pub data: Vec<u8>,
}

/// Which of the four `IAssetService` calls the pin makes, as
/// [`AssetFailure`] names it. The two deletes sit outside every `catch`
/// (1561-1575), the terrain store inside the terrain's `catch` (1632-1635), and the parcel
/// store outside one (1655).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AssetOperation {
    DeleteTerrain,
    DeleteParcel,
    StoreTerrain,
    StoreParcel,
}

impl AssetOperation {
    /// The pin's call as text, for the failure's display.
    pub fn name(&self) -> &'static str {
        match self {
            AssetOperation::DeleteTerrain => "delete the previous terrain asset",
            AssetOperation::DeleteParcel => "delete the previous parcel asset",
            AssetOperation::StoreTerrain => "store the terrain asset",
            AssetOperation::StoreParcel => "store the parcel asset",
        }
    }
}

impl std::fmt::Display for AssetOperation {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(self.name())
    }
}

/// One asset-service call the pin's `IAssetService` answers with a throw and
/// Ferroan's adapter with an `Err`: the operation and the service's own reason.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AssetFailure {
    pub operation: AssetOperation,
    pub reason: String,
}

impl std::fmt::Display for AssetFailure {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            formatter,
            "the asset service refused to {} : {}",
            self.operation, self.reason
        )
    }
}

impl std::error::Error for AssetFailure {}

/// The asset service [`generate_map_tile`] calls, in the style of
/// [`Fetch`](crate::map_tile::Fetch): sync callbacks the wiring adapts to
/// whichever service the region holds. `store` is `AssetService.Store` and
/// `delete` is `AssetService.Delete(id.ToString())`; `Err` is the pin's throw,
/// and the module places it where the pin's does — a delete or the parcel
/// store leaves [`generate_map_tile`] in `Err`, the terrain store is caught at
/// 1632 and recorded in [`GeneratedTiles::terrain_failure`].
pub type AssetStore<'a> = &'a dyn Fn(&StoredAsset) -> Result<(), String>;
pub type AssetDelete<'a> = &'a dyn Fn(Uuid) -> Result<(), String>;

/// The region `GenerateMaptile` reads: `m_scene.RegionInfo`'s four fields and
/// the module's `m_localV1MapAssets` (95, read at 152-153).
#[derive(Clone, Debug)]
pub struct TileRegion<'a> {
    /// `RegionInfo.RegionID`, named in both assets and passed as their creator.
    pub region_id: Uuid,
    /// `m_regionName` (169), `RegionInfo.RegionName`: the assets' description.
    pub region_name: &'a str,
    /// `RegionInfo.RegionSizeX` and `RegionSizeY`, as the uints they are: the
    /// scale test at 1585-1587 compares them against [`REGION_SIZE`] before
    /// any `(int)` cast, and the overlay sizes its bitmap from the casts at
    /// 1704 and 1707.
    pub region_size: [u32; 2],
    /// `m_localV1MapAssets`, the `LocalV1MapAssets` key's value.
    pub local_v1_map_assets: bool,
}

/// The settings row's two ids as the call finds them:
/// `RegionSettings.TerrainImageID` and `ParcelImageID` (1562, 1570).
#[derive(Clone, Debug, PartialEq)]
pub struct StoredTileIds {
    pub terrain_image_id: Uuid,
    pub parcel_image_id: Uuid,
}

/// Why the terrain tile was not stored, where the pin's `catch (Exception)` at
/// 1632-1635 swallows the throw into one `LogError` line, leaves
/// `TerrainImageID` at the zero the delete wrote or found, and carries on with
/// the overlay. The pin has no bitmap-null path here: its public
/// `GenerateMaptile()` returns at 1542 before the private method when
/// `CreateMapTile` answers null, so the `if (mapbmp != null)` at 1577 skips
/// the block without a failure and [`GeneratedTiles::terrain_failure`] stays
/// `None`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TerrainFailure {
    /// The scale or the encode threw inside the `try`, or
    /// `EncodeSkBitmapToJpeg` caught and answered null (1798-1800), or the
    /// encode answered empty. `data != null && data.Length > 0` at 1608 skips
    /// the store either way.
    Encode,
    /// `AssetService.Store` threw; the catch at 1632 swallows it and the
    /// overlay still runs.
    Store(AssetFailure),
}

impl std::fmt::Display for TerrainFailure {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            TerrainFailure::Encode => {
                formatter.write_str("the terrain tile's JPEG encode answered nothing")
            }
            TerrainFailure::Store(failure) => write!(formatter, "{failure}"),
        }
    }
}

impl std::error::Error for TerrainFailure {}

/// Why a parcel is for sale and no overlay was stored, where the pin's
/// `catch (Exception e)` at 1769-1776 logs one Debug line (1775), answers null
/// and leaves `GenerateMaptile`'s `if (overlay != null)` at 1640 storing
/// nothing, `ParcelImageID` staying where the delete left it. The terrain's
/// encode is reported the same way — [`GeneratedTiles::terrain_failure`] — and
/// the two are not one failure: the terrain's `try` at 1579 also wraps the
/// store, whose throw lands in the `catch` at 1632, while the overlay's `try`
/// wraps the encode alone, the parcel store at 1655 sitting outside every
/// `catch` and answering [`MapTileFailure::Asset`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum OverlayFailure {
    /// `EncodeSkBitmapToJpeg(overlay, false)` at 1771 threw into the `catch`
    /// at 1773, or the helper's own `catch` at 1798-1800 answered null, or the
    /// encode answered empty. [`encode_jpeg`] answers `Err` for every refusal
    /// the pin's helper catches into null, so both fold into this one variant;
    /// the empty answer is the guard the store step already carried, folded in
    /// rather than dropped so no case where the overlay became no asset goes
    /// unreported.
    Encode,
}

impl std::fmt::Display for OverlayFailure {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            OverlayFailure::Encode => {
                formatter.write_str("the parcel overlay's JPEG encode answered nothing")
            }
        }
    }
}

impl std::error::Error for OverlayFailure {}

/// Why [`generate_map_tile`] stopped. Every variant is a throw the pin lets
/// leave `GenerateMaptile`: the two deletes sit outside every `catch`
/// (1561-1575), the overlay bitmap's construction sits outside
/// `GenerateOverlay`'s encode-only `catch` (1741 against 1769-1777), and the
/// parcel store sits outside one (1655). The terrain's own encode and store
/// are not here — the pin catches those at 1632 and they are recorded in
/// [`GeneratedTiles::terrain_failure`] instead.
///
/// A delete or a parcel-store failure leaves the settings row unwritten: the
/// pin's throw skips the `Save()` at 1661-1662, and the in-memory writes the
/// earlier deletes already made are not saved. Ferroan's `Err` carries no
/// partial state, so the wiring keeps the row it was given; the pin's
/// half-written row exists only in memory and is never persisted, which is the
/// same observable.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MapTileFailure {
    /// An `IAssetService` call threw where the pin has no catch.
    Asset(AssetFailure),
    /// The overlay bitmap cannot be sized: a region side whose `(int)` cast
    /// (1704, 1707) is not positive or is past
    /// [`MAX_EDGE`](crate::bitmap::MAX_EDGE). The pin's `new SKBitmap` throws
    /// there and the throw leaves `GenerateMaptile`, because the overlay block
    /// at 1639 sits outside the terrain's `catch`.
    OverlayDimensions { width: i32, height: i32 },
}

impl std::fmt::Display for MapTileFailure {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            MapTileFailure::Asset(failure) => write!(formatter, "{failure}"),
            MapTileFailure::OverlayDimensions { width, height } => {
                write!(
                    formatter,
                    "the parcel overlay {width} by {height} cannot be drawn"
                )
            }
        }
    }
}

impl std::error::Error for MapTileFailure {}

/// What `GenerateMaptile` left behind.
#[derive(Clone, Debug, PartialEq)]
pub struct GeneratedTiles {
    /// The terrain id the call deleted (1562-1568), when the row held one.
    pub deleted_terrain: Option<Uuid>,
    /// The parcel id the call deleted (1570-1575), when the row held one.
    pub deleted_parcel: Option<Uuid>,
    /// The terrain asset stored, `None` when
    /// [`terrain_failure`](Self::terrain_failure) says why or the pin had no
    /// bitmap.
    pub terrain: Option<StoredAsset>,
    /// The parcel asset stored, `None` when no parcel is for sale
    /// (`GenerateOverlay` answering null at 1736) or the overlay's encode
    /// failed inside its own `catch` (1769-1776). The pin stores nothing
    /// either way; [`overlay_failure`](Self::overlay_failure) tells the second
    /// apart from the first.
    pub parcel: Option<StoredAsset>,
    /// `RegionSettings.TerrainImageID` after the call: the stored asset's id,
    /// or nil — the value the delete wrote at 1565, or the zero it found.
    pub terrain_image_id: Uuid,
    /// `RegionSettings.ParcelImageID` after the call, same rule (1573, 1657).
    pub parcel_image_id: Uuid,
    /// Why the terrain was not stored, where the pin catches and logs.
    pub terrain_failure: Option<TerrainFailure>,
    /// Why the overlay was not stored although a parcel is for sale, where the
    /// pin logs at its `catch` (1775) and stores nothing. `None` covers both
    /// the stored overlay and the pin's no-sale null at 1736, which is not a
    /// failure.
    pub overlay_failure: Option<OverlayFailure>,
    /// `myMapImageJPEG = []` (1566): the cached tile the region's map page
    /// serves is cleared when the previous terrain asset was deleted. The
    /// wiring clears its own cache on this flag.
    pub cached_image_cleared: bool,
    /// `needRegionSave` (1559, 1661-1662): the settings row was written in
    /// memory and must be saved.
    pub save_settings: bool,
}

/// `GenerateMaptile(SKBitmap)` 1557-1662.
///
/// `bitmap` is what `CreateMapTile` answered — `None` is the pin's
/// `if (mapbmp != null)` at 1577, which its own public entry point never
/// reaches (1542 returns first); the deletes and the overlay run either way.
/// `land_flags` is `GenerateOverlay`'s `m_scene.LandChannel.GetLandObject(xx,
/// yy)` at 1722: the parcel's `LandData.Flags` at a four-metre cell, `None`
/// for the null the pin's empty land list answers, and called with metre
/// coordinates `xx = x * LAND_UNIT`, `yy = y * LAND_UNIT`. `store` and
/// `delete` are the asset service.
///
/// The order is the pin's: delete the previous terrain asset and clear the
/// cached image, delete the previous parcel asset, then the terrain (scaled,
/// encoded, stored, its failure caught), then the overlay (generated, encoded,
/// stored, its failure not caught), and the two new ids. `Uuid::new_v4()`
/// stands in for `UUID.Random()` (1610, 1642), which is random per run like
/// it; the recording compares the id the settings row carries against the id
/// the stored asset answers, not against a value.
pub fn generate_map_tile(
    region: &TileRegion<'_>,
    stored: &StoredTileIds,
    bitmap: Option<&Bitmap>,
    land_flags: &dyn Fn(i32, i32) -> Option<u32>,
    store: AssetStore<'_>,
    delete: AssetDelete<'_>,
) -> Result<GeneratedTiles, MapTileFailure> {
    let mut deleted_terrain = None;
    let mut deleted_parcel = None;
    let mut terrain_image_id = stored.terrain_image_id;
    let mut parcel_image_id = stored.parcel_image_id;
    let mut need_region_save = false;
    let mut cached_image_cleared = false;

    // 1561-1568: remove the old terrain asset, and the cached tile with it.
    if !stored.terrain_image_id.is_nil() {
        delete(stored.terrain_image_id).map_err(|reason| {
            MapTileFailure::Asset(AssetFailure {
                operation: AssetOperation::DeleteTerrain,
                reason,
            })
        })?;
        deleted_terrain = Some(stored.terrain_image_id);
        terrain_image_id = Uuid::nil();
        cached_image_cleared = true;
        need_region_save = true;
    }
    // 1570-1575: remove the old parcel asset.
    if !stored.parcel_image_id.is_nil() {
        delete(stored.parcel_image_id).map_err(|reason| {
            MapTileFailure::Asset(AssetFailure {
                operation: AssetOperation::DeleteParcel,
                reason,
            })
        })?;
        deleted_parcel = Some(stored.parcel_image_id);
        parcel_image_id = Uuid::nil();
        need_region_save = true;
    }

    let mut terrain = None;
    let mut terrain_failure = None;

    // 1577-1636: the terrain tile. The whole block sits inside the pin's
    // `try`, and its `catch` (1632-1635) turns any throw into one log line and
    // a tile that was not stored.
    if let Some(bitmap) = bitmap {
        match encode_terrain(bitmap, region.region_size, TERRAIN_QUALITY) {
            Ok(data) if !data.is_empty() => {
                let id = Uuid::new_v4();
                let asset = StoredAsset {
                    id,
                    name: format!("terrainImage_{}", region.region_id),
                    description: region.region_name.to_owned(),
                    asset_type: ASSET_TYPE_TEXTURE,
                    flags: MAPTILE_FLAG,
                    local: region.local_v1_map_assets,
                    temporary: false,
                    creator_id: region.region_id.to_string(),
                    data,
                };
                match store(&asset) {
                    Ok(()) => {
                        // 1628-1629: the settings row carries the new id.
                        terrain_image_id = id;
                        need_region_save = true;
                        terrain = Some(asset);
                    }
                    Err(reason) => {
                        terrain_failure = Some(TerrainFailure::Store(AssetFailure {
                            operation: AssetOperation::StoreTerrain,
                            reason,
                        }));
                    }
                }
            }
            // 1608: `data != null && data.Length > 0` skips the store, and the
            // encode's own catch (1798-1800) answered null or empty.
            Ok(_) => terrain_failure = Some(TerrainFailure::Encode),
            Err(_) => terrain_failure = Some(TerrainFailure::Encode),
        }
    }

    // 1638-1659: the parcel overlay. "V2/3 still seem to need this, or we are
    // missing something somewhere" is the pin's comment; the block runs
    // whatever the terrain did, and its store is not caught.
    let overlay = generate_overlay(region.region_size, land_flags)?;
    let mut parcel = None;
    let mut overlay_failure = None;
    if let Some(overlay) = overlay {
        // 1771 encodes at quality 95 inside GenerateOverlay's own catch, so an
        // encode failure answers null there and stores nothing here; the log
        // line at 1775 is what `overlay_failure` carries to the wiring, instead
        // of the failure vanishing into the no-sale null at 1736.
        let (data, failure) = overlay_encode_outcome(encode_jpeg(&overlay, OVERLAY_QUALITY));
        overlay_failure = failure;
        if let Some(data) = data {
            let id = Uuid::new_v4();
            let asset = StoredAsset {
                id,
                name: format!("parcelImage_{}", region.region_id),
                description: region.region_name.to_owned(),
                asset_type: ASSET_TYPE_TEXTURE,
                flags: MAPTILE_FLAG,
                local: region.local_v1_map_assets,
                temporary: false,
                creator_id: region.region_id.to_string(),
                data,
            };
            store(&asset).map_err(|reason| {
                MapTileFailure::Asset(AssetFailure {
                    operation: AssetOperation::StoreParcel,
                    reason,
                })
            })?;
            // 1657-1658.
            parcel_image_id = id;
            need_region_save = true;
            parcel = Some(asset);
        }
    }

    Ok(GeneratedTiles {
        deleted_terrain,
        deleted_parcel,
        terrain,
        parcel,
        terrain_image_id,
        parcel_image_id,
        terrain_failure,
        overlay_failure,
        cached_image_cleared,
        // 1661-1662: `if (needRegionSave) RegionSettings.Save()`. The module
        // reports the flag; saving the row is the wiring's.
        save_settings: need_region_save,
    })
}

/// The encode's outcome as the store step takes it: the bytes to store, or the
/// failure [`GeneratedTiles::overlay_failure`] records. The pin's
/// `EncodeSkBitmapToJpeg` catches every throw and answers null (1798-1800), so
/// an `Err` here is the null at 1771 the `catch` at 1773 logs and answers on;
/// an empty `Ok` is folded in the same way, the guard the store step already
/// carried. A valid bitmap's encode answers neither, which is why the pin's own
/// catch is unreachable in practice and the witness for this mapping is the
/// unit's rather than a stored asset's.
fn overlay_encode_outcome(
    encode: Result<Vec<u8>, TerrainFailure>,
) -> (Option<Vec<u8>>, Option<OverlayFailure>) {
    match encode {
        Ok(data) if !data.is_empty() => (Some(data), None),
        Ok(_) | Err(_) => (None, Some(OverlayFailure::Encode)),
    }
}

/// `GenerateOverlay` 1699-1780's pre-encode bitmap, the side section 5 item 1
/// compares. `None` is the pin's null at 1736: no parcel in the region is for
/// sale, and the pin logs and stores nothing.
///
/// The scan is the pin's: every `LAND_UNIT`-metre cell of the region, in land
/// units with `x` outer and `y` inner, `GetLandObject(xx, yy)` at each, and
/// the `ForSale` bit at 1723. The draw is the pin's too — a `LAND_UNIT` square
/// per sale cell at `x * LAND_UNIT`, `regionSizeY - LAND_UNIT - (y *
/// LAND_UNIT)` (1758-1763), the Y flip that puts land row 0, the south, at the
/// bitmap's bottom — in [`SALE_COLOUR`], hard-edged because the pin's paint
/// carries no antialias (1749-1763). The bitmap is the region's two sizes, not
/// the terrain bitmap's (1741), and it is never scaled: the scale at
/// 1585-1604 belongs to the terrain tile alone.
///
/// A region side whose `(int)` cast (1704, 1707) is not positive or is past
/// [`MAX_EDGE`](crate::bitmap::MAX_EDGE) is [`MapTileFailure::OverlayDimensions`]:
/// the pin's `new SKBitmap` throws there, outside the encode-only `catch`, and
/// the throw leaves `GenerateMaptile`. The check runs before the sale scan so
/// the scan's `Vec<bool>` cannot be allocated for a size the bitmap would
/// refuse — the pin allocates its `saleBitmap` (1717) before the throw and
/// Ferroan does not reproduce the allocation of a bitmap that cannot exist.
pub fn generate_overlay(
    region_size: [u32; 2],
    land_flags: &dyn Fn(i32, i32) -> Option<u32>,
) -> Result<Option<Bitmap>, MapTileFailure> {
    // 1704-1707: the (int) casts of the two uint region sizes. C#'s unchecked
    // cast of a uint past int.MaxValue lands negative; Rust's `as` lands the
    // same bits, and `Bitmap::new` refuses either way.
    let width = region_size[0] as i32;
    let height = region_size[1] as i32;
    let mut overlay =
        Bitmap::new(width, height).ok_or(MapTileFailure::OverlayDimensions { width, height })?;

    // 1705-1708: the cell counts, integer division as the pin's. `Bitmap::new`
    // has just refused a side that is not positive, so both counts are in
    // `0..=1024` and the product fits.
    let tiles_x = (width / LAND_UNIT) as usize;
    let tiles_y = (height / LAND_UNIT) as usize;

    // 1717-1731: the scan. `land_flags` is `GetLandObject(xx, yy)`'s answer —
    // `None` for the null an empty land list answers — `LandManagementModule.cs`
    // 1041-1042, reached through `LandChannel.cs` 127-130 — and the parcel's
    // flags otherwise. The pin stores every cell's bit and
    // tracks `landForSale` in the same pass, and its nesting is `x` outer and
    // `y` inner (1718 and 1720), so the lookups run in that order here too: the
    // cells are independent, but the callback's call order is the pin's.
    let mut sale = vec![false; tiles_x * tiles_y];
    let mut land_for_sale = false;
    for x in 0..tiles_x {
        for y in 0..tiles_y {
            let flags = land_flags((x as i32) * LAND_UNIT, (y as i32) * LAND_UNIT);
            let is_sale = flags.is_some_and(|flags| flags & PARCEL_FOR_SALE != 0);
            sale[y * tiles_x + x] = is_sale;
            land_for_sale |= is_sale;
        }
    }

    // 1733-1737: no parcel for sale, no overlay.
    if !land_for_sale {
        return Ok(None);
    }

    // 1753-1765: the draw, `x` outer and `y` inner as the pin's is (1753 and 1755).
    // The paint carries no antialias, so each rect lands on whole pixels and
    // `set_pixel` reproduces it exactly; the colour is straight, as `SKColor` is
    // and as the bitmap reads back through `GetPixel`, which unpremultiplies.
    for x in 0..tiles_x {
        for y in 0..tiles_y {
            if sale[y * tiles_x + x] {
                let left = (x as i32) * LAND_UNIT;
                let top = height - LAND_UNIT - ((y as i32) * LAND_UNIT);
                for dy in 0..LAND_UNIT {
                    for dx in 0..LAND_UNIT {
                        overlay.set_pixel(left + dx, top + dy, SALE_COLOUR);
                    }
                }
            }
        }
    }
    Ok(Some(overlay))
}

/// The terrain tile's bytes: the scale at 1585-1604 when the region outruns
/// the legacy edge, then `EncodeSkBitmapToJpeg(bitmap, true)` at quality
/// [`TERRAIN_QUALITY`]. `Err` is what the pin's `catch (Exception)` at 1632
/// swallows — a resize or encode throw, folded with the encode's own null
/// answer (1798-1800) into [`TerrainFailure::Encode`]'s skip.
fn encode_terrain(
    bitmap: &Bitmap,
    region_size: [u32; 2],
    quality: u8,
) -> Result<Vec<u8>, TerrainFailure> {
    let scaled = if region_size[0] > REGION_SIZE || region_size[1] > REGION_SIZE {
        // 1588-1593: the bitmap's longer edge, and the test that skips the
        // scale when it does not outrun the legacy edge.
        let bx = bitmap.width();
        let by = bitmap.height();
        let mb = bx.max(by);
        if mb > REGION_SIZE as i32 && mb > 0 {
            // 1595-1599: `float scale = (float)Constants.RegionSize /
            // (float)mb`, and the two `(int)` casts of the products. C#'s
            // `(int)` truncates toward zero as Rust's `as` does; the float
            // product is computed in `f32` as the pin's is, so a scale that
            // lands a hair under an integer lands the same integer here.
            let scale = REGION_SIZE as f32 / mb as f32;
            let width = (bx as f32 * scale) as i32;
            let height = (by as f32 * scale) as i32;
            Some(resize_solid(bitmap, width, height)?)
        } else {
            None
        }
    } else {
        None
    };
    let source = scaled.as_ref().unwrap_or(bitmap);
    encode_jpeg(source, quality)
}

/// `EncodeSkBitmapToJpeg` 1786-1800: Skia's JPEG encoder at `quality`. The
/// pin's helper catches every throw and answers null (1798-1800); Ferroan's
/// encoder answers `Err` for the same skip, and the caller places it.
///
/// The `image` crate's JPEG encoder takes `L8` and `Rgb8` and answers
/// `Unsupported` for anything else, as `crates/ferroan-scene`'s terrain save
/// found, so the alpha channel goes through `to_rgb8` rather than into the
/// body. Skia stores premultiplied and writes those stored bytes with the
/// alpha dropped, so the JPEG carries the **premultiplied** colour; this
/// Bitmap is straight, so the body is premultiplied here first. On the terrain
/// tile that changes nothing: both renderers and the prim pass write every
/// pixel opaque (`Rgba::rgb` is `SKColor(r, g, b, 255)`, the only constructor
/// either renderer uses) and the scaled destination is
/// `SKColorType.Rgb888x`/opaque (SkiaImageUtils.cs 198), where premultiplying
/// by 255 is the identity. On the parcel overlay the alpha is 192 in the sale
/// rect, and the measurement is `docs/found/Q674.md`: the pin's rect decodes
/// to about `(187, 168, 7)` — `SKColor(249, 223, 9, 192)` premultiplied — not
/// the `(249, 223, 9)` the paint names, and `fixtures/maptile/assets.txt`
/// carries the bytes both sides decode with one decoder.
pub fn encode_jpeg(bitmap: &Bitmap, quality: u8) -> Result<Vec<u8>, TerrainFailure> {
    let width = bitmap.width() as u32;
    let height = bitmap.height() as u32;
    let bytes = bitmap.as_bytes();
    let mut premultiplied = Vec::with_capacity(bytes.len());
    let (pixels, _) = bytes.as_chunks::<4>();
    for pixel in pixels {
        let alpha = u32::from(pixel[3]);
        premultiplied.extend_from_slice(&[
            ((u32::from(pixel[0]) * alpha + 127) / 255) as u8,
            ((u32::from(pixel[1]) * alpha + 127) / 255) as u8,
            ((u32::from(pixel[2]) * alpha + 127) / 255) as u8,
            pixel[3],
        ]);
    }
    let rgba = RgbaImage::from_raw(width, height, premultiplied).ok_or(TerrainFailure::Encode)?;
    let rgb = DynamicImage::ImageRgba8(rgba).to_rgb8();
    let mut out = Vec::new();
    JpegEncoder::new_with_quality(&mut out, quality)
        .write_image(rgb.as_raw(), width, height, ExtendedColorType::Rgb8)
        .map_err(|_| TerrainFailure::Encode)?;
    Ok(out)
}

/// `SkiaImageUtils.ResizeImageSolid` (SkiaImageUtils.cs 196-212): an opaque
/// destination of `width` by `height`, cleared to transparent — black, on
/// `SKColorType.Rgb888x` — and the source drawn into it with Skia's cubic
/// Mitchell resampler, `SKCubicResampler.Mitchell` (B = C = 1/3).
///
/// A downscale scales the kernel's unit support of 2 by the scale, so a source
/// pixel `i` contributes `M((i + 0.5 - centre) / scale)` to the output pixel
/// whose centre is `(o + 0.5) * scale`, the weights are normalised over the
/// window the edge clamps to, and the two axes run separately. `None` is the
/// pin's `new SKBitmap(width, height)` throwing on a side that is not positive
/// — reachable only through the 1595-1597 casts, whose `f32` product can
/// truncate a thin bitmap's short edge to 0 — and the caller folds it into the
/// terrain's caught failure.
fn resize_solid(bitmap: &Bitmap, width: i32, height: i32) -> Result<Bitmap, TerrainFailure> {
    let mut result = Bitmap::new(width, height).ok_or(TerrainFailure::Encode)?;
    let src_width = bitmap.width() as usize;
    let src_height = bitmap.height() as usize;
    let dst_width = width as usize;
    let dst_height = height as usize;
    let source = bitmap.as_bytes();

    // The horizontal pass: every source row resampled to `dst_width`, into an
    // `f32` intermediate laid out row major like the bitmap's. Skia's own
    // intermediate is the destination's colour type, and the rounding that
    // implies is inside the row's 3-per-channel encoding budget, not measured
    // apart.
    let columns = axis_weights(src_width, dst_width);
    let mut intermediate = vec![0.0f32; dst_width * src_height * 4];
    for y in 0..src_height {
        for (x, taps) in columns.iter().enumerate() {
            let mut acc = [0.0f32; 4];
            for &(index, weight) in taps {
                let from = (y * src_width + index) * 4;
                for channel in 0..4 {
                    acc[channel] += source[from + channel] as f32 * weight;
                }
            }
            let to = (y * dst_width + x) * 4;
            intermediate[to..to + 4].copy_from_slice(&acc);
        }
    }

    // The vertical pass: the intermediate's rows resampled to `dst_height`,
    // rounded and clamped into the destination's pixels. The alpha channel
    // rides along: the terrain tile is opaque everywhere and the pin's
    // destination reads its alpha as 255 (SkiaImageUtils.cs 198).
    let rows = axis_weights(src_height, dst_height);
    for (y, taps) in rows.iter().enumerate() {
        for x in 0..dst_width {
            let mut acc = [0.0f32; 4];
            for &(index, weight) in taps {
                let from = (index * dst_width + x) * 4;
                for channel in 0..4 {
                    acc[channel] += intermediate[from + channel] * weight;
                }
            }
            let byte = |channel: usize| acc[channel].round().clamp(0.0, 255.0) as u8;
            result.set_pixel(
                x as i32,
                y as i32,
                Rgba {
                    red: byte(0),
                    green: byte(1),
                    blue: byte(2),
                    alpha: byte(3),
                },
            );
        }
    }
    Ok(result)
}

/// Mitchell-Netravali's cubic kernel at `B = C = 1/3`, `SKCubicResampler.Mitchell`
/// (SkiaImageUtils.cs 205), the two arms of the standard form:
///
/// ```text
/// |t| < 1:  ((12 - 9B - 6C)|t|³ + (-18 + 12B + 6C)|t|² + (6 - 2B)) / 6
///           = (7|t|³ - 12|t|² + 16/3) / 6
/// 1 ≤ |t| < 2:  ((-B - 6C)|t|³ + (6B + 30C)|t|² + (-12B - 48C)|t| + (8B + 24C)) / 6
///               = (-(7/3)|t|³ + 12|t|² - 20|t| + 32/3) / 6
/// ```
///
/// and 0 past 2. The coefficients are written out for the pin's B and C; a
/// different association of the same polynomial moves a product by an `f32`
/// unit, which is inside the row's encoding budget.
fn mitchell(t: f32) -> f32 {
    let t = t.abs();
    if t < 1.0 {
        (7.0 * t * t * t - 12.0 * t * t + 16.0 / 3.0) / 6.0
    } else if t < 2.0 {
        (-(7.0 / 3.0) * t * t * t + 12.0 * t * t - 20.0 * t + 32.0 / 3.0) / 6.0
    } else {
        0.0
    }
}

/// One axis of the resample: for every output index, the source indices it
/// draws and their normalised weights.
///
/// `scale = src / dst` and the kernel's unit support of 2 scales with it, so
/// the window around the output's centre `(o + 0.5) * scale` is
/// `centre ± 2 * scale` in source pixels, clamped to the image, and a source
/// pixel `i` contributes `M((i + 0.5 - centre) / scale)`. The weights
/// normalise over the clamped window, which is what keeps a constant image
/// constant at the edges — the property a rescale that darkened them would
/// lose, and the one the pin's opaque, cleared destination (SkiaImageUtils.cs
/// 198, 207) would show. An interior window is fully inside the image, so the
/// clamping and the normalisation cannot reach it and the interior is the
/// textbook kernel whichever edge convention Skia's own path uses.
fn axis_weights(src_n: usize, dst_n: usize) -> Vec<Vec<(usize, f32)>> {
    let scale = src_n as f32 / dst_n as f32;
    let radius = 2.0 * scale;
    let last_index = (src_n - 1) as f32;
    (0..dst_n)
        .map(|output| {
            let centre = (output as f32 + 0.5) * scale;
            let first = ((centre - radius).floor().max(0.0)) as usize;
            let last = ((centre + radius).ceil().min(last_index)) as usize;
            let mut taps: Vec<(usize, f32)> = Vec::new();
            let mut sum = 0.0f32;
            for index in first..=last {
                let t = (index as f32 + 0.5 - centre) / scale;
                let weight = mitchell(t);
                if weight != 0.0 {
                    taps.push((index, weight));
                    sum += weight;
                }
            }
            if sum > 0.0 {
                for (_, weight) in taps.iter_mut() {
                    *weight /= sum;
                }
            } else {
                // No weight in the window. A positive scale and a centre
                // inside the image cannot reach it — `M(0)` is positive and
                // the centre's own nearest sample is always in the window —
                // but a zero window would divide by zero, so it draws the
                // nearest sample instead.
                let nearest = (centre - 0.5).clamp(0.0, last_index) as usize;
                taps.push((nearest, 1.0));
            }
            taps
        })
        .collect()
}
#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;

    /// The pin's `IAssetService` as a pair of logs: what was stored, what was
    /// deleted, and which call refuses. The refusals stand in for the pin's
    /// throws, and each sits where the pin's throw sits — a delete or the
    /// parcel store leaves [`generate_map_tile`] in `Err`, the terrain store is
    /// caught at 1632.
    struct TestAssets {
        stored: RefCell<Vec<StoredAsset>>,
        deleted: RefCell<Vec<Uuid>>,
        refuse_delete: RefCell<Option<Uuid>>,
        refuse_terrain_store: RefCell<bool>,
        refuse_parcel_store: RefCell<bool>,
    }

    impl TestAssets {
        fn new() -> TestAssets {
            TestAssets {
                stored: RefCell::new(Vec::new()),
                deleted: RefCell::new(Vec::new()),
                refuse_delete: RefCell::new(None),
                refuse_terrain_store: RefCell::new(false),
                refuse_parcel_store: RefCell::new(false),
            }
        }

        fn store_fn(&self) -> impl Fn(&StoredAsset) -> Result<(), String> + '_ {
            |asset| {
                let refuse = if asset.name.starts_with("terrainImage_") {
                    *self.refuse_terrain_store.borrow()
                } else {
                    *self.refuse_parcel_store.borrow()
                };
                if refuse {
                    Err("the test refuses this store".to_owned())
                } else {
                    self.stored.borrow_mut().push(asset.clone());
                    Ok(())
                }
            }
        }

        fn delete_fn(&self) -> impl Fn(Uuid) -> Result<(), String> + '_ {
            |id| {
                if self.refuse_delete.borrow().as_ref() == Some(&id) {
                    Err("the test refuses this delete".to_owned())
                } else {
                    self.deleted.borrow_mut().push(id);
                    Ok(())
                }
            }
        }

        fn stored(&self) -> std::cell::Ref<'_, Vec<StoredAsset>> {
            self.stored.borrow()
        }
    }

    /// A region id every case names the same, so the asset names and the
    /// creator are comparable across them.
    fn region_id() -> Uuid {
        Uuid::from_u128(0x6740_0000_0000_0000_0000_0000_0000_0001)
    }

    /// `TileRegion` for a 256 metre region named after the test, the sizes the
    /// case asks for and the `LocalV1MapAssets` value the case asks for.
    fn region(size: [u32; 2], local: bool) -> TileRegion<'static> {
        TileRegion {
            region_id: region_id(),
            region_name: "q674 test region",
            region_size: size,
            local_v1_map_assets: local,
        }
    }

    /// An opaque `width` by `height` bitmap of one colour, the shape both
    /// renderers answer and the shape the scale test needs.
    fn solid(width: i32, height: i32, colour: Rgba) -> Bitmap {
        let mut bitmap = Bitmap::new(width, height).expect("the test's own sizes");
        for y in 0..height {
            for x in 0..width {
                bitmap.set_pixel(x, y, colour);
            }
        }
        bitmap
    }

    /// No parcel for sale: the pin's empty land list answers null at every
    /// cell (LandManagementModule.cs 1041-1042).
    fn no_land(_: i32, _: i32) -> Option<u32> {
        None
    }

    /// The land whose only sale cell is the four-metre cell `(sale_x, sale_y)`
    /// in land units; every other cell answers a parcel without the bit.
    fn one_sale_cell(sale_x: i32, sale_y: i32) -> impl Fn(i32, i32) -> Option<u32> {
        move |x: i32, y: i32| {
            if x == sale_x * LAND_UNIT && y == sale_y * LAND_UNIT {
                Some(PARCEL_FOR_SALE)
            } else {
                Some(0)
            }
        }
    }

    /// The stored JPEG's pixels, decoded with the same decoder the row's
    /// comparison uses: one decoder, both sides.
    fn decode(data: &[u8]) -> image::RgbaImage {
        image::load_from_memory(data)
            .expect("the fixture's own JPEG")
            .to_rgba8()
    }

    #[test]
    fn the_old_assets_are_deleted_and_the_row_carries_the_new_ids() {
        let old_terrain = Uuid::from_u128(0x0100);
        let old_parcel = Uuid::from_u128(0x0200);
        let assets = TestAssets::new();
        let store = assets.store_fn();
        let delete = assets.delete_fn();
        let bitmap = solid(16, 16, Rgba::rgb(30, 100, 30));
        let generated = generate_map_tile(
            &region([256, 256], false),
            &StoredTileIds {
                terrain_image_id: old_terrain,
                parcel_image_id: old_parcel,
            },
            Some(&bitmap),
            &no_land,
            &store,
            &delete,
        )
        .expect("nothing refuses");

        // 1562-1575: both previous assets deleted, in the pin's order.
        assert_eq!(generated.deleted_terrain, Some(old_terrain));
        assert_eq!(generated.deleted_parcel, Some(old_parcel));
        assert_eq!(*assets.deleted.borrow(), vec![old_terrain, old_parcel]);
        // 1566: the cached tile the map page serves goes with the terrain.
        assert!(generated.cached_image_cleared);
        // 1628-1629, 1657-1658: the new ids are the stored assets' own, and
        // the old ones are gone from the row.
        let stored = assets.stored();
        let terrain = stored
            .iter()
            .find(|asset| asset.name.starts_with("terrainImage_"));
        let parcel = stored
            .iter()
            .find(|asset| asset.name.starts_with("parcelImage_"));
        assert!(terrain.is_some(), "the terrain asset was not stored");
        assert!(parcel.is_none(), "no parcel is for sale, so none is stored");
        assert_eq!(generated.terrain_image_id, terrain.unwrap().id);
        assert_ne!(generated.terrain_image_id, old_terrain);
        assert!(!generated.terrain_image_id.is_nil());
        assert_eq!(generated.parcel_image_id, Uuid::nil());
        assert_eq!(
            generated.terrain.as_ref().map(|asset| asset.id),
            terrain.map(|asset| asset.id)
        );
        // 1661-1662: the row was written and must be saved.
        assert!(generated.save_settings);
        assert!(generated.terrain_failure.is_none());
        // 1736's no-sale null is not a failure: no overlay was generated, and
        // `overlay_failure` stays None where a failed encode records one.
        assert!(generated.overlay_failure.is_none());
    }

    #[test]
    fn the_terrain_asset_carries_the_fields_the_pin_fills() {
        let assets = TestAssets::new();
        let store = assets.store_fn();
        let delete = assets.delete_fn();
        let bitmap = solid(16, 16, Rgba::rgb(30, 100, 30));
        let generated = generate_map_tile(
            &region([256, 256], true),
            &StoredTileIds {
                terrain_image_id: Uuid::nil(),
                parcel_image_id: Uuid::nil(),
            },
            Some(&bitmap),
            &no_land,
            &store,
            &delete,
        )
        .expect("nothing refuses");

        // 1612-1621: the name, the type, the description, the local flag, the
        // temporary flag, the Maptile bit and the region id as the creator.
        let asset = generated.terrain.as_ref().expect("the terrain stored");
        assert_eq!(asset.name, format!("terrainImage_{}", region_id()));
        assert_eq!(asset.description, "q674 test region");
        assert_eq!(asset.asset_type, ASSET_TYPE_TEXTURE);
        assert_eq!(asset.flags, MAPTILE_FLAG);
        assert!(asset.local, "LocalV1MapAssets true reaches the asset");
        assert!(!asset.temporary);
        assert_eq!(asset.creator_id, region_id().to_string());
        // 1644-1653 carries the same fields for the parcel asset, under the
        // parcel's own name.
        let land = one_sale_cell(1, 1);
        let generated = generate_map_tile(
            &region([256, 256], false),
            &StoredTileIds {
                terrain_image_id: Uuid::nil(),
                parcel_image_id: Uuid::nil(),
            },
            Some(&bitmap),
            &land,
            &store,
            &delete,
        )
        .expect("nothing refuses");
        let asset = generated.parcel.as_ref().expect("the parcel stored");
        assert_eq!(asset.name, format!("parcelImage_{}", region_id()));
        assert_eq!(asset.description, "q674 test region");
        assert_eq!(asset.asset_type, ASSET_TYPE_TEXTURE);
        assert_eq!(asset.flags, MAPTILE_FLAG);
        assert!(!asset.local, "LocalV1MapAssets false reaches the asset");
        assert!(!asset.temporary);
        assert_eq!(asset.creator_id, region_id().to_string());
        assert_eq!(generated.parcel_image_id, asset.id);
    }

    #[test]
    fn a_refused_terrain_store_is_recorded_and_the_overlay_still_runs() {
        // 1632-1635: the catch swallows the store's throw into one log line,
        // the terrain id stays the zero the delete wrote or found, and the
        // overlay at 1639 runs whatever the terrain did.
        let assets = TestAssets::new();
        *assets.refuse_terrain_store.borrow_mut() = true;
        let store = assets.store_fn();
        let delete = assets.delete_fn();
        let bitmap = solid(16, 16, Rgba::rgb(30, 100, 30));
        let land = one_sale_cell(2, 3);
        let generated = generate_map_tile(
            &region([256, 256], false),
            &StoredTileIds {
                terrain_image_id: Uuid::nil(),
                parcel_image_id: Uuid::nil(),
            },
            Some(&bitmap),
            &land,
            &store,
            &delete,
        )
        .expect("the parcel store is not refused");
        assert!(generated.terrain.is_none());
        assert!(matches!(
            generated.terrain_failure,
            Some(TerrainFailure::Store(AssetFailure {
                operation: AssetOperation::StoreTerrain,
                ..
            }))
        ));
        assert_eq!(generated.terrain_image_id, Uuid::nil());
        assert!(generated.parcel.is_some(), "the overlay still ran");
        assert!(!generated.parcel_image_id.is_nil());
        assert!(generated.save_settings);
    }

    #[test]
    fn a_refused_delete_or_parcel_store_leaves_the_call() {
        // The two deletes (1564, 1572) and the parcel store (1655) sit outside
        // every catch: the pin's throw leaves GenerateMaptile and the row is
        // never saved.
        let assets = TestAssets::new();
        let old = Uuid::from_u128(0x0300);
        *assets.refuse_delete.borrow_mut() = Some(old);
        let store = assets.store_fn();
        let delete = assets.delete_fn();
        let bitmap = solid(16, 16, Rgba::rgb(30, 100, 30));
        let error = generate_map_tile(
            &region([256, 256], false),
            &StoredTileIds {
                terrain_image_id: old,
                parcel_image_id: Uuid::nil(),
            },
            Some(&bitmap),
            &no_land,
            &store,
            &delete,
        )
        .expect_err("the delete refuses");
        assert_eq!(
            error,
            MapTileFailure::Asset(AssetFailure {
                operation: AssetOperation::DeleteTerrain,
                reason: "the test refuses this delete".to_owned(),
            })
        );

        let assets = TestAssets::new();
        *assets.refuse_parcel_store.borrow_mut() = true;
        let store = assets.store_fn();
        let delete = assets.delete_fn();
        let land = one_sale_cell(0, 0);
        let error = generate_map_tile(
            &region([256, 256], false),
            &StoredTileIds {
                terrain_image_id: Uuid::nil(),
                parcel_image_id: Uuid::nil(),
            },
            Some(&bitmap),
            &land,
            &store,
            &delete,
        )
        .expect_err("the parcel store refuses");
        assert_eq!(
            error,
            MapTileFailure::Asset(AssetFailure {
                operation: AssetOperation::StoreParcel,
                reason: "the test refuses this store".to_owned(),
            })
        );
    }

    #[test]
    fn the_scale_applies_only_above_the_legacy_edge_and_only_past_it() {
        // 1585-1604, branch by branch, each proved by the stored JPEG's
        // decoded size — the one observable the scale leaves on the asset.
        let bitmap_512 = solid(512, 512, Rgba::rgb(30, 100, 30));
        let bitmap_256 = solid(256, 256, Rgba::rgb(30, 100, 30));
        let bitmap_512x256 = solid(512, 256, Rgba::rgb(30, 100, 30));
        let cases: [([u32; 2], &Bitmap, u32, u32); 4] = [
            // A 256 region never scales, whatever the bitmap is: the outer
            // test at 1585-1587 is the region's, not the bitmap's.
            ([256, 256], &bitmap_512, 512, 512),
            // A large region scales a bitmap past the edge to it.
            ([512, 512], &bitmap_512, 256, 256),
            // A large region does not scale a bitmap the edge already carries:
            // the inner test at 1593 answers the unscaled encode (1602-1603).
            ([512, 512], &bitmap_256, 256, 256),
            // The short edge scales by the same float product: 512 by 256 at
            // scale 0.5 is 256 by 128 (1597-1598).
            ([512, 256], &bitmap_512x256, 256, 128),
        ];
        for (size, bitmap, width, height) in cases {
            let assets = TestAssets::new();
            let store = assets.store_fn();
            let delete = assets.delete_fn();
            let generated = generate_map_tile(
                &region(size, false),
                &StoredTileIds {
                    terrain_image_id: Uuid::nil(),
                    parcel_image_id: Uuid::nil(),
                },
                Some(bitmap),
                &no_land,
                &store,
                &delete,
            )
            .expect("nothing refuses");
            let asset = generated.terrain.expect("the terrain stored");
            let decoded = decode(&asset.data);
            assert_eq!(
                (decoded.width(), decoded.height()),
                (width, height),
                "region {size:?} stored a {}x{} tile",
                decoded.width(),
                decoded.height()
            );
        }
    }

    #[test]
    fn a_thin_bitmap_whose_short_edge_casts_to_zero_is_the_caught_failure() {
        // 1597-1598's `(int)` casts can truncate a thin bitmap's short edge to
        // 0 — 1024 by 1 at scale 0.25 casts to 256 by 0 — and the pin's
        // `new SKBitmap` throws there into the catch at 1632. Ferroan folds the
        // refusal into the same caught failure: no terrain, one log line's
        // worth of report, no error out of the call.
        let assets = TestAssets::new();
        let store = assets.store_fn();
        let delete = assets.delete_fn();
        let bitmap = solid(1024, 1, Rgba::rgb(30, 100, 30));
        let generated = generate_map_tile(
            &region([1024, 1024], false),
            &StoredTileIds {
                terrain_image_id: Uuid::nil(),
                parcel_image_id: Uuid::nil(),
            },
            Some(&bitmap),
            &no_land,
            &store,
            &delete,
        )
        .expect("the failure is caught, not returned");
        assert!(generated.terrain.is_none());
        assert_eq!(generated.terrain_failure, Some(TerrainFailure::Encode));
        assert_eq!(generated.terrain_image_id, Uuid::nil());
    }

    #[test]
    fn the_overlay_paints_the_sale_cell_at_the_pins_flipped_place() {
        // 1704-1708 and 1758-1763: the bitmap is the region's two sizes, and
        // land cell (x, y) paints at `x * 4`, `regionSizeY - 4 - (y * 4)` —
        // the flip that puts land row 0, the south, at the bitmap's bottom.
        // The colour is `SKColor(249, 223, 9, 192)` straight, hard-edged.
        let land = one_sale_cell(1, 1);
        let overlay = generate_overlay([16, 16], &land)
            .expect("a valid region")
            .expect("a sale");
        assert_eq!((overlay.width(), overlay.height()), (16, 16));
        for y in 0..16 {
            for x in 0..16 {
                let want = if (4..8).contains(&x) && (8..12).contains(&y) {
                    SALE_COLOUR
                } else {
                    Rgba {
                        red: 0,
                        green: 0,
                        blue: 0,
                        alpha: 0,
                    }
                };
                assert_eq!(
                    overlay.get_pixel(x, y),
                    Some(want),
                    "pixel ({x}, {y}) is not the pin's rect or its transparent ground"
                );
            }
        }
    }

    #[test]
    fn the_land_lookup_runs_in_the_pins_x_outer_order() {
        // 1717-1731: the pin's scan nests `x` outer and `y` inner (1718 and
        // 1720), so its `GetLandObject(xx, yy)` calls run x-major in metres.
        // The cells are independent and the overlay is the same either way, but
        // the callback's call order is the pin's, and this is the only thing
        // that observes it: swapping the two loops back would leave every other
        // test passing and leave `generate_overlay`'s comment false.
        let calls = std::cell::RefCell::new(Vec::new());
        let overlay = generate_overlay([16, 16], &|x: i32, y: i32| -> Option<u32> {
            calls.borrow_mut().push((x, y));
            None
        })
        .expect("a valid region");
        assert!(
            overlay.is_none(),
            "no cell carries the ForSale bit, so the pin answers null at 1736"
        );
        let mut want = Vec::new();
        for x in 0..4i32 {
            for y in 0..4i32 {
                want.push((x * LAND_UNIT, y * LAND_UNIT));
            }
        }
        assert_eq!(
            *calls.borrow(),
            want,
            "the scan's call order is not the pin's x-outer one"
        );
    }

    #[test]
    fn no_sale_cell_no_null_and_no_bit_all_answer_no_overlay() {
        // 1723's test is `land != null && (flags & ForSale) != 0`: the null an
        // empty land list answers, and a parcel without the bit, both skip.
        assert!(generate_overlay([16, 16], &no_land).unwrap().is_none());
        let not_sale = |_: i32, _: i32| Some(0);
        assert!(generate_overlay([16, 16], &not_sale).unwrap().is_none());
        let other_bits = |_: i32, _: i32| Some(1 | 2 | 8);
        assert!(generate_overlay([16, 16], &other_bits).unwrap().is_none());
    }

    #[test]
    fn an_overlay_side_the_bitmap_refuses_is_a_failure() {
        // 1741's `new SKBitmap` throws on a side that is not positive, outside
        // the encode-only catch, and the throw leaves GenerateMaptile. A uint
        // past int.MaxValue casts negative as C#'s unchecked cast does, and
        // `Bitmap::new` refuses it the same way.
        let land = one_sale_cell(0, 0);
        assert_eq!(
            generate_overlay([0, 256], &land).err(),
            Some(MapTileFailure::OverlayDimensions {
                width: 0,
                height: 256
            })
        );
        assert_eq!(
            generate_overlay([u32::MAX, 256], &land).err(),
            Some(MapTileFailure::OverlayDimensions {
                width: -1,
                height: 256
            })
        );
        assert_eq!(
            generate_overlay([5000, 256], &land).err(),
            Some(MapTileFailure::OverlayDimensions {
                width: 5000,
                height: 256
            })
        );
    }

    #[test]
    fn a_constant_bitmap_survives_the_resize_unchanged() {
        // The property the pin's cleared opaque destination would show a
        // non-normalising rescale by: a constant image is constant after the
        // scale, at the edges too.
        let colour = Rgba::rgb(30, 100, 30);
        let source = solid(16, 16, colour);
        let scaled = resize_solid(&source, 8, 8).expect("a valid target");
        assert_eq!((scaled.width(), scaled.height()), (8, 8));
        for y in 0..8 {
            for x in 0..8 {
                assert_eq!(scaled.get_pixel(x, y), Some(colour), "pixel ({x}, {y})");
            }
        }
        // An upscale of a two-step edge keeps the two steps apart: the left
        // column centres on the bright step and the right on the dark one, so
        // every channel of the left column stays above the right's. A filter
        // that mixed the axes, dropped normalisation or degenerated to a copy
        // would not.
        let mut two_tone = solid(2, 2, Rgba::rgb(0, 0, 0));
        two_tone.set_pixel(0, 0, Rgba::rgb(200, 100, 50));
        two_tone.set_pixel(0, 1, Rgba::rgb(200, 100, 50));
        let scaled = resize_solid(&two_tone, 4, 4).expect("a valid target");
        for y in 0..4 {
            let left = scaled.get_pixel(0, y).expect("in bounds");
            let right = scaled.get_pixel(3, y).expect("in bounds");
            assert!(
                left.red > right.red && left.green > right.green && left.blue > right.blue,
                "row {y} lost the step: left {left:?}, right {right:?}"
            );
            // Mitchell's negative lobe overshoots at an edge; the overshoot
            // stays inside the row's encoding budget rather than reaching the
            // opposite step.
            assert!(
                left.red as i32 - right.red as i32 > 100,
                "row {y}'s step collapsed: left {left:?}, right {right:?}"
            );
        }
    }

    #[test]
    fn the_quality_argument_reaches_the_encoder() {
        // 1793's `lossless ? 100 : 95`: the two qualities answer different
        // bytes on a bitmap with detail, so a call site that passed the wrong
        // one — or a helper that ignored its argument — is witnessed here. The
        // sites themselves are the constants at 1599/1603/1606 (terrain) and
        // 1771 (overlay).
        let mut detail = solid(64, 64, Rgba::rgb(30, 100, 30));
        for y in 0..64 {
            for x in 0..64 {
                if (x + y) % 2 == 0 {
                    detail.set_pixel(x, y, Rgba::rgb(200, 40, 90));
                }
            }
        }
        let hundred = encode_jpeg(&detail, TERRAIN_QUALITY).expect("the encode");
        let five_and_ninety = encode_jpeg(&detail, OVERLAY_QUALITY).expect("the encode");
        assert_ne!(hundred, five_and_ninety, "the quality changed nothing");
        // A constant bitmap at quality 100 decodes back to the constant: the
        // terrain tile's flat ground survives the encode the viewer reads.
        let flat = solid(16, 16, Rgba::rgb(30, 100, 30));
        let decoded = decode(&encode_jpeg(&flat, TERRAIN_QUALITY).expect("the encode"));
        for y in 0..16 {
            for x in 0..16 {
                let pixel = decoded.get_pixel(x as u32, y as u32);
                assert_eq!(
                    (pixel[0], pixel[1], pixel[2]),
                    (30, 100, 30),
                    "pixel ({x}, {y}) did not survive quality 100"
                );
            }
        }
    }

    #[test]
    fn the_jpeg_carries_the_sale_colour_premultiplied() {
        // Skia stores premultiplied and `EncodeSkBitmapToJpeg` writes those
        // stored bytes with the alpha dropped, so the overlay's sale rect —
        // `SKColor(249, 223, 9, 192)` at WorldMapModule.cs 1751 — reaches the
        // JPEG as (187, 168, 7), not as the (249, 223, 9) the paint names. The
        // measurement is docs/found/Q674.md. This runs at quality 100 because a
        // flat bitmap is lossless there, as the test above shows, so the decode
        // is the premultiplied colour exactly; the premultiply runs before the
        // encode and is the same at the overlay's 95. An encode that skipped it
        // answers (248, 223, 9) and fails here, and the recorded sale overlay
        // fails too: `every_recorded_asset_case_matches_the_pin` reads the rect's
        // colour off the pin's own decode, whose red mean is 179.6 against 247.1
        // for a straight encode and 187.1 for this one, so a dropped premultiply
        // moves it 67.5 against the 7.5 the bound admits.
        let bitmap = solid(8, 8, SALE_COLOUR);
        let decoded = decode(&encode_jpeg(&bitmap, TERRAIN_QUALITY).expect("the encode"));
        let pixel = decoded.get_pixel(3, 3);
        // The decode is the premultiplied colour to within the JPEG's own
        // round trip — (187, 168, 7) answers (187, 167, 6) at quality 100 — so
        // the bound is the row's per-channel tolerance, which a straight
        // (249, 223, 9) misses by 62 and 55 on the two channels the premultiply
        // moves.
        let premultiplied = [187u8, 168, 7];
        for channel in 0..3 {
            let got = [pixel[0], pixel[1], pixel[2]][channel];
            assert!(
                got.abs_diff(premultiplied[channel]) <= 3,
                "the sale colour encoded to ({}, {}, {}), channel {channel} is {got}, not the premultiplied {}",
                pixel[0],
                pixel[1],
                pixel[2],
                premultiplied[channel]
            );
        }
    }

    #[test]
    fn a_null_bitmap_runs_the_deletes_and_the_overlay_without_a_terrain() {
        // 1577's `if (mapbmp != null)`: the pin's own public entry never
        // reaches it with null (1542 returns first), but the private method
        // skips the terrain block and still deletes and still generates the
        // overlay. The skip is not a failure.
        let assets = TestAssets::new();
        let store = assets.store_fn();
        let delete = assets.delete_fn();
        let land = one_sale_cell(0, 0);
        let generated = generate_map_tile(
            &region([256, 256], false),
            &StoredTileIds {
                terrain_image_id: Uuid::nil(),
                parcel_image_id: Uuid::nil(),
            },
            None,
            &land,
            &store,
            &delete,
        )
        .expect("nothing refuses");
        assert!(generated.terrain.is_none());
        assert!(generated.terrain_failure.is_none());
        assert_eq!(generated.terrain_image_id, Uuid::nil());
        assert!(generated.parcel.is_some());
        assert!(
            generated.overlay_failure.is_none(),
            "the overlay stored, so nothing failed"
        );
        assert!(!generated.cached_image_cleared, "nothing was deleted");
        assert!(generated.save_settings, "the parcel stored");
    }

    #[test]
    fn an_overlay_encode_failure_is_recorded_and_not_answered_as_no_sale() {
        // 1769-1776: the encode sits inside GenerateOverlay's own catch, which
        // logs at 1775 and answers null, so GenerateMaptile's `overlay != null`
        // at 1640 stores nothing and ParcelImageID stays where the delete left
        // it — the same observable as the no-sale null at 1736.
        // `GeneratedTiles::overlay_failure` is what tells the two apart for the
        // wiring, the way `terrain_failure` does for the terrain's catch at
        // 1632. The pin's own catch is unreachable through a valid bitmap —
        // `EncodeSkBitmapToJpeg` answers null for every throw it catches at
        // 1798-1800, and this encoder answers Err for the same refusals — so
        // the witness is the mapping the store step runs over the encode's
        // answer, and the stored asset's absence alone proves neither side.
        let (data, failure) = overlay_encode_outcome(Err(TerrainFailure::Encode));
        assert!(data.is_none(), "a refused encode stores nothing");
        assert_eq!(failure, Some(OverlayFailure::Encode));
        // The empty answer the store step's own guard already refused.
        let (data, failure) = overlay_encode_outcome(Ok(Vec::new()));
        assert!(data.is_none(), "an empty encode stores nothing");
        assert_eq!(failure, Some(OverlayFailure::Encode));
        // The stored overlay: its bytes and no failure.
        let (data, failure) = overlay_encode_outcome(Ok(b"jpeg".to_vec()));
        assert_eq!(data.as_deref(), Some(&b"jpeg"[..]));
        assert_eq!(failure, None);
        // The real encoder's answer for a real overlay bitmap is the third
        // case: what `generate_map_tile`'s sale path hands the mapping.
        let bitmap = solid(16, 16, SALE_COLOUR);
        let (data, failure) = overlay_encode_outcome(encode_jpeg(&bitmap, OVERLAY_QUALITY));
        assert!(data.is_some(), "a valid overlay encodes");
        assert_eq!(failure, None);
        assert!(!data.unwrap().is_empty());
    }
}
