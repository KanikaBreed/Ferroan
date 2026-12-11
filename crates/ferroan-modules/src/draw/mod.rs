// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT

//! The vector draw list a script hands to `osSetDynamicTextureData`.
//!
//! [`params`] is the extra-parameters walk of
//! `VectorRenderModule.Draw` (294–429 at Pin10): the width, the height, the
//! alpha, the background colour and the delimiter. [`canvas`] is the bitmap
//! `Draw` allocates from them (442–453) and clears. [`image`] is the
//! `Image` command: the outbound filter its URL goes through and the bounded
//! decode of the body that filter let through. The rest of `GDIDraw`
//! (558–933) — the transform stack, the shapes, the text and the blit — and
//! the font and the codestream are later rows.

mod canvas;
mod colour;
mod dotnet;
mod image;
mod named_colours;
mod params;

#[cfg(test)]
mod recordings;

pub use canvas::Bitmap;
pub use colour::SkColor;
pub use image::{Decoded, ImageError, decode, from_url};
pub use params::{DrawParams, ParamError, parse};
