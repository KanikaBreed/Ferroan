// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT

//! `SKBitmap` as far as the two map tile renderers use it: an RGBA buffer,
//! zero-filled, addressed by pixel, with no blending, no clipping and no
//! colour management.
//!
//! The pin's renderers call only `new SKBitmap(width, height)`, `SetPixel` and
//! `GetPixel` on it ([`ShadedMapTileRenderer.cs`](https://github.com/OpenSim-NGC/OpenSim-Tranquillity)
//! 132, 213, 222 and [`TexturedMapTileRenderer.cs`](https://github.com/OpenSim-NGC/OpenSim-Tranquillity)
//! 420, 436). `new SKBitmap(w, h)` allocates `w * h` RGBA pixels and zeroes
//! them, so a pixel nothing sets reads back `(0, 0, 0, 0)`. Both renderers set
//! every pixel of a well-formed tile, so the zero fill is only observable
//! through a dimension mismatch, which the pin logs and carries on with.

use crate::colour::Rgba;

/// One tile's pixels, row-major from the top left, four bytes per pixel.
#[derive(Clone, Debug, PartialEq)]
pub struct Bitmap {
    width: usize,
    height: usize,
    rgba: Vec<u8>,
}

/// The largest tile the region's own terrain can produce. `Constants.cs` 49
/// names `Constants.MaximumRegionSize` as 4096, and `Heightmap` already caps
/// its edge at the same number, so this is not a second bound on the terrain:
/// it is the bound on the bitmap the renderers allocate, which is the same
/// square. A wider request is refused before any pixel is allocated.
///
/// That square already has a limit id and a readout, and this constant
/// deliberately has no second one. `terrain.edge` is the same 4096 metres,
/// listed in `docs/LIMITS.md` and reported by `ferroan_scene`'s `check_edge`,
/// in `crates/ferroan-scene/src/height.rs` 383-395, with this value as the
/// configured edge and the side it saw as the observed one. No region can
/// outrun it: `RegionConfig` refuses a `SizeX` or `SizeY` other than 256, in
/// `crates/ferroan-region/src/config.rs` 449-455. A row of its own here would
/// count one bound twice, and the only way to reach this refusal is a caller
/// that handed `Terrain` an edge the heightmap decoder had already refused.
/// The refusal is not silent: `TileFailure::Dimensions` carries the width and
/// the height that were asked for.
pub const MAX_EDGE: i32 = 4096;

impl Bitmap {
    /// `new SKBitmap(width, height)`. A non-positive edge, or one past
    /// [`MAX_EDGE`], is `None`: Skia would allocate nothing or refuse, and the
    /// pin's own heightmap cannot ask for either.
    pub fn new(width: i32, height: i32) -> Option<Bitmap> {
        if width <= 0 || height <= 0 || width > MAX_EDGE || height > MAX_EDGE {
            return None;
        }
        let width = width as usize;
        let height = height as usize;
        Some(Bitmap {
            width,
            height,
            rgba: vec![0u8; width * height * 4],
        })
    }

    /// `mapbmp.Width`, as an `int` the way the pin reads it.
    pub fn width(&self) -> i32 {
        self.width as i32
    }

    /// `mapbmp.Height`, as an `int` the way the pin reads it.
    pub fn height(&self) -> i32 {
        self.height as i32
    }

    /// The pixels in memory order, `width * height * 4` bytes. This is what the
    /// oracle digests are taken over.
    pub fn as_bytes(&self) -> &[u8] {
        &self.rgba
    }

    /// `mapbmp.SetPixel(x, y, color)`. An index outside the bitmap is ignored,
    /// as Skia's `SetPixel` refuses the write and leaves the pixel alone; the
    /// pin's two `catch (ArgumentException)` arms exist only for that call and
    /// are unreachable on a well-formed tile, because both renderers derive
    /// every coordinate from the heightmap's own dimensions.
    pub fn set_pixel(&mut self, x: i32, y: i32, colour: Rgba) {
        let Some(offset) = self.offset(x, y) else {
            return;
        };
        self.rgba[offset] = colour.red;
        self.rgba[offset + 1] = colour.green;
        self.rgba[offset + 2] = colour.blue;
        self.rgba[offset + 3] = colour.alpha;
    }

