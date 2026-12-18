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
//   Source/OpenSim.Region.CoreModules/World/Terrain/FileLoaders/GenericSystemDrawing.cs
//     (LoadStream 102-110, LoadBitmap 112-130, CreateGrayscaleBitmapFromMap 269-304)
//   Source/OpenSim.Region.CoreModules/World/Terrain/FileLoaders/TIFF.cs
//     (the class 38-91, SaveStream 59-68)
//   Source/OpenSim.Region.CoreModules/World/Terrain/FileLoaders/JPEG.cs
//     (LoadStream 52-55, SaveStream 73-82, CreateBitmapFromMap 187-216)
//   Source/OpenSim.Region.CoreModules/World/Terrain/FileLoaders/BMP.cs
//     (the class 39-99, SaveStream 70-79)
//   Source/OpenSim.Region.CoreModules/World/Terrain/FileLoaders/GIF.cs
//     (the class 38-88, SaveStream 63-72)
//   Source/OpenSim.Region.CoreModules/World/Terrain/FileLoaders/PNG.cs
//     (the class 37-88, SaveStream 63-72)
//   Source/OpenSim.Region.CoreModules/World/Terrain/TerrainModule.cs
//     (the loader table 739-745, LoadFromStream 450-478)
//   Source/OpenSim.Framework/TerrainData.cs (the constructor 482-497, the indexer 99-112)
//   OpenSim-NGC/OpenSim-Tranquillity @ 7dbaf74dd6d4c520d31875b7e37a31fade29323a
// Ferroan changes: Copyright (c) 2026 Ferroan contributors,
// SPDX-License-Identifier: MIT

//! The terrain image loaders: JPEG and TIFF (Q730, P5.18n), BMP, PNG and GIF
//! (Q729, P5.18m).
//!
//! The pin registers seven extensions here and none of them is a format of its
//! own. `TerrainModule.InstallDefaultEffects` (735–745) puts one `JPEG`
//! instance at `.jpg` and the same instance at `.jpeg`, one `TIFF` at `.tif`
//! and the same at `.tiff`, one `BMP` at `.bmp`, one `PNG` at `.png` and one
//! `GIF` at `.gif`, and all five loaders derive from `GenericSystemDrawing`.
//!
//! What each one does, and what this module ports:
//!
//! * **A `.tif` load is not a TIFF load.** `TIFF` overrides only the save side
//!   (`TIFF.cs` 40–68) and inherits `GenericSystemDrawing.LoadStream`
//!   (102–110), which decodes with `SKBitmap.Decode`. The Skia the pin builds
//!   against carries no TIFF codec — [D187](../../../docs/DECISIONS.md)
//!   measured `SkiaSharp.NativeAssets.Linux` 4.157.0's `libSkiaSharp.so` and
//!   found no `SkTiffCodec` — so a conformant TIFF body answers null and the
//!   load throws `IOException("Failed to decode image from stream")`. What
//!   loads under a `.tif` name is the PNG the pin's own saver wrote.
//!   [`load_terrain_image`] decodes the six formats that measurement put in the
//!   pin's set: PNG, JPEG, WebP, GIF, BMP and ICO, each one decoded by D187's
//!   probe over a committed 2×2 body, and no more.
//!
//!   The set is worth stating as formats and not as the symbol names
//!   `libSkiaSharp.so` carries, because the two do not line up and a reader
//!   matching them up gets it wrong in both directions. GIF arrives through
//!   `SkWuffsCodec`'s `wuffs_gif__decoder` and not through a `SkGifCodec`, which
//!   the asset does not carry; and `SkWbmpCodec` *is* compiled in, with
//!   `MakeFromStream`, `onGetScanlines` and `conversionSupported` all present,
//!   yet the pin's own call answered null for 6,198 hand-built WBMP bodies. So
//!   `image` 0.25's feature list — `bmp`, `gif`, `ico`, `jpeg`, `png`, `webp`,
//!   the same six `crates/ferroan-modules` carries — has no WBMP decoder because
//!   the pin decodes no WBMP, and that is agreement and not a gap. D187 measured
//!   the set against `SKImage.FromEncodedData`, the same codec registry
//!   `SKBitmap.Decode` reads.
//! * **A `.tif` save is a PNG save.** `TIFF.SaveStream` (59–68) encodes
//!   `CreateGrayscaleBitmapFromMap` as `SKEncodedImageFormat.Png` at quality
//!   100, because SkiaSharp carries no TIFF encoder. [`save_terrain_image`]
//!   writes the same grayscale bitmap as PNG. The bytes are not the pin's
//!   bytes: a PNG's payload depends on the deflate implementation and the
//!   filter choice, and this repository has no Skia. What is proved is the
//!   bitmap — [`save_terrain_image`] and the pin answer the same pixels for
//!   the same map — and that the pin's own loader reads a file either wrote
//!   back to the same heightmap. [D263](../../../docs/DECISIONS.md) records
//!   the divergence.
//! * **A `.jpg` save needs a file neither pin ships.**
//!   `JPEG.CreateBitmapFromMap` (187–216) decodes `defaultstripe.png` from the
//!   process working directory to get its palette, and that file is in neither
//!   pin's tree: it is absent at Pin10 `7dbaf74dd6` and at Pin9
//!   `41f18f983b` alike. `SKBitmap.Decode` answers null for a file that is not
//!   there, and `gradientmapLd.Height` at 195 throws
//!   `NullReferenceException`, so the pin's JPEG terrain save is dead at both
//!   and the oracle measures that throw. [TB391](../../../docs/TRANQUILLITY_BUGS.md)
//!   files it. [`save_terrain_jpeg`] supplies the palette from the historical
//!   `bin/defaultstripe.png`, recovered byte-identical from this repository's
//!   own object store, and [D263](../../../docs/DECISIONS.md) records that the
//!   pin throws where Ferroan writes.
//! * **A `.jpg` load is save-only.** `JPEG.LoadStream` (52–55) throws
//!   `NotImplementedException`, which `TerrainModule.LoadFromStream` catches at
//!   465 and turns into the `TerrainException` at 468, after logging 467.
//!   [`load_terrain_jpeg`] is that refusal, and the loader table's row that
//!   waits on it is P5.18i (Q733).
//! * **The three loaders at 741–743 are the save side of this module's second
//!   row** (Q729, P5.18m), and all three inherit the load path above unchanged:
//!   [`is_bmp_name`], [`is_png_name`] and [`is_gif_name`] are the table's three
//!   extensions, [`load_terrain_image`] answers their loads, and the savers are
//!   [`save_terrain_bmp`], [`save_terrain_png`] and [`save_terrain_gif`].
//!   [`save_terrain_gif`] is a PNG save at the pin, not a GIF: SkiaSharp
//!   carries no GIF encoder, `GIF.cs` 36 says so and 67 encodes
//!   `SKEncodedImageFormat.Png`, and the recording's GIF, PNG and TIFF saves
//!   carry one sha between them. [`save_terrain_bmp`] is the one the pin cannot
//!   perform at all: its Skia carries no BMP encoder either — the oracle's
//!   `encode probe` measures `Bmp null` beside `Png`, `Jpeg` and `Webp` writing bodies —
//!   so `BMP.SaveStream` throws `NullReferenceException` for every map
//!   ([TB393](../../../docs/TRANQUILLITY_BUGS.md)) and Ferroan writes the BMP
//!   instead, the bytes committed once as `fixtures/terrain-image/bmp-ferroan-save.bmp`
//!   — written by the standalone generator `cargo xtask terrain-image
//!   write-bmp` (`xtask/src/terrain_image_bmp.rs`), not by the encoder under
//!   test, so the byte comparison has an independent reference — and read back
//!   by the pin's own BMP decoder to the channel the pin's loaders
//!   make from its PNG save ([D267](../../../docs/DECISIONS.md)). The GIF and
//!   PNG bytes are not the pin's for the reason D263 gives; the BMP body has no
//!   pin bytes to differ from, and what is compared is the bitmap
//!   ([`grayscale_rgba`] against the pin's own `CreateGrayscaleBitmapFromMap`)
//!   and the read-back.
//! * **The load answers a channel, and a translucent one goes through a round
//!   trip first.** `LoadBitmap` (112–130) flips the row, weighs
//!   `0.299 R + 0.587 G + 0.114 B` over 255 and scales by 128. Skia stores a
//!   decoded bitmap premultiplied and `GetPixel` answers unpremultiplied, so on a
//!   translucent body the colour it weighs has been through a lossy round trip;
//!   [`read_channels`] puts that back with the rule measured against all 256
//!   pixels the fixture records, and the residual is six cells of one channel
//!   step. [D263](../../../docs/DECISIONS.md) records it.
//!
//! The loader table itself, `LoadFromStream`'s `Merge` and `SaveToStream`'s
//! `SupportedHeight > MaxHeight()` gate are P5.18i (Q733), and the download and
//! upload that feed these bytes are P5.18e (Q737) and P5.18g (Q738). Nothing
//! here calls them and nothing here is called by production yet, as
//! [`crate::raw32::load_raw32_section`] is not.

use std::io::Cursor;

use ferroan_diag::{Kind, TERRAIN_IMAGE_BYTES, TERRAIN_IMAGE_EDGE, refuse};
use image::{
    DynamicImage, ExtendedColorType, ImageBuffer, ImageEncoder, ImageFormat, ImageReader, Limits,
    Rgba, codecs::bmp::BmpEncoder, codecs::jpeg::JpegEncoder,
};

use crate::error::TerrainError;
use crate::height::{Heightmap, MAX_EDGE};

/// The route name a terrain image refusal readout carries.
const ROUTE: &str = "terrain.image";

/// The most bytes one terrain image body may hold (`terrain.image-bytes`).
///
/// The pin bounds nothing: `LoadFromStream` (440–478) hands the stream it was
/// given to the loader, and the loader hands it to `SKBitmap.Decode`. The value
/// is the 16 MiB [asset.remote-body](../../../docs/limits/asset.remote-body.md)
/// and [modules.image-fetched-bytes](../../../docs/limits/modules.image-fetched-bytes.md)
/// give, the other two bodies this repository reads from outside.
pub const IMAGE_BYTES: usize = 16 * 1024 * 1024;

/// The largest edge a decoded terrain image may have (`terrain.image-edge`).
///
/// 4096 is `Constants.MaximumRegionSize`, the side `terrain.edge` gives the
/// heightmap itself. The lower bound is 16, `Constants.TerrainPatchSize`:
/// `TerrainData` sizes its taint array `SizeX / 16 * SizeY / 16` bits
/// (`TerrainData.cs` 486–493) and `TerrainTaintsArray.calclen` answers zero
/// words for zero bits, so the pin's own indexer throws
/// `IndexOutOfRangeException` on the first cell of an image either edge under
/// 16. A side that is not a multiple of 16 is accepted, as the pin accepts it.
pub const MAX_IMAGE_EDGE: i32 = MAX_EDGE;

/// The smallest edge a decoded terrain image may have (`terrain.image-edge`).
pub const MIN_IMAGE_EDGE: i32 = 16;

/// `GenericSystemDrawing.CreateGrayscaleBitmapFromMap`'s palette size (273).
const GRAY_PALETTE: i32 = 256;

/// `JPEG.CreateBitmapFromMap`'s divisor (211): "512 is the largest possible
/// height before colours clamp". The palette it indexes has 512 rows, the
/// height of the `defaultstripe.png` the file names, so one row is one metre.
const JPEG_HEIGHT_CLAMP: f32 = 512.0;

/// `GenericSystemDrawing.LoadBitmap`'s scale (125): brightness runs 0..1 and
/// the height is `brightness * 128`.
const LOAD_SCALE: f32 = 128.0;

/// `JPEG.SaveStream`'s quality (79): `new SKJpegEncoderOptions(90)`.
pub const JPEG_QUALITY: u8 = 90;

/// `TIFF.SaveStream`'s quality (63): `bitmap.Encode(SKEncodedImageFormat.Png,
/// 100)`.
const PNG_QUALITY: u8 = 100;

/// The loader table's JPEG entries: `m_loaders[".jpg"]` and `m_loaders[".jpeg"]`
/// are one `JPEG` instance (`TerrainModule.cs` 739–740).
///
/// The pin matches with `String.EndsWith`, which is culture-sensitive; Ferroan
/// matches the suffix ordinally and refuses a name that matches only through an
/// ICU ignorable code point, as [`crate::raw32::is_raw32_name`] does for
/// `.r32` (TB214, D153).
pub fn is_jpeg_name(filename: &str) -> bool {
    filename.ends_with(".jpg") || filename.ends_with(".jpeg")
}

/// The loader table's TIFF entries: `m_loaders[".tif"]` and `m_loaders[".tiff"]`
/// are one `TIFF` instance (`TerrainModule.cs` 744–745). Ordinal, as
/// [`is_jpeg_name`] is.
pub fn is_tiff_name(filename: &str) -> bool {
    filename.ends_with(".tif") || filename.ends_with(".tiff")
}

/// The loader table's BMP entry: `m_loaders[".bmp"]` is one `BMP` instance
/// (`TerrainModule.cs` 741). Ordinal, as [`is_jpeg_name`] is.
pub fn is_bmp_name(filename: &str) -> bool {
    filename.ends_with(".bmp")
}

/// The loader table's PNG entry: `m_loaders[".png"]` is one `PNG` instance
/// (`TerrainModule.cs` 742). Ordinal, as [`is_jpeg_name`] is.
pub fn is_png_name(filename: &str) -> bool {
    filename.ends_with(".png")
}

/// The loader table's GIF entry: `m_loaders[".gif"]` is one `GIF` instance
/// (`TerrainModule.cs` 743). Ordinal, as [`is_jpeg_name`] is.
pub fn is_gif_name(filename: &str) -> bool {
    filename.ends_with(".gif")
}

