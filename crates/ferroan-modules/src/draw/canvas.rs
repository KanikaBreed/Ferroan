// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT

//! The bitmap `Draw` builds and the canvas it draws on.
//!
//! `VectorRenderModule.Draw` (442–453 at Pin10) allocates an
//! `SKBitmap(width, height, SKColorType.Rgba8888, SKAlphaType.Premul)`, puts an
//! `SKCanvas` on it and clears it with the colour
//! [`DrawParams::clear_color`](super::DrawParams::clear_color) gives. This is
//! that bitmap. tiny-skia's `Pixmap` is the same store — RGBA, premultiplied,
//! zero-filled on allocation — and `Pixmap::fill` is the clear.
//!
//! The drawing itself: the transform stack, the shapes, the text and the image
//! blit that `GDIDraw` (558–933) reaches for, are not here yet.

use tiny_skia::{BYTES_PER_PIXEL, Pixmap};

use super::colour::SkColor;

/// The bitmap `Draw` allocates at 442, and the clear at 445–453.
#[derive(Debug, Clone, PartialEq)]
pub struct Bitmap {
    pixmap: Pixmap,
}

impl Bitmap {
    /// A transparent-black bitmap of the given size, as `new SKBitmap(...)` at
    /// 442 leaves one before the clear.
    ///
    /// `None` is a size the rasterizer will not allocate: either edge is zero,
    /// or the product overflows. The parameter clamps keep an edge inside
    /// 1..=2048, so a bitmap built from [`DrawParams`](super::DrawParams) does
    /// not reach it.
    pub fn new(width: u32, height: u32) -> Option<Self> {
        Pixmap::new(width, height).map(|pixmap| Self { pixmap })
    }

    pub fn width(&self) -> u32 {
        self.pixmap.width()
    }

    pub fn height(&self) -> u32 {
        self.pixmap.height()
    }

    /// The bytes per row. `SKBitmap.RowBytes` for `Rgba8888` is the width times
    /// four with no padding, which is what the recording checks before it
    /// hashes the rows.
    pub fn row_bytes(&self) -> usize {
        self.width() as usize * BYTES_PER_PIXEL
    }

    /// `canvas.Clear(bgColor)` (447) or `canvas.Clear(newbg)` (452): every
    /// pixel becomes the colour, premultiplied on the way in.
    pub fn clear(&mut self, color: SkColor) {
        self.pixmap.fill(color.to_tiny_skia());
    }

    /// The raw rows in RGBA order, as `SKBitmap.Bytes` gives them and as the
    /// recording hashes.
    pub fn data(&self) -> &[u8] {
        self.pixmap.data()
    }

    /// One pixel's four premultiplied components, as `SKBitmap`'s pixel at the
    /// same coordinates reads.
    pub fn pixel(&self, x: u32, y: u32) -> Option<[u8; 4]> {
        let pixel = self.pixmap.pixel(x, y)?;
        Some([pixel.red(), pixel.green(), pixel.blue(), pixel.alpha()])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_new_bitmap_is_transparent_black_and_the_clear_replaces_every_pixel() {
        let mut bitmap = Bitmap::new(4, 3).expect("4x3 allocates");
        assert_eq!((bitmap.width(), bitmap.height()), (4, 3));
        assert_eq!(bitmap.row_bytes(), 16);
        assert_eq!(bitmap.data().len(), 48);
        assert!(bitmap.data().iter().all(|byte| *byte == 0));

        // White under an alpha of 0x80 premultiplies to 0x80 in each colour
        // channel and leaves the alpha alone.
        bitmap.clear(SkColor::from_rgba(0x80, 0xFF, 0xFF, 0xFF));
        assert_eq!(bitmap.pixel(0, 0), Some([0x80, 0x80, 0x80, 0x80]));
        assert_eq!(bitmap.pixel(3, 2), Some([0x80, 0x80, 0x80, 0x80]));
        assert!(
            bitmap
                .data()
                .chunks(4)
                .all(|p| p == [0x80, 0x80, 0x80, 0x80])
        );

        bitmap.clear(SkColor::WHITE);
        assert!(
            bitmap
                .data()
                .chunks(4)
                .all(|p| p == [0xFF, 0xFF, 0xFF, 0xFF])
        );
    }

    #[test]
    fn a_zero_edge_is_refused_rather_than_allocated() {
        assert!(Bitmap::new(0, 3).is_none());
        assert!(Bitmap::new(3, 0).is_none());
    }
}