    /// `mapbmp.GetPixel(x, y)`. `None` for an index outside the bitmap, which
    /// Skia answers by throwing; the shaded renderer's one read is guarded by
    /// the same bounds test the pin writes.
    pub fn get_pixel(&self, x: i32, y: i32) -> Option<Rgba> {
        let offset = self.offset(x, y)?;
        Some(Rgba {
            red: self.rgba[offset],
            green: self.rgba[offset + 1],
            blue: self.rgba[offset + 2],
            alpha: self.rgba[offset + 3],
        })
    }

    fn offset(&self, x: i32, y: i32) -> Option<usize> {
        if x < 0 || y < 0 || x >= self.width as i32 || y >= self.height as i32 {
            return None;
        }
        let row = y as usize;
        let column = x as usize;
        Some((row * self.width + column) * 4)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_new_bitmap_is_zero_filled_and_square_addressed() {
        let mut map = Bitmap::new(3, 2).unwrap();
        assert_eq!(map.as_bytes().len(), 3 * 2 * 4);
        assert!(map.as_bytes().iter().all(|&byte| byte == 0));
        map.set_pixel(
            2,
            1,
            Rgba {
                red: 1,
                green: 2,
                blue: 3,
                alpha: 4,
            },
        );
        assert_eq!(
            map.get_pixel(2, 1),
            Some(Rgba {
                red: 1,
                green: 2,
                blue: 3,
                alpha: 4
            })
        );
        // Row-major: the second row starts at byte 12, not at the last pixel.
        assert_eq!(
            map.get_pixel(0, 1),
            Some(Rgba {
                red: 0,
                green: 0,
                blue: 0,
                alpha: 0
            })
        );
        assert_eq!(map.as_bytes()[12..16], [0, 0, 0, 0]);
    }

    #[test]
    fn an_out_of_range_write_and_read_leave_the_bitmap_alone() {
        let mut map = Bitmap::new(2, 2).unwrap();
        map.set_pixel(
            2,
            0,
            Rgba {
                red: 9,
                green: 9,
                blue: 9,
                alpha: 9,
            },
        );
        map.set_pixel(
            -1,
            0,
            Rgba {
                red: 9,
                green: 9,
                blue: 9,
                alpha: 9,
            },
        );
        map.set_pixel(
            0,
            2,
            Rgba {
                red: 9,
                green: 9,
                blue: 9,
                alpha: 9,
            },
        );
        assert_eq!(map.as_bytes(), [0u8; 16]);
        assert_eq!(map.get_pixel(2, 0), None);
        assert_eq!(map.get_pixel(0, -1), None);
    }

    #[test]
    fn the_bound_is_inclusive_and_an_edge_past_it_is_refused() {
        assert!(Bitmap::new(0, 8).is_none());
        assert!(Bitmap::new(8, 0).is_none());
        assert!(Bitmap::new(-8, 8).is_none());
        assert!(Bitmap::new(MAX_EDGE + 1, 8).is_none());
        assert!(Bitmap::new(8, MAX_EDGE + 1).is_none());
        // The bound is inclusive at MAX_EDGE and is a bound on each side, so
        // the two are proved a side at a time. `Bitmap::new` zeroes
        // `width * height * 4` bytes and the square case would hold a 64 MiB
        // buffer to say what a 4096 x 1 and a 1 x 4096 one say for 32 KiB
        // between them. No mutant is lost: a guard that refuses the edge itself
        // (`>=` for `>`) fails both, and a guard that bounded the area instead
        // of each side is already failed by the two refusals above.
        assert!(Bitmap::new(MAX_EDGE, 1).is_some());
        assert!(Bitmap::new(1, MAX_EDGE).is_some());
    }
}