/// `GenericSystemDrawing.LoadStream` (102–110) over `LoadBitmap` (112–130).
///
/// The body is refused past [`IMAGE_BYTES`] before a pixel is allocated and
/// the decoded edge past [`MAX_IMAGE_EDGE`] or under [`MIN_IMAGE_EDGE`] before
/// the cell buffer is; both report through `terrain.image-bytes` and
/// `terrain.image-edge`. A body no codec in the set reads answers
/// [`TerrainError::ImageDecode`], which is the pin's
/// `IOException("Failed to decode image from stream")`.
///
/// The cells are `brightness * 128` with the row flipped, `y` counting from the
/// bottom of the image as `LoadBitmap`'s `bitmap.Height - y - 1` does, and the
/// brightness is the pin's `(0.299 R + 0.587 G + 0.114 B) / 255` over the three
/// colour channels of the pixel `GetPixel` returns. Alpha is never weighed, but
/// it is not ignored: Skia stores a decoded bitmap premultiplied and `GetPixel`
/// answers unpremultiplied, so a translucent pixel's colour has been through a
/// lossy round trip before `LoadBitmap` sees it, and [`read_channels`] puts
/// that round trip back. For an opaque body it is the identity.
///
/// The channel the pin builds starts at zero, because `TerrainChannel(w, h)`
/// reaches `TerrainData(int, int, int)`, which calls `ClearLand(0f)`
/// (`TerrainData.cs` 496); every cell is then overwritten, so the base never
/// shows. Ferroan's [`Heightmap`] starts untainted where the pin's channel
/// comes out tainted, the difference [`crate::height`]'s `taint_patch`
/// documents and [`crate::raw32::load_raw32`] shares.
pub fn load_terrain_image(bytes: &[u8]) -> Result<Heightmap, TerrainError> {
    if bytes.len() > IMAGE_BYTES {
        refuse(
            TERRAIN_IMAGE_BYTES,
            Kind::Hard,
            IMAGE_BYTES as u64,
            bytes.len() as u64,
            ROUTE,
        );
        return Err(TerrainError::ImageDecode);
    }
    let (width, height) = probe(bytes)?;
    check_image_edge(width, height)?;
    let decoded = decode(bytes, width, height)?;
    // `check_image_edge` has put both edges inside `MIN_IMAGE_EDGE..=
    // MAX_IMAGE_EDGE`, so neither conversion can fail and the error arm carries
    // the bound's own error rather than a new one.
    let width_us = usize::try_from(width).map_err(|_| TerrainError::Image)?;
    let height_us = usize::try_from(height).map_err(|_| TerrainError::Image)?;
    let mut cells = vec![0.0f32; width_us.checked_mul(height_us).ok_or(TerrainError::Image)?];
    for y in 0..height_us {
        // `LoadBitmap` reads `bitmap.Height - y - 1`, so cell row 0 is the
        // image's last row.
        let row = height_us - 1 - y;
        for x in 0..width_us {
            let pixel = (row * width_us + x) * 4;
            let (red, green, blue) = read_channels(
                decoded[pixel],
                decoded[pixel + 1],
                decoded[pixel + 2],
                decoded[pixel + 3],
            );
            let brightness = (LUMA_RED * red + LUMA_GREEN * green + LUMA_BLUE * blue) / 255.0;
            cells[y * width_us + x] = brightness * LOAD_SCALE;
        }
    }
    Ok(Heightmap::from_cells(width, height, cells))
}

/// `0.299f`, `0.587f` and `0.114f` of `GenericSystemDrawing.LoadBitmap` 124,
/// as the single-precision literals the C# writes.
const LUMA_RED: f32 = 0.299;
const LUMA_GREEN: f32 = 0.587;
const LUMA_BLUE: f32 = 0.114;

/// `JPEG.LoadStream` (52–55), which throws `NotImplementedException`, and what
/// `TerrainModule.LoadFromStream` makes of that throw at 465–468.
///
/// The pin logs `Unable to load heightmap, the JPEG parser does not support
/// file loading. (May be save only)` at 467 and throws
/// `TerrainException("unable to load heightmap: parser JPEG does not support
/// loading")` at 468, the message interpolating the loader's `ToString()`,
/// which `JPEG` overrides to `"JPEG"` (176–179). The error this answers with is
/// the loader's own refusal and not the module's wrap: that `TerrainException`
/// text belongs to `LoadFromStream`, whose loader table is P5.18i (Q733), so
/// nothing here interpolates a loader name and the fixture's two rows are
/// kept apart for the same reason — `load JPEG pin-save` names
/// `NotImplementedException` and `module load .jpg` names the wrap. The body is
/// never read: the throw is the first statement of the method, so a caller
/// cannot tell a JPEG from a text file and this function takes no bytes to
/// refuse. The argument is kept so the call site reads as the pin's does and a
/// future caller cannot pass the body somewhere it is decoded.
pub fn load_terrain_jpeg(_bytes: &[u8]) -> Result<Heightmap, TerrainError> {
    Err(TerrainError::JpegLoadUnsupported)
}

/// `TIFF.SaveStream` (59–68) over `CreateGrayscaleBitmapFromMap`
/// (`GenericSystemDrawing.cs` 269–304): the grayscale bitmap, encoded as PNG.
///
/// The bitmap is `map.Width` by `map.Height`, every cell's colour is
/// `(i, i, i, 255)` for `i` the cell's height doubled and truncated, clamped to
/// 0..=255, and the row is written at `map.Height - y - 1`. The PNG carries
/// those pixels; the encoder is this repository's, not Skia's, so the bytes are
/// not the pin's (D263).
pub fn save_terrain_image(map: &Heightmap) -> Result<Vec<u8>, TerrainError> {
    let (width, height, rgba) = grayscale_rgba(map)?;
    let image = ImageBuffer::<Rgba<u8>, Vec<u8>>::from_raw(width, height, rgba)
        .ok_or(TerrainError::Image)?;
    encode(
        DynamicImage::ImageRgba8(image),
        ImageFormat::Png,
        PNG_QUALITY,
    )
}

/// `GIF.SaveStream` (`FileLoaders/GIF.cs` 63–72) over
/// `CreateGrayscaleBitmapFromMap`: the grayscale bitmap, encoded as **PNG**.
///
/// SkiaSharp carries no GIF encoder, so the pin's own save is a PNG save under
/// a `.gif` name: `GIF.cs` 36 says so ("SkiaSharp does not support GIF
/// encoding, so PNG is used as the fallback format") and 67 encodes
/// `SKEncodedImageFormat.Png` at quality 100, the same call `PNG.SaveStream`
/// (63–72) and `TIFF.SaveStream` (59–68) make. The recording's `save GIF
/// ladder` line is what measures that the pin's three savers write one body.
///
/// The bytes are therefore not GIF and not the pin's: this repository encodes
/// the same bitmap with its own `image` crate, and what is compared with the
/// pin is the bitmap the two build and the pixels the file decodes to (D263).
pub fn save_terrain_gif(map: &Heightmap) -> Result<Vec<u8>, TerrainError> {
    save_terrain_image(map)
}

/// `PNG.SaveStream` (`FileLoaders/PNG.cs` 63–72) over
/// `CreateGrayscaleBitmapFromMap`: the grayscale bitmap, encoded as PNG at
/// quality 100 — the same operation `GIF.SaveStream` falls back to and
/// `TIFF.SaveStream` performs, so [`save_terrain_image`] is the body of all
/// three and the recording's `save PNG ladder` line ties this save to the pin.
///
/// The bytes are not the pin's (D263): the encoder is this repository's and
/// not Skia's, and what is compared is the bitmap and the pixels.
pub fn save_terrain_png(map: &Heightmap) -> Result<Vec<u8>, TerrainError> {
    save_terrain_image(map)
}

/// `BMP.SaveStream` (`FileLoaders/BMP.cs` 70–79) over
/// `CreateGrayscaleBitmapFromMap`: the grayscale bitmap, encoded as BMP.
///
/// Unlike the GIF and PNG savers this one writes its own format —
/// `SKEncodedImageFormat.Bmp` at quality 100 (BMP.cs 74) — and a BMP body is
/// raw pixels behind a header, so the bytes are what gets committed and what
/// gets held. The pin cannot write them: its Skia carries no BMP encoder,
/// `Encode` answers null and `data.SaveTo` throws `NullReferenceException`
/// for every map (TB393), so no pin-written body exists and there are no pin
/// bytes for a byte comparison to differ from. Ferroan writes the BMP instead
/// (D267):
/// `a_bmp_save_writes_the_bytes_committed_once_and_the_pins_loader_reads_them`
/// holds this function's output byte for byte against the body committed once
/// as `fixtures/terrain-image/bmp-ferroan-save.bmp`, and the comparison with
/// the pin is that the pin's own BMP decoder — which exists although its
/// encoder does not — reads those bytes back to the recorded channel and the
/// pixel digest the pin's loaders make from its PNG save. The committed body
/// is not this function's output: the first-pass review of the row found that
/// presentation circular — the expected bytes coming from the code under test —
/// and the body is written by the standalone generator
/// `cargo xtask terrain-image write-bmp` (`xtask/src/terrain_image_bmp.rs`),
/// which shares no code with this function or the `image` crate's encoder, so
/// the byte-for-byte comparison is the encoder against an independent writer
/// of the same format rather than a snapshot of itself.
pub fn save_terrain_bmp(map: &Heightmap) -> Result<Vec<u8>, TerrainError> {
    let (width, height, rgba) = grayscale_rgba(map)?;
    // The bitmap every cell of which is opaque (`CreateGrayscaleBitmapFromMap`
    // writes `grays[colorindex]`, and the palette at 277–283 is built with an
    // alpha of 255), so the body carries the three colour channels and the
    // alpha channel has nothing to say. The pin's body decoded to nothing,
    // its save writing no body at all (TB393); the `decode BMP ferroan-save`
    // line is what shows what the pin's decoder reads from these bytes.
    let mut rgb = Vec::with_capacity(rgba.len() / 4 * 3);
    // A decoded or built RGBA buffer is always a whole number of pixels, so
    // `as_chunks` leaves no remainder.
    for pixel in rgba.as_chunks::<4>().0 {
        rgb.extend_from_slice(&pixel[..3]);
    }
    let mut out = Vec::new();
    BmpEncoder::new(&mut out)
        .encode(&rgb, width, height, ExtendedColorType::Rgb8)
        .map_err(|error| TerrainError::ImageEncode(error.to_string()))?;
    Ok(out)
}

/// The bitmap `CreateGrayscaleBitmapFromMap` (`GenericSystemDrawing.cs`
/// 269–304) builds for `map`: its width, its height and its RGBA pixels in
/// top-to-bottom row major order, which is the order the pin's `SetPixel(x,
/// map.Height - y - 1, ...)` at 300 writes and the order the savers encode.
///
/// Every cell's colour is `(i, i, i, 255)` for `i` the cell's height doubled
/// and truncated ([`grayscale_index`]), clamped to 0..=255. Split from the
/// savers so the encoders stay out of the comparison: the pixels are the pin's
/// to answer and, for the PNG-encoding savers, the bytes are not (D263).
fn grayscale_rgba(map: &Heightmap) -> Result<(u32, u32, Vec<u8>), TerrainError> {
    let width = map.width();
    let height = map.height();
    if width <= 0 || height <= 0 {
        return Err(TerrainError::Image);
    }
    let width_us = usize::try_from(width).map_err(|_| TerrainError::Image)?;
    let height_us = usize::try_from(height).map_err(|_| TerrainError::Image)?;
    let count = width_us.checked_mul(height_us).ok_or(TerrainError::Image)?;
    let cells = map.cells();
    let mut rgba = vec![0u8; count.checked_mul(4).ok_or(TerrainError::Image)?];
    for y in 0..height_us {
        let row = height_us - 1 - y;
        for x in 0..width_us {
            let gray = grayscale_index(cell(cells, width_us, x, y));
            let pixel = (row * width_us + x) * 4;
            rgba[pixel] = gray;
            rgba[pixel + 1] = gray;
            rgba[pixel + 2] = gray;
            rgba[pixel + 3] = 255;
        }
    }
    Ok((width_us as u32, height_us as u32, rgba))
}

/// The stripe `JPEG.CreateBitmapFromMap` (193) decodes from the process working
/// directory: `defaultstripe.png`, one pixel wide and 512 rows, whose row `i` is
/// the palette entry `colours[i]` (202) and whose height is `pallete` (195).
///
/// **The pin does not ship it.** The file is in neither pin's tree, absent at
/// Pin10 `7dbaf74dd6` and at Pin9 `41f18f983b` alike, so `SKBitmap.Decode`
/// answers null and `gradientmapLd.Height` at 195 throws
/// `NullReferenceException` for every input: the pin's JPEG terrain save is dead
/// at both revisions, and the oracle measures that throw (TB391). These bytes
/// are the historical `bin/defaultstripe.png`, recovered byte-identical from
/// this repository's own object store as git blob
/// `9db19c84bee5371f6027b81cfcb3db6519ef7a8f`, 887 bytes, SHA-256
/// `bcf0812aba3d923dd27cbda3fe0379790e33a29c93902eaccae606fd260b3fbf`, added by
/// `ef494fdf9c` (2007-06-17) and deleted by `6921f5742f` (2026-01-17). The
/// checkout the pin is read from is shallow and grafted at the pin, so that
/// deletion's ancestry past the graft is not determinable there; what is measured
/// is the file's absence from both trees and the blob's identity.
///
/// The same file is committed as
/// `fixtures/terrain-image/defaultstripe.png`, which the oracle places in its
/// working directory to measure the pin's save with the asset present, and which
/// the library embeds here so that the two read one copy (D263).
const STRIPE_PNG: &[u8] = include_bytes!("../../../fixtures/terrain-image/defaultstripe.png");

/// `JPEG.CreateBitmapFromMap`'s palette: the stripe's rows as the `SKColor[]`
/// 198–203 fills from `GetPixel(0, i)`, each carrying the opaque alpha an RGB
/// PNG decodes to.
fn jpeg_palette() -> Result<Vec<[u8; 4]>, TerrainError> {
    let reader = ImageReader::new(Cursor::new(STRIPE_PNG))
        .with_guessed_format()
        .map_err(|error| TerrainError::ImageEncode(error.to_string()))?;
    let rgba = reader
        .decode()
        .map_err(|error| TerrainError::ImageEncode(error.to_string()))?
        .to_rgba8();
    let raw = rgba.as_raw();
    if raw.is_empty() || raw.len() % 4 != 0 {
        return Err(TerrainError::ImageEncode(format!(
            "stripe is {} bytes, not a whole number of pixels",
            raw.len()
        )));
    }
    // One pixel wide, so row `y` is the pixel `GetPixel(0, y)` returns. The
    // length check above leaves `as_chunks` no remainder to drop.
    Ok(raw
        .as_chunks::<4>()
        .0
        .iter()
        .map(|pixel| [pixel[0], pixel[1], pixel[2], pixel[3]])
        .collect())
}

