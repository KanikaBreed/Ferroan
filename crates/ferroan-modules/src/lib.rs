// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT

#![cfg_attr(test, allow(clippy::unwrap_used, clippy::expect_used, clippy::panic))]

//! The region modules [PHASE5-REGION-FEATURES.md](../../../../docs/plans/PHASE5-REGION-FEATURES.md)
//! section 5 item 9 puts in one crate. It holds the legacy map tile generator
//! today: the shaded and the textured terrain renderer, the colour keys that
//! choose their colours, and the `MapImageModule` selection between them.
//!
//! A tile is a pre-encode RGBA bitmap. Storing it as a JPEG asset, deleting the
//! previous asset and writing the new ids onto the region row are
//! P5.58 (Q674), and drawing prims is P5.57a (Q673). Neither is here.
//!
//! Every figure in these files is the pinned C#'s, including its quirks: the
//! integer division that makes the textured renderer's column and row ratios
//! 0 everywhere but the last line, the dead water-depth computation, and the
//! unchecked integer arithmetic in the shaded renderer's shadow. Where the pin
//! has no bound, [docs/LIMITS.md](../../../../docs/LIMITS.md) records the
//! Ferroan bound and its id.

pub mod bitmap;
pub mod colour;
pub mod map_tile;
pub mod noise;
pub mod shaded;
pub mod textured;

pub use bitmap::Bitmap;
pub use colour::{Hsv, Rgba, html_to_rgba};
pub use map_tile::{Fetch, MapColours, Terrain, TileFailure, create_map_tile};
pub use textured::Renderer as TexturedRenderer;