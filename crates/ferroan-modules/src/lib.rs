// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT

//! Map tiles and dynamic textures.
//!
//! This is the crate [section 5 item 9](../../../docs/plans/PHASE5-REGION-FEATURES.md)
//! of the Phase 5 region plan names for the map and the dynamic textures: the
//! terrain and parcel map tiles, and the vector draw list a script hands to
//! `osSetDynamicTextureData`. The other Phase 5 modules stay in the region and
//! scene crates that already hold presence, archives and status, and this row
//! adds no crate beyond it.
//!
//! [`draw`] is the vector draw list. It follows Tranquillity's
//! `Source/OpenSim.Region.CoreModules/Scripting/VectorRender/VectorRenderModule.cs`
//! at the pin in [docs/REFERENCES.md](../../../docs/REFERENCES.md). The C#
//! draws with SkiaSharp, which [D8](../../../docs/DECISIONS.md) does not allow
//! here, so the drawing is rebuilt on the crates
//! [section 5 item 1](../../../docs/plans/PHASE5-REGION-FEATURES.md) accepted:
//! `tiny-skia` for the rasterizer, `ab_glyph` for the glyphs, the J2K
//! crate for the codestream, and `image` for the body a URL image fetch returns. The accepted tolerances are the ones that plan
//! records: the comparison is the pre-encode bitmap from a compiled C# call,
//! flat fills match channel for channel, other non-text pixels pass within 2
//! per channel and fail above 2, and text pixels use the font tolerance
//! decided on 27 November 2026. Both sides name one font file: the pin's side
//! through the `[VectorRender] font_name` key, and this side's when Q603
//! (P5.61a) adds `ab_glyph`, the font crate [D187](../../../docs/DECISIONS.md)
//! names, because this crate has no font dependency yet and `Cargo.lock`
//! holds no font crate. The fixture records the family, the file the pin
//! resolved for it and that file's SHA-256, and the replay checks the family
//! and the digest rather than trusting either.
//!
//! Q602 (P5.61) lands the draw-command parameters and the bitmap they size and
//! clear. The codestream parameters and the font setting are P5.61a (Q603), the
//! asset on the face is P5.60 (Q604), the blend is P5.60b (Q606), reuse and
//! expiry are P5.62 (Q607), and the map tiles are P5.57 to P5.59 (Q672 to
//! Q675).
//!
//! Every figure in the map tile files is the pinned C#'s, including its quirks: the
//! integer division that makes the textured renderer's column and row ratios
//! 0 everywhere but the last line, the dead water-depth computation, and the
//! unchecked integer arithmetic in the shaded renderer's shadow. Where the pin
//! has no bound, [docs/LIMITS.md](../../../docs/LIMITS.md) records the
//! Ferroan bound and its id.

#![cfg_attr(test, allow(clippy::unwrap_used, clippy::expect_used, clippy::panic))]

pub mod bitmap;
pub mod colour;
pub mod draw;
pub mod dynamic_texture;
pub mod map_assets;
pub mod map_tile;
pub mod noise;
pub mod prim_pass;
pub mod shaded;
pub mod textured;

pub use bitmap::Bitmap;
pub use colour::{Hsv, Rgba, html_to_rgba};
pub use map_assets::{
    AssetDelete, AssetFailure, AssetOperation, AssetStore, GeneratedTiles, MapTileFailure,
    OverlayFailure, StoredAsset, StoredTileIds, TerrainFailure, TileRegion, encode_jpeg,
    generate_map_tile, generate_overlay,
};
pub use map_tile::{Fetch, MapColours, Terrain, TileFailure, create_map_tile};
pub use prim_pass::Prim;
pub use textured::Renderer as TexturedRenderer;