/// `CreateBitmapFromMap` 211's index:
/// `(int)(Math.Max(Math.Min(1.0, map[x, y] / 512.0), 0.0) * (pallete - 1))`.
///
/// The clamp runs on the ratio and before the multiply, so an index is always
/// inside `0..=pallete - 1`. The comment at 210 says 512 is the largest height
/// before the colours clamp, and `pallete` is the stripe's 512 rows, so one row
/// is one metre.
///
/// Both infinities clamp as the pin's do, to the upper and the lower end. A NaN
/// cell does not: C#'s `Math.Min` and `Math.Max` both answer NaN when either
/// argument is, so NaN reaches `(int)`, `cvttsd2si` answers `int.MinValue` and
/// `colours[int.MinValue]` throws `IndexOutOfRangeException`. Ferroan refuses
/// that cell instead of indexing with it, which is the documented divergence
/// (TB391, D263).
fn stripe_index(height: f32, palette: usize) -> Result<usize, TerrainError> {
    if height.is_nan() {
        return Err(TerrainError::Image);
    }
    // An empty palette has no last row to index. The stripe is 512 rows, so this
    // arm carries the bound and is not a second failure.
    let last = palette.checked_sub(1).ok_or(TerrainError::Image)?;
    let ratio = f64::from(height) / f64::from(JPEG_HEIGHT_CLAMP);
    // `clamp` answers NaN for NaN, and the guard above has refused that cell.
    let clamped = ratio.clamp(0.0, 1.0);
    // `clamped` is inside 0.0..=1.0 and `last` is the palette's last row, so the
    // product cannot leave 0.0..=last and the cast truncates toward zero as
    // C#'s does.
    Ok((clamped * f64::from(last as u32)) as usize)
}

/// `JPEG.SaveStream` (73–82) over `JPEG.CreateBitmapFromMap` (187–216): the
/// stripe-palette bitmap, encoded as JPEG at [`JPEG_QUALITY`].
///
/// This is the save the pin cannot perform at either revision, because the
/// stripe it decodes is in neither tree ([STRIPE_PNG], TB391). Ferroan supplies
/// the recovered stripe, so what is compared with the pin is the bitmap: the
/// oracle runs the pin's own `CreateBitmapFromMap` with the same stripe in its
/// working directory and records the pixels it wrote, and this function answers
/// the same pixels for the same map. The encoded bytes are not the pin's, the
/// encoder being this repository's and not Skia's (D263).
pub fn save_terrain_jpeg(map: &Heightmap) -> Result<Vec<u8>, TerrainError> {
    let (width, height, rgba) = jpeg_bitmap(map)?;
    let image = ImageBuffer::<Rgba<u8>, Vec<u8>>::from_raw(width, height, rgba)
        .ok_or(TerrainError::Image)?;
    encode(
        DynamicImage::ImageRgba8(image),
        ImageFormat::Jpeg,
        JPEG_QUALITY,
    )
}

/// The bitmap `JPEG.CreateBitmapFromMap` (187–216) builds: its width, its
/// height and its RGBA pixels in top-to-bottom row major order, which is the
/// order `GetPixel(x, y)` walks and the order the oracle digests.
///
/// Split from [`save_terrain_jpeg`] so the encoder stays out of the comparison:
/// the pixels are the pin's to answer and the bytes are not (D263).
fn jpeg_bitmap(map: &Heightmap) -> Result<(u32, u32, Vec<u8>), TerrainError> {
    let palette = jpeg_palette()?;
    if palette.is_empty() {
        return Err(TerrainError::ImageEncode(
            "the stripe carries no rows".to_string(),
        ));
    }
    let width = map.width();
    let height = map.height();
    if width <= 0 || height <= 0 {
        return Err(TerrainError::Image);
    }
    let width_us = usize::try_from(width).map_err(|_| TerrainError::Image)?;
    let height_us = usize::try_from(height).map_err(|_| TerrainError::Image)?;
    let count = width_us.checked_mul(height_us).ok_or(TerrainError::Image)?;
    let cells = map.cells();
    let mut rgba = vec![0u8; count.checked_mul(4).ok_or(TerrainError::Image)?];
    for y in 0..height_us {
        // `CreateBitmapFromMap` writes at `map.Height - y - 1`, as the
        // grayscale builder at `GenericSystemDrawing.cs` 300 does.
        let row = height_us - 1 - y;
        for x in 0..width_us {
            let index = stripe_index(cell(cells, width_us, x, y), palette.len())?;
            let pixel = (row * width_us + x) * 4;
            rgba[pixel..pixel + 4].copy_from_slice(&palette[index]);
        }
    }
    Ok((width_us as u32, height_us as u32, rgba))
}

/// One cell of the map, out of range reading the default height. The pin's
/// indexer has no such case: `CreateGrayscaleBitmapFromMap` walks
/// `map.Width` by `map.Height` and `TerrainData`'s array is exactly that size.
fn cell(cells: &[f32], width: usize, x: usize, y: usize) -> f32 {
    let index = y * width + x;
    cells.get(index).copied().unwrap_or(0.0)
}

/// `CreateGrayscaleBitmapFromMap` 292–298: `int colorindex = (int)map[x, y] * 2`
/// then the clamp.
///
/// The cast is C#'s, not Rust's. `(int)` on a float compiles to `cvttsd2si`,
/// which answers the integer indefinite value for a value the destination
/// cannot hold, NaN and both infinities included, and the `* 2` that follows is
/// unchecked, so it wraps. Rust's `as` saturates instead and would send an
/// infinity to the upper clamp where the pin sends it to the lower one, so the
/// two are written out here rather than left to the language.
fn grayscale_index(height: f32) -> u8 {
    let truncated = if height.is_nan()
        || height.is_infinite()
        || height >= 2_147_483_648.0
        || height <= -2_147_483_649.0
    {
        i32::MIN
    } else {
        height.trunc() as i32
    };
    let doubled = truncated.wrapping_mul(2);
    if doubled < 0 {
        0
    } else if doubled >= GRAY_PALETTE {
        (GRAY_PALETTE - 1) as u8
    } else {
        doubled as u8
    }
}

/// The three colour channels of one pixel as `LoadBitmap` reads them.
///
/// Skia decodes a PNG into a **premultiplied** bitmap — the fixture's
/// `decode alpha-body` line records `alphatype 2`, `SKAlphaType.Premul` — and
/// `SKColor.Red`, `.Green` and `.Blue` come back unpremultiplied. A translucent
/// pixel's colour has therefore been through a lossy round trip on the pin's
/// side before `LoadBitmap` weighs it, and `image` decodes to straight alpha,
/// so the round trip is put back here rather than a different pixel being
/// weighed. Reading straight would be wrong on most of a translucent body: over
/// the fixture's 256 cells it differs from the pin's channel on 189, worst by
/// 5.55 m.
///
/// Both steps are the measured fit and not a transcription.
/// `fixtures/terrain-image/alpha-pixels.txt` carries all 256 pixels the pin's
/// `GetPixel` answered for a body whose alpha runs 0 to 255 exactly once, and
/// of the 768 (colour, alpha) observations in it [`unpremultiply`] answers 762
/// exactly. The six it misses are exact rounding ties — 128 over an alpha of
/// 72, 132, 134, 140 and 216, and 26 over an alpha of 210 — where the pin's
/// table rounds up and this rounds down, each by one step. No single rounding
/// rule fits them: the pin answers 127 for 28 over an alpha of 56 and 128 for
/// 36 over an alpha of 72, and `28 * 255 / 56` and `36 * 255 / 72` are both
/// exactly 127.5, so its answer is not a function of the stored byte and the
/// alpha alone. Inverting the premultiply table, the other construction Skia
/// could use, misses 386 of the 768.
///
/// The residual is bounded: the channel this builds differs from the pin's on
/// six of the fixture's 256 cells, worst by 0.295 m against the 0.502 m one
/// channel step is worth, and the round trip is the identity wherever the alpha
/// is 255 — so an opaque body, which is what the pin's own TIFF saver writes
/// and what a heightmap normally is, is unaffected either way.
fn read_channels(red: u8, green: u8, blue: u8, alpha: u8) -> (f32, f32, f32) {
    (
        unpremultiply(premultiply(red, alpha), alpha) as f32,
        unpremultiply(premultiply(green, alpha), alpha) as f32,
        unpremultiply(premultiply(blue, alpha), alpha) as f32,
    )
}

/// `value * alpha / 255`, rounded down.
fn premultiply(value: u8, alpha: u8) -> u8 {
    // 255 * 255 + 127 is 65152 and 65152 / 255 is 255, so the quotient is a
    // byte and the conversion is exact rather than a truncation.
    let quotient = (u32::from(value) * u32::from(alpha) + 127) / 255;
    quotient as u8
}

/// `stored * 255 / alpha` through a 16-bit fixed-point reciprocal, to nearest.
///
/// An alpha of zero stores zero and answers zero, and so does a stored zero,
/// which is why the guard is on the alpha alone: it is the only division that
/// would be by zero.
fn unpremultiply(stored: u8, alpha: u8) -> u8 {
    if alpha == 0 {
        return 0;
    }
    let scale = (255u32 << 16) / u32::from(alpha);
    let quotient = (u32::from(stored) * scale + (1 << 15)) >> 16;
    // The clamp bounds the conversion to a byte and is not a case this path
    // reaches: a stored byte above the alpha is what would push the quotient
    // past 255, and `premultiply` cannot answer one, so `premultiply(c, a) > a`
    // has no solution. Measured over all 65536 (colour, alpha) pairs rather than
    // assumed, and the mutation that drops it stays green, which is why.
    quotient.min(255) as u8
}

/// The dimensions the body's header declares, before any pixel is allocated.
fn probe(bytes: &[u8]) -> Result<(i32, i32), TerrainError> {
    let mut reader = ImageReader::new(Cursor::new(bytes));
    reader.limits(Limits::default());
    let reader = reader
        .with_guessed_format()
        .map_err(|_| TerrainError::ImageDecode)?;
    let (width, height) = reader
        .into_dimensions()
        .map_err(|_| TerrainError::ImageDecode)?;
    let width = i32::try_from(width).unwrap_or(i32::MAX);
    let height = i32::try_from(height).unwrap_or(i32::MAX);
    Ok((width, height))
}

/// Both edges inside [`MIN_IMAGE_EDGE`], [`MAX_IMAGE_EDGE`], before a pixel is
/// allocated.
///
/// The floor is on **each** side and not on the larger one, because that is what
/// the pin's own channel does: `TerrainData` sizes its taint array
/// `SizeX / 16 * SizeY / 16` bits (`TerrainData.cs` 486–493) and
/// `TerrainTaintsArray.calclen` answers zero words when either factor is zero, so
/// a 15 by 16 image throws `IndexOutOfRangeException` on its first cell exactly as
/// a 4 by 1 one does. Testing only `width.max(height)` would accept it.
///
/// The readout names the bound that was crossed and the edge that crossed it,
/// which [`edge_readout`] answers; the short side is the one named under the
/// floor, because that is the side the taint array cannot size, and the long side
/// past the ceiling.
fn check_image_edge(width: i32, height: i32) -> Result<(), TerrainError> {
    match edge_readout(width, height) {
        None => Ok(()),
        Some((configured, observed)) => {
            refuse(TERRAIN_IMAGE_EDGE, Kind::Hard, configured, observed, ROUTE);
            Err(TerrainError::Image)
        }
    }
}

/// The bound a `terrain.image-edge` refusal reads out and the edge that crossed
/// it, or `None` while both edges are inside [`MIN_IMAGE_EDGE`] and
/// [`MAX_IMAGE_EDGE`].
///
/// The first field is the bound **actually crossed** — the floor for an edge
/// under [`MIN_IMAGE_EDGE`], the ceiling for one past [`MAX_IMAGE_EDGE`] — and
/// not the ceiling always, which is what this reported before. A 4 by 1 body
/// read as `configured=4096 observed=1` says the body is under a limit it is
/// under and gives an operator nothing to tell a too-small body from a too-large
/// one; the pair now reads as a floor when `observed` is below `configured` and
/// as a ceiling when it is above, and `docs/limits/terrain.image-edge.md`
/// carries both ends either way.
///
/// The floor is tested first, so a body crossing both ends names the short side
/// and reports the floor. That is the side the pin's taint array cannot size, and
/// it is the throw the pin answers for it before any size question arises.
///
/// The second field is the edge itself and never a sentinel. [`probe`] saturates
/// a header dimension at [`i32::MAX`], so a negative edge cannot reach here; the
/// clamp at zero is what keeps the readout a real edge rather than a `u64::MAX`
/// if that ever changes, and a zero edge reads `0` against the floor instead.
fn edge_readout(width: i32, height: i32) -> Option<(u64, u64)> {
    let in_range = |edge: i32| (MIN_IMAGE_EDGE..=MAX_IMAGE_EDGE).contains(&edge);
    if width > 0 && height > 0 && in_range(width) && in_range(height) {
        return None;
    }
    let (configured, edge) = if width < MIN_IMAGE_EDGE || height < MIN_IMAGE_EDGE {
        (MIN_IMAGE_EDGE as u64, width.min(height))
    } else {
        (MAX_IMAGE_EDGE as u64, width.max(height))
    };
    Some((configured, u64::try_from(edge.max(0)).unwrap_or(0)))
}

/// Decode the body and check the decoder answered the size the header declared.
///
/// The second pass carries the edge as a limit of its own because not every
/// codec in the set checks one in its constructor, and the comparison is what
/// makes [`crate::terrain_image::load_terrain_image`]'s `row_bytes` describe
/// its own buffer.
fn decode(bytes: &[u8], width: i32, height: i32) -> Result<Vec<u8>, TerrainError> {
    let mut limits = Limits::default();
    limits.max_image_width = Some(width.max(0) as u32);
    limits.max_image_height = Some(height.max(0) as u32);
    let mut reader = ImageReader::new(Cursor::new(bytes));
    reader.limits(limits);
    let reader = reader
        .with_guessed_format()
        .map_err(|_| TerrainError::ImageDecode)?;
    let decoded: DynamicImage = reader.decode().map_err(|_| TerrainError::ImageDecode)?;
    if decoded.width() != width.max(0) as u32 || decoded.height() != height.max(0) as u32 {
        return Err(TerrainError::Image);
    }
    Ok(decoded.to_rgba8().into_raw())
}

/// Write a bitmap the way the pin's loader writes it.
///
/// The pin's encoder is Skia's and this repository links none, so the bytes are
/// not the pin's: a PNG's payload depends on the deflate implementation and the
/// filter choice, and a JPEG's on the encoder and its quantisation tables
/// ([D263](../../../docs/DECISIONS.md)). What is proved is the bitmap the two
/// build and, for the JPEG, the quality the encoder is told.
///
/// The `quality` argument is the one the pin's call passes. PNG ignores it,
/// because PNG is lossless and `SKBitmap.Encode`'s quality argument does nothing
/// for it (`GenericSystemDrawing.cs` 160, `TIFF.cs` 63); it is kept so the call
/// reads as the pin's does and a caller cannot pass a quality the pin does not.
fn encode(image: DynamicImage, format: ImageFormat, quality: u8) -> Result<Vec<u8>, TerrainError> {
    let mut out = Vec::new();
    match format {
        ImageFormat::Png => image
            .write_to(&mut Cursor::new(&mut out), ImageFormat::Png)
            .map_err(|error| TerrainError::ImageEncode(error.to_string()))?,
        ImageFormat::Jpeg => {
            // The encoder takes `L8` and `Rgb8` and answers `Unsupported` for
            // anything else, so the alpha channel goes here rather than into the
            // body. That loses nothing on this path: the bitmap the pin builds is
            // opaque, the fixture's `palette bitmap` line records every cell's
            // alpha as 255, and the JPEG the pin's own save wrote decodes back as
            // `alphatype 1`, `SKAlphaType.Opaque`, with all 256 alphas 255.
            let rgb = image.to_rgb8();
            let (width, height) = (rgb.width(), rgb.height());
            JpegEncoder::new_with_quality(&mut out, quality)
                .write_image(rgb.as_raw(), width, height, ExtendedColorType::Rgb8)
                .map_err(|error| TerrainError::ImageEncode(error.to_string()))?;
        }
        other => return Err(TerrainError::ImageEncode(format!("{other:?}"))),
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_names_are_the_four_the_table_registers() {
        assert!(is_jpeg_name("terrain.jpg"));
        assert!(is_jpeg_name("terrain.jpeg"));
        // The pin's dispatch is `filename.EndsWith(loader.Key)` (`TerrainModule.cs`
        // 455 and 568), the single-argument overload, and it is case sensitive:
        // measured on net10.0, the version the oracle builds, `"/a/b/terrain.JPG"`
        // answers False against `".jpg"` under the current culture, under
        // `StringComparison.Ordinal` and under `InvariantCulture` alike, while the
        // lower-case name answers True. So a name that is not lower case reaches no
        // loader here either. An earlier version of this line fed the name through
        // `to_lowercase` first, which tested the call and not the predicate and
        // read as though a lowercasing step existed.
        assert!(!is_jpeg_name("/a/b/terrain.JPG"));
        assert!(!is_jpeg_name("/a/b/terrain.JPEG"));
        assert!(is_jpeg_name("/a/b/terrain.jpg"));
        assert!(!is_jpeg_name("terrain.tif"));
        assert!(!is_jpeg_name("terrain.r32"));
        assert!(is_tiff_name("terrain.tif"));
        assert!(is_tiff_name("terrain.tiff"));
        assert!(!is_tiff_name("terrain.jpg"));
        // The pin's `EndsWith` is culture-sensitive and Ferroan's is not, the
        // same choice `is_raw32_name` records (TB214, D153).
        assert!(!is_jpeg_name("terrain.jpg\u{200b}"));
        assert!(!is_tiff_name("terrain.tif\u{200b}"));
    }

    #[test]
    fn the_grayscale_index_follows_the_pins_cast_and_clamp() {
        // `((int)h) * 2`, clamped to 0..=255. The cast binds tighter than the
        // multiply at `GenericSystemDrawing.cs` 292, so the truncation comes
        // first and a fraction of a metre is dropped, not rounded: 127.5 m is
        // the last cell that answers 254, and 128 m is the first that clamps to
        // 255. `fixtures/terrain-image/cases.txt`'s `save TIFF ladder decoded`
        // pixels settle each of these against the pin, because the ladder map
        // carries 0.25, 0.5, 63.5, 64, 100, 127, 127.5, 128, 200 and 1000 and
        // the recorded row for map row 15 reads
        // 255 255 255 255 255 255 0 0 0 0 0 2 126 128 200 254.
        assert_eq!(grayscale_index(0.0), 0);
        assert_eq!(grayscale_index(0.4), 0, "0.4 truncates to 0");
        assert_eq!(grayscale_index(0.5), 0, "0.5 truncates to 0, not to 1");
        assert_eq!(
            grayscale_index(1.0),
            2,
            "the ladder's 1 m cell, as recorded"
        );
        assert_eq!(
            grayscale_index(63.5),
            126,
            "the ladder's 63.5 m cell, as recorded"
        );
        assert_eq!(
            grayscale_index(63.75),
            126,
            "the fraction is dropped, not rounded"
        );
        assert_eq!(grayscale_index(64.0), 128);
        assert_eq!(
            grayscale_index(100.0),
            200,
            "the ladder's 100 m cell, as recorded"
        );
        assert_eq!(
            grayscale_index(127.0),
            254,
            "the ladder's 127 m cell, as recorded"
        );
        assert_eq!(
            grayscale_index(127.5),
            254,
            "still 254: the cast is not a round"
        );
        assert_eq!(grayscale_index(127.6), 254);
        assert_eq!(grayscale_index(128.0), 255, "256 clamps to the last gray");
        assert_eq!(
            grayscale_index(200.0),
            255,
            "the ladder's 200 m cell, as recorded"
        );
        assert_eq!(grayscale_index(1000.0), 255, "clamped above");
        assert_eq!(grayscale_index(-1.0), 0, "clamped below");
        assert_eq!(grayscale_index(-100.0), 0);
        // `cvttsd2si` answers the indefinite value, and the unchecked `* 2`
        // wraps it to zero, so every non-finite cell lands on the lower clamp.
        assert_eq!(grayscale_index(f32::NAN), 0);
        assert_eq!(grayscale_index(f32::INFINITY), 0);
        assert_eq!(grayscale_index(f32::NEG_INFINITY), 0);
        assert_eq!(
            grayscale_index(1e30),
            0,
            "a finite value the cast cannot hold"
        );
        assert_eq!(grayscale_index(-1e30), 0);
    }

    #[test]
    fn the_round_trip_is_the_identity_only_where_the_alpha_is_opaque() {
        // An opaque body is what the pin's own TIFF saver writes, so the round
        // trip being the identity there is what keeps that save comparable.
        assert_eq!(read_channels(240, 240, 225, 255), (240.0, 240.0, 225.0));
        // 255 over an alpha of 128 stores 128 and reads back 255: the two steps
        // cancel, which is why a straight reading looks right on a sample.
        assert_eq!(read_channels(0, 255, 0, 128), (0.0, 255.0, 0.0));
        // 240 over an alpha of 15 stores 14 and reads back 238, the cell the
        // recording names at (15, 0). Straight would answer 240 and premultiply
        // alone would answer 14; the round trip answers neither.
        assert_eq!(read_channels(240, 0, 0, 15), (238.0, 0.0, 0.0));
        // An alpha of one is where the round trip is most lossy, and it is a
        // step and not a scale: 127 over it stores 0 and answers 0, while 128
        // and 200 both store 1 and both answer 255. Straight would answer 127,
        // 128 and 200, and a premultiply with no unpremultiply 0, 1 and 1.
        assert_eq!(read_channels(127, 0, 0, 1), (0.0, 0.0, 0.0));
        assert_eq!(read_channels(128, 0, 0, 1), (255.0, 0.0, 0.0));
        assert_eq!(read_channels(200, 0, 0, 1), (255.0, 0.0, 0.0));
        assert_eq!(read_channels(1, 1, 1, 0), (0.0, 0.0, 0.0));
    }

    /// The 256 pixels the pin's `GetPixel` answered for `alpha-body.png`, in the
    /// fixture's own recording.
    fn recorded_pixels() -> Vec<(u8, u8, u8, u8)> {
        let text = std::fs::read_to_string(fixture("alpha-pixels.txt"))
            .unwrap_or_else(|error| panic!("alpha-pixels.txt: {error}"));
        text.trim()
            // Every pixel ends with its own `;`, so the last field is empty.
            .split(';')
            .filter(|entry| !entry.is_empty())
            .map(|entry| {
                let mut parts = entry.split(',');
                let mut channel = |name: &str| {
                    let field = parts.next().unwrap_or_else(|| {
                        panic!("alpha-pixels.txt: {name} is missing on {entry:?}")
                    });
                    field.parse::<u8>().unwrap_or_else(|error| {
                        panic!("alpha-pixels.txt: {name} on {entry:?}: {error}")
                    })
                };
                (
                    channel("red"),
                    channel("green"),
                    channel("blue"),
                    channel("alpha"),
                )
            })
            .collect()
    }

    /// The channel a set of pixels makes under `LoadBitmap`: the same row flip
    /// and the same three coefficients the production path weighs with, over
    /// pixels taken from the recording rather than from a decoder. The
    /// coefficients are the production ones on purpose — what this measures is
    /// the pixel reading, and the coefficients are pinned exactly by
    /// `a_tiff_load_reads_the_bytes_the_pins_own_saver_wrote`, which compares a
    /// whole opaque channel digest.
    fn channel_from(pixels: &[(u8, u8, u8, u8)], width: usize, height: usize) -> Vec<f32> {
        let mut cells = vec![0.0f32; width * height];
        for y in 0..height {
            for x in 0..width {
                let (red, green, blue, _) = pixels[(height - 1 - y) * width + x];
                let brightness =
                    (LUMA_RED * red as f32 + LUMA_GREEN * green as f32 + LUMA_BLUE * blue as f32)
                        / 255.0;
                cells[y * width + x] = brightness * LOAD_SCALE;
            }
        }
        cells
    }

    /// Every cell of a translucent body against every pixel the pin recorded.
    ///
    /// The comparison is cell by cell and not a digest, because the pin's
    /// unpremultiply rounds six of this body's rounding ties the other way and a
    /// digest would only say that something differs. The six are listed here as
    /// coordinates, so a straight reading — which differs on 189 cells — a
    /// premultiply with no unpremultiply, or any other rounding all fail on the
    /// list and not merely on a count.
    #[test]
    fn a_translucent_body_is_read_as_the_pins_pixels_are() {
        let map = load_terrain_image(&input("alpha-body.png"))
            .unwrap_or_else(|error| panic!("the load: {error}"));
        let pixels = recorded_pixels();
        assert_eq!(pixels.len(), 256, "the fixture records all 256 pixels");
        let expected = channel_from(&pixels, 16, 16);
        assert_eq!(map.cells().len(), expected.len());

        // Row major, so the two lists below are in one order.
        let ties = [(2, 2), (8, 2), (4, 7), (6, 7), (12, 7), (8, 11)];
        let mut differing = Vec::new();
        let mut worst = 0.0f32;
        for (index, value) in map.cells().iter().enumerate() {
            let delta = (value - expected[index]).abs();
            worst = worst.max(delta);
            if delta > f32::EPSILON {
                differing.push((index % 16, index / 16));
            }
        }
        assert_eq!(
            differing,
            ties.to_vec(),
            "the cells whose channel is not the pin's"
        );
        // One channel step is worth 128/255 m; every difference is inside it.
        assert!(
            worst <= 128.0 / 255.0,
            "a differing cell moved {worst} m, past one channel step"
        );
        assert!(worst > 0.0, "the six cells above should differ");

        // The recording's own eight literal channel cells, none of them a tie.
        let cases = cases();
        let cells = recorded(&cases, "load TIFF alpha-body ");
        assert_recorded_cells(&map, &cells_after(&cells[1..]));
    }

    // -----------------------------------------------------------------------
    // The recording. `fixtures/terrain-image/cases.txt` is what the pinned
    // loaders answered at Pin10 `7dbaf74dd6`, written by
    // `cargo xtask terrain-image generate`, and `tiff-save.png`, `tiff-body.bin`,
    // `translucent-body.png`, `defaultstripe.png`, `gif-body.gif` and
    // `bmp-ferroan-save.bmp` are its inputs. Every assertion below compares
    // Ferroan with that recording, with one comparison held against an
    // independent body and one a Ferroan change detector, each anchored by the
    // pin's recorded answer in the same test: the BMP save's bytes against the
    // committed body, which the standalone generator
    // `cargo xtask terrain-image write-bmp` writes without this module's code
    // — the first-pass review's finding, the body having been the encoder's
    // own output, a change detector of itself — and the pin's BMP decoder
    // reads back to the recorded channel; and the GIF saver's equality with
    // the PNG saver's, mirroring the pin's three savers writing one body.
    // -----------------------------------------------------------------------

    fn fixture(name: &str) -> std::path::PathBuf {
        std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../fixtures/terrain-image")
            .join(name)
    }

    fn cases() -> String {
        std::fs::read_to_string(fixture("cases.txt"))
            .unwrap_or_else(|error| panic!("cases.txt: {error}"))
    }

    fn input(name: &str) -> Vec<u8> {
        std::fs::read(fixture(name)).unwrap_or_else(|error| panic!("{name}: {error}"))
    }

    fn sha256_hex(bytes: &[u8]) -> String {
        use sha2::{Digest, Sha256};
        let mut hasher = Sha256::new();
        hasher.update(bytes);
        hasher
            .finalize()
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect()
    }

    /// The recording's whitespace-separated fields on the line that starts with
    /// `prefix`. Panics when no line does, so a renamed or dropped measurement
    /// fails the test instead of quietly skipping it.
    fn recorded(cases: &str, prefix: &str) -> Vec<String> {
        cases
            .lines()
            .find(|line| line.starts_with(prefix))
            .unwrap_or_else(|| panic!("the recording has no line starting {prefix:?}"))
            .split_whitespace()
            .map(str::to_owned)
            .collect()
    }

    /// The field after the line's `sha` key.
    fn after_sha(fields: &[String]) -> &str {
        let at = fields
            .iter()
            .position(|field| field == "sha")
            .unwrap_or_else(|| panic!("the recording line has no `sha`"))
            + 1;
        fields
            .get(at)
            .unwrap_or_else(|| panic!("`sha` has no value"))
    }

    /// The `(x,y)=value` entries a recording line wrote after its `cells` key.
    fn cells_after(fields: &[String]) -> Vec<String> {
        let at = fields
            .iter()
            .position(|field| field == "cells")
            .unwrap_or_else(|| panic!("the recording line has no `cells`"))
            + 1;
        fields[at..].to_vec()
    }

    /// `Oracle.ChannelDigest`: SHA-256 over every cell's little-endian float
    /// bits, y outer and x inner, which is the order [`Heightmap::cells`] keeps.
    fn channel_digest(map: &Heightmap) -> String {
        let mut bytes = Vec::with_capacity(map.cells().len() * 4);
        for value in map.cells() {
            bytes.extend_from_slice(&value.to_le_bytes());
        }
        sha256_hex(&bytes)
    }

    /// The ladder map the recording is made from: `Oracle.Ladder[(x + 2y) % 18]`
    /// over a 16 by 16 channel. The index is asymmetric in x and in y, so a
    /// transposed or a vertically flipped reading moves the digest instead of
    /// passing.
    fn ladder_map(cases: &str) -> Heightmap {
        // The recording writes the eighteen values as one colon-separated field,
        // not as eighteen fields: `Oracle.Invariant` joins them with `:` so the
        // line stays one field wide whatever the values' own text.
        let line = recorded(cases, "ladder-values ");
        let values: Vec<f32> = line[1]
            .split(':')
            .map(|value| {
                value
                    .parse::<f32>()
                    .unwrap_or_else(|error| panic!("ladder value {value}: {error}"))
            })
            .collect();
        assert_eq!(values.len(), 18, "the ladder carries eighteen values");
        let mut cells = vec![0.0f32; 16 * 16];
        for y in 0..16 {
            for x in 0..16 {
                cells[y * 16 + x] = values[(x + 2 * y) % values.len()];
            }
        }
        Heightmap::from_cells(16, 16, cells)
    }

    /// Compare a channel's cells with the entries a recording line wrote. The
    /// values are C#'s round-trip format, so the comparison is exact and a cell
    /// one ulp off fails.
    fn assert_recorded_cells(map: &Heightmap, entries: &[String]) {
        assert!(!entries.is_empty(), "the recording named no cells");
        for entry in entries {
            let (point, value) = entry
                .split_once('=')
                .unwrap_or_else(|| panic!("cell {entry} has no '='"));
            let (x, y) = point
                .trim_start_matches('(')
                .trim_end_matches(')')
                .split_once(',')
                .unwrap_or_else(|| panic!("point {point} has no ','"));
            let x: usize = x.parse().unwrap_or_else(|error| panic!("x {x}: {error}"));
            let y: usize = y.parse().unwrap_or_else(|error| panic!("y {y}: {error}"));
            let expected: f32 = value
                .parse()
                .unwrap_or_else(|error| panic!("value {value}: {error}"));
            let width = map.width() as usize;
            assert!(
                x < width && y < map.height() as usize,
                "cell ({x},{y}) is outside the map"
            );
            assert_eq!(
                map.cells()[y * width + x],
                expected,
                "cell ({x},{y}) is not the {value} the pin answered"
            );
        }
    }

    /// Decode a PNG body to its RGBA pixels, top to bottom and row major.
    fn decode_rgba(bytes: &[u8], width: u32, height: u32) -> Vec<u8> {
        let mut reader = ImageReader::new(Cursor::new(bytes));
        reader.limits(Limits::default());
        let reader = reader
            .with_guessed_format()
            .unwrap_or_else(|error| panic!("the body's format: {error}"));
        let decoded = reader
            .decode()
            .unwrap_or_else(|error| panic!("decoding a fixture: {error}"));
        assert_eq!((decoded.width(), decoded.height()), (width, height));
        decoded.to_rgba8().into_raw()
    }

    /// The ASCII pixel string `Oracle.DecodeFacts` digests: `r,g,b,a;` per pixel,
    /// top to bottom, row major, the trailing semicolon included.
    fn ascii_pixels(rgba: &[u8]) -> String {
        let mut out = String::with_capacity(rgba.len() / 4 * 12);
        // A decoded RGBA buffer is always a whole number of pixels, so `as_chunks`
        // leaves no remainder.
        for pixel in rgba.as_chunks::<4>().0 {
            out.push_str(&format!(
                "{},{},{},{};",
                pixel[0], pixel[1], pixel[2], pixel[3]
            ));
        }
        out
    }

    /// Every quantisation table a JPEG body carries, in the order it writes them:
    /// each `FF DB` segment's payload split into its tables of 64 or 128 levels,
    /// hex encoded in the stored order. Entropy-coded data cannot hold `FF DB`,
    /// because a `FF` inside it is byte-stuffed, so the scan finds markers only.
    fn quant_tables(jpeg: &[u8]) -> Vec<String> {
        let mut tables = Vec::new();
        let mut at = 0;
        while at + 4 <= jpeg.len() {
            if jpeg[at] == 0xFF && jpeg[at + 1] == 0xDB {
                let length = u16::from_be_bytes([jpeg[at + 2], jpeg[at + 3]]) as usize;
                let end = at + 2 + length;
                if length >= 2 && end <= jpeg.len() {
                    let mut cursor = at + 4;
                    while cursor < end {
                        let levels = if jpeg[cursor] >> 4 == 0 { 64 } else { 128 };
                        if cursor + 1 + levels > end {
                            break;
                        }
                        tables.push(
                            jpeg[cursor + 1..cursor + 1 + levels]
                                .iter()
                                .map(|byte| format!("{byte:02x}"))
                                .collect::<String>(),
                        );
                        cursor += 1 + levels;
                    }
                    at = end;
                    continue;
                }
            }
            at += 1;
        }
        tables
    }

    #[test]
    fn the_ladder_map_is_the_map_the_recording_made() {
        let cases = cases();
        let map = ladder_map(&cases);
        assert_eq!((map.width(), map.height()), (16, 16));
        let cells = recorded(&cases, "ladder-cells ");
        assert_eq!(cells[0], "ladder-cells");
        assert_recorded_cells(&map, &cells[1..]);
        // `map ladder 16 16 <digest>`, the digest every save and load below is
        // read against.
        let head = recorded(&cases, "map ladder ");
        assert_eq!(&head[2..4], ["16", "16"]);
        assert_eq!(head[4], channel_digest(&map), "the ladder map's own digest");
    }

    #[test]
    fn a_tiff_load_reads_the_bytes_the_pins_own_saver_wrote() {
        let cases = cases();
        // The pin's `TIFF.SaveStream` over the ladder map, committed as an input
        // and checked against the recording's own length and digest.
        let bytes = input("tiff-save.png");
        let head = recorded(&cases, "save TIFF ladder wrote ");
        assert_eq!(head[3], "wrote");
        assert_eq!(bytes.len(), head[4].parse::<usize>().unwrap());
        assert_eq!(
            head[6],
            sha256_hex(&bytes),
            "the committed save is the pin's"
        );
        // The channel the pin's loader made from those same bytes. This is the
        // row's "the heightmap matches": one body, two implementations.
        let map = load_terrain_image(&bytes)
            .unwrap_or_else(|error| panic!("the pin's own save loads: {error}"));
        assert_eq!((map.width(), map.height()), (16, 16));
        let loaded = recorded(&cases, "load TIFF pin-save ");
        assert_eq!(&loaded[3..5], ["channel", "16x16"]);
        assert_eq!(loaded[5], channel_digest(&map), "the channel the pin made");
        assert_recorded_cells(&map, &cells_after(&loaded));
    }

    #[test]
    fn a_conformant_tiff_body_is_refused_because_the_pins_skia_carries_no_tiff_codec() {
        let cases = cases();
        let bytes = input("tiff-body.bin");
        let head = recorded(&cases, "tiff-body ");
        assert_eq!(bytes.len(), head[1].parse::<usize>().unwrap());
        assert_eq!(head[2], sha256_hex(&bytes), "the body the recording read");
        let error = load_terrain_image(&bytes).unwrap_err();
        assert!(matches!(error, TerrainError::ImageDecode), "{error}");
        // The pin threw `IOException("Failed to decode image from stream")` at
        // `GenericSystemDrawing.cs` 107, and `SKBitmap.Decode` itself answered
        // null for the body: the codec is missing, not the body.
        let pin = recorded(&cases, "load TIFF tiff-body ").join(" ");
        assert!(
            pin.contains("IOException: Failed to decode image from stream"),
            "the pin's own answer: {pin}"
        );
        assert_eq!(recorded(&cases, "decode TIFF tiff-body ")[3], "null");
    }

    #[test]
    fn a_tiff_save_writes_the_pixels_the_pins_saver_wrote() {
        let cases = cases();
        let map = ladder_map(&cases);
        let bytes = save_terrain_image(&map).unwrap_or_else(|error| panic!("the save: {error}"));
        // The pin's bytes are committed beside this test. The two PNGs are not
        // each other's — the encoders are not Skia's and not one another's — so
        // what the row's "the saved bytes match" can mean here is that both
        // decode to the same pixels, which is the bitmap the pin built
        // (D263). The recorded digest and every recorded pixel are the pin's.
        let mine = decode_rgba(&bytes, 16, 16);
        let theirs = decode_rgba(&input("tiff-save.png"), 16, 16);
        assert_eq!(mine, theirs, "the two PNGs decode to the same pixels");
        let head = recorded(&cases, "save TIFF ladder decoded ");
        assert_eq!(head[4], "16x16");
        assert_eq!(after_sha(&head), sha256_hex(ascii_pixels(&mine).as_bytes()));
        let at = head
            .iter()
            .position(|field| field == "pixels")
            .unwrap_or_else(|| panic!("the recording line has no `pixels`"))
            + 1;
        assert_eq!(
            head[at],
            ascii_pixels(&mine),
            "every pixel the pin's save decoded to"
        );
    }

    #[test]
    fn a_jpeg_save_writes_the_bitmap_the_pins_create_bitmap_from_map_wrote() {
        let cases = cases();
        let map = ladder_map(&cases);
        let (width, height, rgba) =
            jpeg_bitmap(&map).unwrap_or_else(|error| panic!("the bitmap: {error}"));
        assert_eq!((width, height), (16, 16));
        // What the pin's private `CreateBitmapFromMap` returned for the same
        // map, reached by name through the assembly because it is `private
        // static`. The digest covers all 256 pixels, so a wrong index, a wrong
        // clamp, an unflipped row or the grayscale builder in place of the stripe
        // palette all move it.
        let head = recorded(&cases, "palette bitmap ");
        assert_eq!(head[2], "16x16");
        assert_eq!(after_sha(&head), sha256_hex(&rgba), "the palette bitmap");
        let cells = cells_after(&head);
        assert_eq!(cells.len(), 8, "the recording names eight cells");
        for entry in &cells {
            let (point, colour) = entry
                .split_once('=')
                .unwrap_or_else(|| panic!("cell {entry} has no '='"));
            let (x, y) = point
                .trim_start_matches('(')
                .trim_end_matches(')')
                .split_once(',')
                .unwrap_or_else(|| panic!("point {point} has no ','"));
            let x: usize = x.parse().unwrap();
            let y: usize = y.parse().unwrap();
            let channels: Vec<u8> = colour
                .split(',')
                .map(|value| {
                    value
                        .parse::<u8>()
                        .unwrap_or_else(|e| panic!("channel {value}: {e}"))
                })
                .collect();
            assert_eq!(channels.len(), 4, "a cell is RGBA");
            let at = (y * 16 + x) * 4;
            assert_eq!(
                &rgba[at..at + 4],
                channels.as_slice(),
                "cell ({x},{y}) is not the colour the pin wrote"
            );
        }
    }

    #[test]
    fn a_jpeg_save_is_encoded_at_the_quality_the_pin_passes() {
        let cases = cases();
        let map = ladder_map(&cases);
        let bytes = save_terrain_jpeg(&map).unwrap_or_else(|error| panic!("the save: {error}"));
        assert_eq!(&bytes[..2], &[0xFF, 0xD8], "a JPEG body starts with SOI");
        assert_eq!(
            JPEG_QUALITY, 90,
            "`JPEG.cs` 79 passes 90 to SKJpegEncoderOptions"
        );
        // The pin's own tables, measured with the stripe present so the pinned
        // path ran. Quality is what the tables are: a save at 75, the `image`
        // crate's default, writes different ones, so this is what tells the two
        // apart where the bytes themselves could not.
        // The line's own words, then `id0:<hex> id1:<hex>`. Filtering on the
        // colon rather than counting words keeps this reading the tables whatever
        // the label is spelled, and a save that threw writes `none`, which has no
        // colon and so cannot reach the comparison.
        let pin: Vec<String> = recorded(&cases, "save JPEG with stripe quant tables ")
            .into_iter()
            .filter(|field| field.contains(':'))
            .map(|table| {
                table
                    .split_once(':')
                    .unwrap_or_else(|| panic!("quantisation table {table} has no id"))
                    .1
                    .to_owned()
            })
            .collect();
        assert_eq!(
            pin.len(),
            2,
            "the pin's save wrote a luminance and a chroma table"
        );
        let mine = quant_tables(&bytes);
        assert!(!mine.is_empty(), "Ferroan wrote quantisation tables");
        assert_eq!(mine, pin, "the quantisation tables quality 90 writes");

        // The comparison is not vacuous. The crate's default quality is 75 and it
        // writes different tables, so a save that passed 75 where `JPEG.cs` 79
        // passes 90 would fail the assertion above instead of passing it.
        let (width, height, rgba) = jpeg_bitmap(&map).expect("the bitmap the pin's save encodes");
        let buffer = ImageBuffer::<Rgba<u8>, Vec<u8>>::from_raw(width, height, rgba)
            .expect("a bitmap of the size it reports");
        let at_seventy_five = encode(DynamicImage::ImageRgba8(buffer), ImageFormat::Jpeg, 75)
            .expect("an encode at the crate's own default quality");
        assert_ne!(
            quant_tables(&at_seventy_five),
            mine,
            "quality 75 and 90 must write different tables, or the comparison proves nothing"
        );
    }

    #[test]
    fn a_jpeg_load_is_refused_because_the_pins_jpeg_loader_is_save_only() {
        let cases = cases();
        // `JPEG.LoadStream` (52-55) throws before it reads anything, so the body
        // cannot change the answer.
        for body in [input("tiff-save.png"), Vec::new()] {
            let error = load_terrain_jpeg(&body).unwrap_err();
            assert!(
                matches!(error, TerrainError::JpegLoadUnsupported),
                "{error}"
            );
        }
        let pin = recorded(&cases, "load JPEG pin-save ").join(" ");
        assert!(
            pin.contains("NotImplementedException"),
            "the pin's own answer: {pin}"
        );
        // What `TerrainModule.LoadFromStream` makes of that throw at 465-468,
        // after logging 467. The loader table that dispatches on the extension
        // is P5.18i (Q733); what is recorded here is the refusal's own text.
        let jpg = recorded(&cases, "module load .jpg ").join(" ");
        assert!(jpg.contains("TerrainException"), "{jpg}");
        assert!(
            jpg.contains("unable to load heightmap: parser JPEG does not support loading"),
            "{jpg}"
        );
        // `.jpeg` is the same instance as `.jpg` (`TerrainModule.cs` 740), so it
        // answers the same. The comparison drops the three leading fields, which
        // are the line's own label and cannot agree between the two.
        let outcome = |prefix: &str| recorded(&cases, prefix)[3..].join(" ");
        assert_eq!(
            outcome("module load .jpeg "),
            outcome("module load .jpg "),
            ".jpeg and .jpg are one loader"
        );
    }

    #[test]
    fn the_embedded_stripe_is_the_blob_the_pins_history_carries() {
        let cases = cases();
        // `fixtures/terrain-image/defaultstripe.png` and the bytes this module
        // embeds are one file, and that file is the historical
        // `bin/defaultstripe.png`: git blob
        // `9db19c84bee5371f6027b81cfcb3db6519ef7a8f`. Neither pin's tree carries
        // it, so the recording names the same file as an input and the pin's own
        // save is measured with it placed in the working directory (TB391).
        assert_eq!(STRIPE_PNG.len(), 887);
        assert_eq!(
            sha256_hex(STRIPE_PNG),
            "bcf0812aba3d923dd27cbda3fe0379790e33a29c93902eaccae606fd260b3fbf"
        );
        assert_eq!(STRIPE_PNG, input("defaultstripe.png").as_slice());
        let head = recorded(&cases, "stripe ");
        assert_eq!(head[1].parse::<usize>().unwrap(), STRIPE_PNG.len());
        assert_eq!(head[2], sha256_hex(STRIPE_PNG));
    }

    /// TB391's evidence, gated: the pin's JPEG terrain save throws for every
    /// input because the palette file is in neither pin's tree.
    ///
    /// [TB391](../../../docs/tranquillity-bugs/tb391-createbitmapfrommap-decodes-defaultstripe-png.md)
    /// and [docs/found/Q730.md](../../../docs/found/Q730.md) quote these lines and
    /// nothing read them. The Rust side took the quantisation tables, the JPEG
    /// load refusal and the stripe's digest, and `cargo xtask terrain-image
    /// verify` compares `cases.txt` as one whole file against `digest.txt`, so a
    /// fixture regenerated in a working directory that happens to carry
    /// `defaultstripe.png` would verify against its own new digest and turn all
    /// three refusals into successful saves, leaving the row's headline claim
    /// quoted in the docs and measured nowhere. This test reads the three lines
    /// and the two lookups beside them, so that regeneration reddens it.
    ///
    /// The contrast line is here because it is what makes the throw the absent
    /// file's and not a broken call's: the oracle's own comment at
    /// `Program.cs` 231-239 is that it writes the recovered blob into a temporary
    /// directory, sets it as the process directory and runs the same
    /// `JPEG.SaveStream`, and the same call then answers bytes.
    #[test]
    fn the_pins_jpeg_save_throws_because_the_palette_file_is_absent() {
        let cases = cases();
        // The two places `JPEG.CreateBitmapFromMap` (193) resolves
        // `defaultstripe.png` from, both asked and both empty when the recording
        // was made. The oracle does not record either absolute path, so these two
        // fields are the whole of the absence and TB391's "with the working
        // directory's and the assembly's both lacking the file".
        for (lookup, name) in [
            ("stripe in cwd ", "the working directory"),
            (
                "stripe beside assembly ",
                "the directory the oracle's own assemblies live in",
            ),
        ] {
            let fields = recorded(&cases, lookup);
            assert_eq!(
                fields.last().map(String::as_str),
                Some("false"),
                "{name} carried the palette file when the recording was made, so \
                 the throws below are not the throws TB391 files; the line read is \
                 {fields:?}"
            );
        }
        // The throw three times: straight at the `JPEG` loader, from the directory
        // the oracle's own assemblies live in so the answer does not depend on
        // which directory the run started in, and through `TerrainModule`'s loader
        // table. The first two share a prefix with their own `head` and `decoded`
        // lines, which the oracle writes only when the save answered bytes, and
        // `module save .jpg ` is also the prefix of the `module save .jpg gate `
        // line at the end of the module block; `recorded` takes the first match,
        // which in each case is the save itself.
        for label in [
            "save JPEG ladder ",
            "save JPEG ladder at base ",
            "module save .jpg ",
        ] {
            let line = recorded(&cases, label).join(" ");
            assert!(
                line.contains(" threw NullReferenceException:"),
                "the line under `{label}` is not the null reference TB391 files: {line}"
            );
            // `SaveToStream`'s handler is `catch (NotImplementedException)` at
            // 575, which does not cover this type, so the throw reaches the caller
            // instead of becoming the `TerrainException` at 578.
            assert!(
                !line.contains("TerrainException"),
                "the line under `{label}` became the handler's own exception: {line}"
            );
        }
        // The same call with the file present, which is the contrast that makes
        // the three refusals above about the file and not about the call. Its
        // label is four words where the TIFF save's is three, so `wrote` lands at
        // index 4 here and at index 3 on `save TIFF ladder wrote `.
        let with_stripe = recorded(&cases, "save JPEG with stripe wrote ");
        assert_eq!(
            with_stripe[4], "wrote",
            "the contrast line: {with_stripe:?}"
        );
        assert_eq!(with_stripe[6], "bytes", "the unit beside the count");
        let count: usize = with_stripe[5]
            .parse()
            .unwrap_or_else(|error| panic!("the byte count on {with_stripe:?}: {error}"));
        assert!(count > 0, "the pin wrote a body with the stripe present");
    }

    #[test]
    fn the_stripe_index_clamps_as_the_pins_cast_and_clamp_do() {
        // `(int)(Math.Max(Math.Min(1.0, h / 512.0), 0.0) * 511)` over the
        // stripe's 512 rows, so one row is one metre.
        let palette = 512;
        assert_eq!(stripe_index(0.0, palette).unwrap(), 0);
        assert_eq!(stripe_index(-1.0, palette).unwrap(), 0);
        assert_eq!(stripe_index(-1000.0, palette).unwrap(), 0);
        assert_eq!(
            stripe_index(256.0, palette).unwrap(),
            255,
            "0.5 * 511 truncates"
        );
        assert_eq!(stripe_index(512.0, palette).unwrap(), 511, "the last row");
        assert_eq!(stripe_index(1000.0, palette).unwrap(), 511, "clamped above");
        assert_eq!(stripe_index(f32::INFINITY, palette).unwrap(), 511);
        assert_eq!(stripe_index(f32::NEG_INFINITY, palette).unwrap(), 0);
        // A NaN cell is where the pin indexes with `int.MinValue` and throws
        // `IndexOutOfRangeException`; Ferroan refuses it instead (TB391).
        assert!(matches!(
            stripe_index(f32::NAN, palette),
            Err(TerrainError::Image)
        ));
    }

    #[test]
    fn a_nan_cell_is_refused_where_the_pin_indexes_out_of_range() {
        let mut cells = vec![0.0f32; 16 * 16];
        cells[0] = f32::NAN;
        let map = Heightmap::from_cells(16, 16, cells);
        let error = save_terrain_jpeg(&map).unwrap_err();
        assert!(matches!(error, TerrainError::Image), "{error}");
        // The grayscale save has no such case: `(int)` on NaN answers
        // `int.MinValue`, the unchecked `* 2` wraps it to zero and the lower
        // clamp takes it, so the pin writes a black pixel and so does this.
        assert_eq!(grayscale_index(f32::NAN), 0);
        let gray = save_terrain_image(&map).unwrap_or_else(|e| panic!("the grayscale save: {e}"));
        assert!(!gray.is_empty(), "the grayscale save writes a body");
    }

    #[test]
    fn a_body_past_the_byte_cap_is_refused_and_reported() {
        let _guard = crate::parcels::limits_lock();
        let before = crate::parcels::limit_hits("terrain.image-bytes", "refuse");
        let error = load_terrain_image(&vec![0u8; IMAGE_BYTES + 1]).unwrap_err();
        assert!(matches!(error, TerrainError::ImageDecode), "{error}");
        assert_eq!(
            crate::parcels::limit_hits("terrain.image-bytes", "refuse"),
            before + 1,
            "the refusal is reported through the limit"
        );
    }

    #[test]
    fn an_edge_outside_the_bound_is_refused_and_reported() {
        let cases = cases();
        let _guard = crate::parcels::limits_lock();
        let before = crate::parcels::limit_hits("terrain.image-edge", "refuse");
        // The recording's 4 by 1 translucent body. The pin's own `TerrainData`
        // sizes its taint array `SizeX / 16 * SizeY / 16` bits and answers zero
        // words for it, so the pin throws on its first cell; Ferroan refuses the
        // edge before a cell buffer exists; its row is
        // `docs/limits/terrain.image-edge.md`.
        let error = load_terrain_image(&input("translucent-body.png")).unwrap_err();
        assert!(matches!(error, TerrainError::Image), "{error}");
        assert_eq!(
            crate::parcels::limit_hits("terrain.image-edge", "refuse"),
            before + 1
        );
        // The readout names the bound that was crossed and not the ceiling: this
        // is a body under the floor, 4 by 1 against 16, and the ring's line says
        // so. Only this test reports the id in the binary, so the line it keeps
        // is this test's first refusal — `take_log` logs one line per id per
        // minute and suppresses the rest — which is why the ceiling and the zero
        // edge below are read off [`edge_readout`] and not off the ring.
        let reported =
            "limit terrain.image-edge hard refuse configured=16 observed=1 route=terrain.image";
        let rendered = ferroan_diag::render();
        assert!(
            rendered.contains(reported),
            "the ring carries the floor refusal; looking for\n{reported}\nin\n{rendered}"
        );
        let pin = recorded(&cases, "load TIFF translucent ").join(" ");
        assert!(
            pin.contains("IndexOutOfRangeException"),
            "the pin's own answer: {pin}"
        );
        // The bound at both ends: 16 is `Constants.TerrainPatchSize` and 4096 is
        // `Constants.MaximumRegionSize`, the side `terrain.edge` gives the map.
        assert!(check_image_edge(MIN_IMAGE_EDGE, MIN_IMAGE_EDGE).is_ok());
        assert!(check_image_edge(MAX_IMAGE_EDGE, MAX_IMAGE_EDGE).is_ok());
        assert!(check_image_edge(MAX_IMAGE_EDGE + 1, MIN_IMAGE_EDGE).is_err());
        assert!(check_image_edge(MIN_IMAGE_EDGE - 1, MIN_IMAGE_EDGE).is_err());
        assert_eq!(
            crate::parcels::limit_hits("terrain.image-edge", "refuse"),
            before + 3
        );
        // Each end reports itself, and the observed edge is the one that crossed
        // and never a sentinel: the floor for the short side, the ceiling for the
        // long, `0` for a zero edge rather than `u64::MAX`, the floor first when
        // a body crosses both, and nothing at all inside.
        assert_eq!(edge_readout(4, 1), Some((16, 1)), "the recording's body");
        assert_eq!(edge_readout(15, 16), Some((16, 15)), "one side under");
        assert_eq!(edge_readout(0, 0), Some((16, 0)), "a zero edge reads 0");
        assert_eq!(edge_readout(0, 20), Some((16, 0)), "one side zero");
        // A negative edge cannot reach here, because [`probe`] saturates a header
        // dimension at [`i32::MAX`]; the assertion is the clamp's own proof, and
        // the sentinel this converted with before would answer `u64::MAX` for it.
        assert_eq!(edge_readout(-1, 16), Some((16, 0)), "a negative edge");
        assert_eq!(edge_readout(5000, 16), Some((4096, 5000)), "the ceiling");
        assert_eq!(
            edge_readout(MAX_IMAGE_EDGE + 1, 1),
            Some((16, 1)),
            "the floor is tested first"
        );
        assert_eq!(edge_readout(MIN_IMAGE_EDGE, MIN_IMAGE_EDGE), None);
        assert_eq!(edge_readout(MAX_IMAGE_EDGE, MAX_IMAGE_EDGE), None);
        assert_eq!(edge_readout(MAX_IMAGE_EDGE, MIN_IMAGE_EDGE), None);
    }

    /// The committed TIFF body, parsed and held to the layout the fixture's
    /// README and the oracle's own comment describe.
    ///
    /// The pin refuses this body because the Skia it builds against carries no
    /// TIFF codec, and that refusal only means what it says if the body really is
    /// a conformant baseline TIFF and not a malformed one. So the body is audited
    /// from the tree instead of trusted: the header, the nine tags in ascending
    /// order with every SHORT inside its own four-byte field, the strip's own
    /// offsets and counts agreeing with the file's length, the zero next-IFD
    /// offset, and every one of the 256 pixels. A body that drifted from that
    /// description fails here and not only at the pin.
    ///
    /// The audit replaces a generator. AGENTS.md section 2 keeps tools, scripts
    /// and test helpers in Rust and names no exception for a fixture writer, and
    /// the bodies were written by throwaway scripts that `.scratch` does not keep,
    /// so committing the scripts would mean committing a language the workspace
    /// does not allow here. What the tree can carry instead is the description
    /// checked, which is the half that makes the body auditable.
    #[test]
    fn the_tiff_body_is_the_layout_it_claims_to_be() {
        let body = input("tiff-body.bin");
        assert_eq!(body.len(), 378, "the length the recording names");
        assert_eq!(&body[..2], b"II", "least-significant-byte-first");
        assert_eq!(u16::from_le_bytes([body[2], body[3]]), 42, "the TIFF magic");
        let ifd = u32::from_le_bytes([body[4], body[5], body[6], body[7]]) as usize;
        assert_eq!(ifd, 8, "the IFD follows the eight-byte header");

        let read32 =
            |at: usize| u32::from_le_bytes([body[at], body[at + 1], body[at + 2], body[at + 3]]);
        let read16 = |at: usize| u16::from_le_bytes([body[at], body[at + 1]]);

        let entries = read16(ifd) as usize;
        assert_eq!(entries, 9, "nine tags, the count the IFD writes");
        // ImageWidth, ImageLength, BitsPerSample, Compression,
        // PhotometricInterpretation, StripOffsets, SamplesPerPixel,
        // RowsPerStrip and StripByteCounts. Type 3 is SHORT and 4 is LONG, and
        // 122 and 256 are the strip's own offset and length, which the rest of
        // this test checks against the file rather than against itself.
        let expected: [(u16, u16, u32, u32); 9] = [
            (0x0100, 3, 1, 16),
            (0x0101, 3, 1, 16),
            (0x0102, 3, 1, 8),
            (0x0103, 3, 1, 1),
            (0x0106, 3, 1, 1),
            (0x0111, 4, 1, 122),
            (0x0115, 3, 1, 1),
            (0x0116, 3, 1, 16),
            (0x0117, 4, 1, 256),
        ];
        let mut previous = 0u16;
        for (index, wanted) in expected.iter().enumerate() {
            let at = ifd + 2 + index * 12;
            let tag = read16(at);
            assert!(
                tag > previous,
                "tag {tag:#06x} is not above {previous:#06x}"
            );
            previous = tag;
            let got = (tag, read16(at + 2), read32(at + 4), read32(at + 8));
            assert_eq!(got, *wanted, "the entry at index {index}");
            if got.1 == 3 {
                // A SHORT lives in the low half of its own four-byte field, so
                // the high half is zero and no offset block is needed.
                assert_eq!(got.2, 1, "one SHORT per field");
                assert!(got.3 < 65536, "the SHORT does not fit its own field");
            }
        }

        let next_ifd = ifd + 2 + entries * 12;
        assert_eq!(read32(next_ifd), 0, "one IFD and no more");
        assert_eq!(next_ifd + 4, 122, "the strip starts where the IFD ends");
        assert_eq!(read32(ifd + 2 + 5 * 12 + 8) as usize, 122, "StripOffsets");
        assert_eq!(
            read32(ifd + 2 + 8 * 12 + 8) as usize,
            256,
            "StripByteCounts"
        );
        assert_eq!(122 + 256, body.len(), "the strip is the rest of the file");

        for y in 0..16u32 {
            for x in 0..16u32 {
                let at = 122 + (y * 16 + x) as usize;
                assert_eq!(
                    body[at],
                    ((x * 17 + y * 3) % 256) as u8,
                    "pixel ({x},{y}) of the strip"
                );
            }
        }
    }

    /// The two committed PNG bodies, held to the pixels the fixture's README
    /// names and, for the 4×1 one, to what the pin itself read.
    ///
    /// Same reason as the TIFF audit above: both are written by hand rather than
    /// by an encoder on the build host, and the check that makes them auditable
    /// from the tree is this one. `translucent-body.png` is compared with the
    /// recording's own `decode translucent` pixels and not only with a literal,
    /// so the body the pin read is the body committed.
    #[test]
    fn the_two_png_bodies_are_the_pixels_they_claim() {
        let alpha = decode_rgba(&input("alpha-body.png"), 16, 16);
        for (index, pixel) in alpha.as_chunks::<4>().0.iter().enumerate() {
            let (x, y) = (index % 16, index / 16);
            assert_eq!(
                pixel,
                &[
                    ((x * 16) % 256) as u8,
                    ((y * 16) % 256) as u8,
                    ((x * y) % 256) as u8,
                    ((x + y * 16) % 256) as u8,
                ],
                "alpha-body.png pixel ({x},{y})"
            );
        }
        // Alpha is the two coordinates summed, so over 256 pixels it visits
        // every value from 0 to 255 exactly once: the property the rounding fit
        // in `read_channels` is measured against, and the reason eight sampled
        // cells could not settle it.
        let mut alphas: Vec<u8> = alpha
            .as_chunks::<4>()
            .0
            .iter()
            .map(|pixel| pixel[3])
            .collect();
        alphas.sort_unstable();
        assert_eq!(alphas, (0u8..=255).collect::<Vec<u8>>(), "every alpha once");

        // Opaque red, half green, quarter blue and transparent white, as written.
        let small = decode_rgba(&input("translucent-body.png"), 4, 1);
        assert_eq!(
            small,
            vec![
                255, 0, 0, 255, 0, 255, 0, 128, 0, 0, 255, 64, 255, 255, 255, 0
            ]
        );

        // What the pin read from those four is a different string, and the
        // difference is the round trip: transparent white stores 0, 0, 0 and
        // reads back 0, 0, 0, while the other three are left alone because 255
        // over an alpha of 128 or 64 survives both steps. So this body is a
        // second, independent check on `read_channels`, and it is the one that
        // shows why the 4x1 body cannot answer the question by itself.
        let cases = cases();
        let line = recorded(&cases, "decode translucent ");
        let at = line
            .iter()
            .position(|field| field == "pixels")
            .unwrap_or_else(|| panic!("the recording line has no `pixels`"))
            + 1;
        let round: Vec<u8> = small
            .as_chunks::<4>()
            .0
            .iter()
            .flat_map(|pixel| {
                let (red, green, blue) = read_channels(pixel[0], pixel[1], pixel[2], pixel[3]);
                [red as u8, green as u8, blue as u8, pixel[3]]
            })
            .collect();
        assert_eq!(
            ascii_pixels(&round),
            line[at..].join(""),
            "the round trip over the committed 4x1 body is what the pin read"
        );
    }

    // -----------------------------------------------------------------------
    // Q729 (P5.18m): the BMP, PNG and GIF loaders at `TerrainModule.cs`
    // 741-743. The pin's BMP save is dead — its Skia carries no BMP encoder,
    // so `BMP.SaveStream` throws — and these tests hold Ferroan to what the
    // pin *does* answer: the grayscale bitmap every save encodes, the PNG
    // bytes the GIF and PNG savers write, the channels the three loaders make,
    // and the throw itself (TB393).
    // -----------------------------------------------------------------------

    #[test]
    fn the_three_names_are_the_ones_the_table_registers() {
        // `m_loaders[".bmp"]`, `[".png"]` and `[".gif"]` (`TerrainModule.cs`
        // 741-743), one instance each, matched with `filename.EndsWith` as
        // [`is_jpeg_name`] records: case sensitive and ordinal.
        assert!(is_bmp_name("terrain.bmp"));
        assert!(!is_bmp_name("/a/b/terrain.BMP"));
        assert!(!is_bmp_name("terrain.bmp\u{200b}"));
        assert!(!is_bmp_name("terrain.png"));
        assert!(is_png_name("terrain.png"));
        assert!(!is_png_name("/a/b/terrain.PNG"));
        assert!(!is_png_name("terrain.png\u{200b}"));
        assert!(!is_png_name("terrain.bmp"));
        assert!(is_gif_name("terrain.gif"));
        assert!(!is_gif_name("/a/b/terrain.GIF"));
        assert!(!is_gif_name("terrain.gif\u{200b}"));
        assert!(!is_gif_name("terrain.png"));
    }

    #[test]
    fn the_grayscale_bitmap_is_the_bitmap_the_pins_builder_wrote() {
        // `CreateGrayscaleBitmapFromMap` (269-304), reached by the oracle
        // through the assembly because it is `protected static`: the bitmap
        // every grayscale save — the TIFF, GIF, PNG and the dead BMP alike —
        // encodes, and the one [`grayscale_rgba`] must equal cell for cell.
        let cases = cases();
        let map = ladder_map(&cases);
        let (width, height, rgba) = grayscale_rgba(&map).unwrap_or_else(|error| {
            panic!("the grayscale bitmap: {error}");
        });
        assert_eq!((width, height), (16, 16));
        let head = recorded(&cases, "grayscale bitmap ");
        assert_eq!(head[2], "16x16");
        assert_eq!(after_sha(&head), sha256_hex(&rgba), "the bitmap's pixels");
        let cells = cells_after(&head);
        assert_eq!(cells.len(), 8, "the recording names eight cells");
        for entry in &cells {
            let (point, colour) = entry
                .split_once('=')
                .unwrap_or_else(|| panic!("cell {entry} has no '='"));
            let (x, y) = point
                .trim_start_matches('(')
                .trim_end_matches(')')
                .split_once(',')
                .unwrap_or_else(|| panic!("point {point} has no ','"));
            let x: usize = x.parse().unwrap();
            let y: usize = y.parse().unwrap();
            let channels: Vec<u8> = colour
                .split(',')
                .map(|value| {
                    value
                        .parse::<u8>()
                        .unwrap_or_else(|e| panic!("channel {value}: {e}"))
                })
                .collect();
            assert_eq!(channels.len(), 4, "a cell is RGBA");
            let at = (y * 16 + x) * 4;
            assert_eq!(
                &rgba[at..at + 4],
                channels.as_slice(),
                "cell ({x},{y}) is not the colour the pin's builder wrote"
            );
        }
    }

    #[test]
    fn the_pins_skia_carries_no_bmp_or_gif_encoder() {
        // The encode-side twin of D187: every `SKEncodedImageFormat` tried at
        // quality 100 over the pin's own grayscale bitmap. `Bmp null` is what
        // makes `save BMP ladder`'s `NullReferenceException` the missing
        // encoder's — `bitmap.Encode(SKEncodedImageFormat.Bmp, 100)` answers
        // null and `data.SaveTo` dereferences it (TB393) — and `Gif null` is
        // the fact `GIF.cs` 36 states in a comment, measured. Eleven of the
        // fourteen members answer null; the three that write are `Jpeg`, `Png`
        // and `Webp`, so the name claims what the recording shows and the two
        // asserts below are the row's: the pin encodes PNG (the GIF and PNG
        // savers' fallback) and JPEG, and encodes neither BMP nor GIF.
        let cases = cases();
        let probe = recorded(&cases, "encode probe ");
        let field = |name: &str| {
            let at = probe
                .iter()
                .position(|field| field == name)
                .unwrap_or_else(|| panic!("the encode probe has no {name}"))
                + 1;
            probe
                .get(at)
                .unwrap_or_else(|| panic!("{name} has no answer"))
                .clone()
        };
        assert_eq!(
            field("Bmp"),
            "null",
            "the pin's Skia carries no BMP encoder"
        );
        assert_eq!(
            field("Gif"),
            "null",
            "the pin's Skia carries no GIF encoder"
        );
        assert_eq!(field("Png"), "wrote", "the PNG encoder is present");
        assert_eq!(field("Jpeg"), "wrote", "the JPEG encoder is present");
        // The probe's PNG is the body the pin's TIFF, GIF and PNG savers all
        // wrote, so its length and sha are the ones the save lines carry.
        let tiff = recorded(&cases, "save TIFF ladder wrote ");
        let png_at = probe
            .iter()
            .position(|field| field == "Png")
            .unwrap_or_else(|| panic!("the encode probe has no Png"));
        assert_eq!(probe[png_at + 2], tiff[4], "the probe's PNG byte count");
        assert_eq!(probe[png_at + 4], tiff[6], "the probe's PNG sha");
    }

    #[test]
    fn the_pins_bmp_save_throws_because_its_skia_carries_no_bmp_encoder() {
        // `BMP.SaveStream` (70-79) encodes `SKEncodedImageFormat.Bmp`; the
        // encode answers null and `data.SaveTo(stream)` throws
        // `NullReferenceException`. The throw is the measurement (TB393), so
        // it is asserted at the loader and at the module: `SaveToStream`'s
        // handler catches only `NotImplementedException` (575), so the null
        // reference reaches the caller there too.
        let cases = cases();
        for prefix in ["save BMP ladder ", "module save .bmp "] {
            let line = recorded(&cases, prefix).join(" ");
            assert!(
                line.contains(" threw NullReferenceException:"),
                "the line under `{prefix}` is not the null reference TB393 files: {line}"
            );
        }
        // Ferroan does not refuse the save the way the pin fails: it writes
        // the BMP the pin's own decoder reads back, which
        // `a_bmp_save_writes_the_bytes_committed_once_and_the_pins_loader_reads_them`
        // holds to the bytes (D267). The throw above is why the fixture body
        // is Ferroan's and not the pin's.
        let map = ladder_map(&cases);
        assert!(
            save_terrain_bmp(&map).is_ok(),
            "Ferroan writes the BMP the pin's save cannot"
        );
    }

    #[test]
    fn a_bmp_save_writes_the_bytes_committed_once_and_the_pins_loader_reads_them() {
        let cases = cases();
        let map = ladder_map(&cases);
        let bytes = save_terrain_bmp(&map).unwrap_or_else(|error| panic!("the save: {error}"));
        // The committed body is the standalone generator's, not this
        // function's: `cargo xtask terrain-image write-bmp`
        // (`xtask/src/terrain_image_bmp.rs`) writes it from the recording's
        // ladder values and the pin's grayscale rule, sharing no code with the
        // encoder under test, so the byte-for-byte comparison below is the
        // encoder against an independent writer of the same format — a change
        // to the encoder's header, row order or padding reddens this, and the
        // fixture README names the recipe for adjudicating one on purpose.
        let committed = input("bmp-ferroan-save.bmp");
        assert_eq!(bytes, committed, "the save is the committed body");
        let head = recorded(&cases, "bmp-ferroan-save ");
        assert_eq!(head[1].parse::<usize>().unwrap(), committed.len());
        assert_eq!(
            head[2],
            sha256_hex(&committed),
            "the body the recording read"
        );
        // The pin's BMP loader reads the body Ferroan's encoder wrote, and
        // makes the channel the pin's own loaders make from its PNG save: one
        // body, two implementations, the row's heightmap match.
        let loaded = recorded(&cases, "load BMP ferroan-save ");
        assert_eq!(&loaded[3..5], ["channel", "16x16"]);
        let mine = load_terrain_image(&bytes).unwrap_or_else(|error| panic!("the load: {error}"));
        assert_eq!((mine.width(), mine.height()), (16, 16));
        assert_eq!(loaded[5], channel_digest(&mine), "the channel the pin made");
        assert_recorded_cells(&mine, &cells_after(&loaded));
        // The same pixels the pin's PNG save decodes to, so the BMP body is
        // the grayscale bitmap and not a rearrangement of it.
        let pin_decoded = recorded(&cases, "save GIF ladder decoded ");
        let pin_pixels = after_sha(&pin_decoded);
        let bmp_decoded_line = recorded(&cases, "decode BMP ferroan-save ");
        let bmp_decoded = after_sha(&bmp_decoded_line);
        assert_eq!(
            bmp_decoded, pin_pixels,
            "the pin's decoder reads the same pixels from the BMP as its PNG save decodes to"
        );
        // And the module path: the table at 741 dispatches `.bmp` to the BMP
        // loader, which loads, and the zero-displacement merge over a
        // same-sized channel leaves the loaded channel as the scene's.
        let module = recorded(&cases, "module load .bmp ");
        assert_eq!(
            module[3], "loaded",
            "the module loaded the body: {module:?}"
        );
        let channel = recorded(&cases, "module channel after .bmp load ");
        assert_eq!(
            channel[5],
            channel_digest(&mine),
            "the channel after the module load"
        );
    }

    #[test]
    fn a_gif_save_writes_the_pixels_the_pins_saver_wrote() {
        let cases = cases();
        let map = ladder_map(&cases);
        let bytes = save_terrain_gif(&map).unwrap_or_else(|error| panic!("the save: {error}"));
        // `GIF.SaveStream` (63-72) encodes PNG because SkiaSharp carries no
        // GIF encoder, and the pin's GIF, PNG and TIFF savers are that one
        // operation: the recording's three `wrote` lines carry one sha, and
        // it is the committed `tiff-save.png`'s. Ferroan's GIF save is the
        // same operation, so it is the same bytes as its own PNG save and the
        // pixels below are the comparison the bytes cannot be (D263).
        let gif = recorded(&cases, "save GIF ladder wrote ");
        let png = recorded(&cases, "save PNG ladder wrote ");
        let tiff = recorded(&cases, "save TIFF ladder wrote ");
        assert_eq!(
            gif[6], png[6],
            "the pin's GIF and PNG savers wrote one body"
        );
        assert_eq!(gif[6], tiff[6], "the pin's GIF saver wrote the TIFF body");
        let stored = input("tiff-save.png");
        assert_eq!(
            gif[6],
            sha256_hex(&stored),
            "and the committed save is that body"
        );
        assert_eq!(gif[4], "192", "the fallback body's length, as recorded");
        // The head line is the fallback's proof in the pin's own bytes: a GIF
        // body starts `GIF87a`/`GIF89a`, and this one starts with the PNG
        // signature.
        let head = recorded(&cases, "save GIF ladder head ");
        assert!(
            head[4].starts_with("89504e47"),
            "the pin's GIF save head: {head:?}"
        );
        // Ferroan's save decodes to every pixel the pin's save decoded to.
        let mine = decode_rgba(&bytes, 16, 16);
        let decoded = recorded(&cases, "save GIF ladder decoded ");
        assert_eq!(decoded[4], "16x16");
        assert_eq!(
            after_sha(&decoded),
            sha256_hex(ascii_pixels(&mine).as_bytes())
        );
        let at = decoded
            .iter()
            .position(|field| field == "pixels")
            .unwrap_or_else(|| panic!("the recording line has no `pixels`"))
            + 1;
        assert_eq!(
            decoded[at],
            ascii_pixels(&mine),
            "every pixel the pin's GIF save decoded to"
        );
        // The GIF save is the PNG save: the pin's two savers wrote one body,
        // and Ferroan's two functions answer the one encoder.
        assert_eq!(
            save_terrain_png(&map).unwrap_or_else(|error| panic!("the PNG save: {error}")),
            bytes,
            "the GIF and PNG savers are one operation at the pin, so they are here"
        );
    }

    #[test]
    fn a_png_save_writes_the_pixels_the_pins_saver_wrote() {
        let cases = cases();
        let map = ladder_map(&cases);
        let bytes = save_terrain_png(&map).unwrap_or_else(|error| panic!("the save: {error}"));
        let head = recorded(&cases, "save PNG ladder head ");
        assert!(
            head[4].starts_with("89504e47"),
            "the pin's PNG save head: {head:?}"
        );
        let mine = decode_rgba(&bytes, 16, 16);
        let decoded = recorded(&cases, "save PNG ladder decoded ");
        assert_eq!(decoded[4], "16x16");
        assert_eq!(
            after_sha(&decoded),
            sha256_hex(ascii_pixels(&mine).as_bytes())
        );
        let at = decoded
            .iter()
            .position(|field| field == "pixels")
            .unwrap_or_else(|| panic!("the recording line has no `pixels`"))
            + 1;
        assert_eq!(
            decoded[at],
            ascii_pixels(&mine),
            "every pixel the pin's PNG save decoded to"
        );
        // The module path reaches the same loader: `SaveToStream` over the
        // flat scene wrote the same 102 bytes for `.png`, `.gif` and `.tif`,
        // one operation behind all three extensions.
        let png = recorded(&cases, "module save .png ");
        let gif = recorded(&cases, "module save .gif ");
        let tif = recorded(&cases, "module save .tif ");
        assert_eq!(
            png[6], gif[6],
            "the module's GIF and PNG saves wrote one body"
        );
        assert_eq!(png[6], tif[6], "and the TIFF save wrote the same");
    }

    #[test]
    fn a_gif_load_reads_the_channel_the_pins_loader_read() {
        let cases = cases();
        let body = input("gif-body.gif");
        let head = recorded(&cases, "gif-body ");
        assert_eq!(body.len(), head[1].parse::<usize>().unwrap());
        assert_eq!(head[2], sha256_hex(&body), "the body the recording read");
        let map = load_terrain_image(&body).unwrap_or_else(|error| panic!("the load: {error}"));
        assert_eq!((map.width(), map.height()), (16, 16));
        let loaded = recorded(&cases, "load GIF gif-body ");
        assert_eq!(&loaded[3..5], ["channel", "16x16"]);
        assert_eq!(loaded[5], channel_digest(&map), "the channel the pin made");
        assert_recorded_cells(&map, &cells_after(&loaded));
        // The eight cells the pin's `GetPixel` answered, so the palette and
        // the row flip are read off the recording and not inferred: red at
        // (0,0), gray at (15,0), cyan at (5,8) and black at (0,12) are the
        // body's own `(3x + 5y) % 8` pattern read from the top left.
        let decoded = recorded(&cases, "decode GIF gif-body ");
        assert_eq!(decoded[3], "16x16");
        let cells = cells_after(&decoded);
        assert_eq!(cells.len(), 8);
        for entry in &cells {
            let (point, colour) = entry
                .split_once('=')
                .unwrap_or_else(|| panic!("cell {entry} has no '='"));
            let (x, y) = point
                .trim_start_matches('(')
                .trim_end_matches(')')
                .split_once(',')
                .unwrap_or_else(|| panic!("point {point} has no ','"));
            let x: usize = x.parse().unwrap();
            let y: usize = y.parse().unwrap();
            let palette: [(u8, u8, u8); 8] = [
                (255, 0, 0),
                (0, 255, 0),
                (0, 0, 255),
                (255, 255, 255),
                (0, 0, 0),
                (128, 128, 128),
                (255, 255, 0),
                (0, 255, 255),
            ];
            let want = palette[(3 * x + 5 * y) % 8];
            let got: Vec<u8> = colour
                .split(',')
                .map(|value| {
                    value
                        .parse::<u8>()
                        .unwrap_or_else(|e| panic!("channel {value}: {e}"))
                })
                .collect();
            assert_eq!(
                got,
                vec![want.0, want.1, want.2, 255],
                "pixel ({x},{y}) is not the body's own palette entry"
            );
        }
        // The module path: the table at 743 dispatches `.gif` to the GIF
        // loader, which loads, and the merge leaves the loaded channel.
        let module = recorded(&cases, "module load .gif ");
        assert_eq!(
            module[3], "loaded",
            "the module loaded the body: {module:?}"
        );
        let channel = recorded(&cases, "module channel after .gif load ");
        assert_eq!(
            channel[5],
            channel_digest(&map),
            "the channel after the module load"
        );
    }

    #[test]
    fn a_png_load_reads_the_channel_the_pins_loader_read() {
        let cases = cases();
        // The PNG loader over the bytes the pin's own PNG saver wrote: the
        // same file the save and the load are compared on, as the row asks.
        let bytes = input("tiff-save.png");
        let map = load_terrain_image(&bytes).unwrap_or_else(|error| panic!("the load: {error}"));
        assert_eq!((map.width(), map.height()), (16, 16));
        let loaded = recorded(&cases, "load PNG pin-save ");
        assert_eq!(&loaded[3..5], ["channel", "16x16"]);
        assert_eq!(loaded[5], channel_digest(&map), "the channel the pin made");
        assert_recorded_cells(&map, &cells_after(&loaded));
        let module = recorded(&cases, "module load .png ");
        assert_eq!(
            module[3], "loaded",
            "the module loaded the body: {module:?}"
        );
        let channel = recorded(&cases, "module channel after .png load ");
        assert_eq!(
            channel[5],
            channel_digest(&map),
            "the channel after the module load"
        );
    }

    #[test]
    fn the_gif_body_is_the_layout_it_claims_to_be() {
        // The committed GIF parsed and held to the layout
        // `fixtures/terrain-image/README.md` describes, so a body that drifted
        // from its description fails a test and not only the oracle: a
        // 344-byte GIF89a, a 16x16 screen with a global table of the eight
        // opaque colours below, one non-interlaced image, and an LZW stream
        // carrying only literal codes — CLEAR, 200 palette indices, CLEAR, 56
        // palette indices, EOI — of `(3x + 5y) % 8` at the fixed 9-bit width.
        //
        // The second CLEAR is the body's one non-obvious piece: a conformant
        // decoder widens the code to 10 bits once its dictionary reaches the
        // GIF's 511-entry early-change point, and the dictionary starts at 258
        // entries and grows by one per transition, so a straight run of all
        // 256 literals crosses that point at literal 254 and the last literal
        // is read as the KwKwK code instead of itself — measured on the first
        // cut of this body, where both the pin's decoder and this repository's
        // read the last pixel as the pixel before it. A CLEAR resets the
        // dictionary, so 200 literals per run keep it under the point and
        // every code at nine bits.
        let cases = cases();
        let body = input("gif-body.gif");
        assert_eq!(body.len(), 344, "the length the recording names");
        let head = recorded(&cases, "gif-body ");
        assert_eq!(head[1].parse::<usize>().unwrap(), body.len());
        assert_eq!(head[2], sha256_hex(&body), "the body the recording read");
        assert_eq!(&body[..6], b"GIF89a", "the version the writer names");
        assert_eq!(u16::from_le_bytes([body[6], body[7]]), 16, "screen width");
        assert_eq!(u16::from_le_bytes([body[8], body[9]]), 16, "screen height");
        assert_eq!(
            body[10], 0xF2,
            "global table, colour resolution 7, eight entries"
        );
        assert_eq!(body[11], 0, "the background colour index");
        assert_eq!(body[12], 0, "the pixel aspect ratio");
        let palette = [
            (255u8, 0u8, 0u8),
            (0, 255, 0),
            (0, 0, 255),
            (255, 255, 255),
            (0, 0, 0),
            (128, 128, 128),
            (255, 255, 0),
            (0, 255, 255),
        ];
        for (index, want) in palette.iter().enumerate() {
            let at = 13 + index * 3;
            assert_eq!(
                (body[at], body[at + 1], body[at + 2]),
                *want,
                "the palette entry at {index}"
            );
        }
        assert_eq!(body[37], 0x2C, "the image separator");
        assert_eq!(
            u16::from_le_bytes([body[38], body[39]]),
            0,
            "the image left"
        );
        assert_eq!(u16::from_le_bytes([body[40], body[41]]), 0, "the image top");
        assert_eq!(
            u16::from_le_bytes([body[42], body[43]]),
            16,
            "the image width"
        );
        assert_eq!(
            u16::from_le_bytes([body[44], body[45]]),
            16,
            "the image height"
        );
        assert_eq!(body[46], 0x00, "no local table and no interlace");
        assert_eq!(body[47], 8, "the LZW minimum code size");
        // The sub-blocks: 255 data bytes at 49, the second block's length at
        // 304, its 37 data bytes at 305, then the terminator and the trailer.
        // 255 + 37 is the 292 bytes 259 nine-bit codes pack into.
        assert_eq!(body[48], 255, "the first block's length");
        assert_eq!(body[304], 37, "the second block's length");
        assert_eq!(body[342], 0, "the block terminator");
        assert_eq!(body[343], 0x3B, "the trailer");
        let mut data = Vec::with_capacity(292);
        data.extend_from_slice(&body[49..304]);
        data.extend_from_slice(&body[305..342]);
        assert_eq!(data.len(), 292, "the stream's whole length");
        // Every code is nine bits, LSB first: CLEAR, 200 literals, CLEAR, 56
        // literals, EOI, and zero padding to the byte.
        let mut codes = Vec::new();
        for n in 0..259 {
            let at = n * 9;
            let mut code = 0u16;
            for i in 0..9 {
                if (data[(at + i) / 8] >> ((at + i) % 8)) & 1 == 1 {
                    code |= 1 << i;
                }
            }
            codes.push(code);
        }
        assert_eq!(codes[0], 256, "the first CLEAR");
        assert_eq!(codes[201], 256, "the second CLEAR, after 200 literals");
        assert_eq!(codes[258], 257, "the EOI");
        let literals: Vec<usize> = codes[1..201]
            .iter()
            .chain(codes[202..258].iter())
            .map(|&code| code as usize)
            .collect();
        assert_eq!(literals.len(), 256, "the body's 256 pixels");
        for (index, &literal) in literals.iter().enumerate() {
            let y = index / 16;
            let x = index % 16;
            assert_eq!(
                literal,
                (3 * x + 5 * y) % 8,
                "the literal at row {y}, column {x}"
            );
        }
        for bit in 259 * 9..data.len() * 8 {
            assert_eq!(
                (data[bit / 8] >> (bit % 8)) & 1,
                0,
                "the padding bit at {bit}"
            );
        }
    }
}
