// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT

//! The `Image` command: the gate its URL goes through, and the decode of the
//! body that gate let through.
//!
//! `VectorRenderModule.GDIDraw` reaches the command at 663–679 at Pin10: it
//! clears `reuseable`, reads the two numbers that name the destination
//! rectangle, and calls `ImageHttpRequest` (994–1028) with the rest of the
//! line. That method does three things worth porting separately, because each
//! has a different observable:
//!
//! * 999 tests `m_outboundUrlFilter.CheckAllowed(uri)` — the filter
//!   `Initialise` builds at 231–233 — and a refused URL is logged and drawn as
//!   the error box. **The fetch at 1015 is never reached**, which is the one
//!   thing P5.61's criterion names.
//! * 1011–1012 build the redirect-following handler over the same filter, so a
//!   redirect is checked at every hop rather than only at the first.
//! * 1020 hands the response body to `SKImage.FromEncodedData`, which decodes
//!   whatever the URL returned.
//!
//! The HTTP client is injected here rather than named, because this crate is a
//! drawing library and the region binary owns the client: [`from_url`] takes a
//! closure that answers the URL with a stream, and reads it under
//! [`FETCHED_BYTES`] before the buffer can grow past it. The redirect handler
//! is the caller's, with the filter: [`ferroan_outbound::allowed_absolute`] is
//! the same gate the pin's handler calls at every hop.
//!
//! The decode is the `image` crate, with default features off and only the six
//! formats the pin's Skia decodes; [D187](../../../../docs/DECISIONS.md)
//! records the measurement and the decision. The pixels come back in the
//! straight-alpha RGBA order `image` decodes to. Skia holds a premultiplied
//! surface, so the blit premultiplies on the way in, as
//! `SKImage.FromEncodedData` does for the pin.

use std::io::{Cursor, Read};

use ferroan_diag::{IMAGE_DIMENSION, IMAGE_FETCHED_BYTES, IMAGE_URL_BYTES, Kind, refuse};
use ferroan_outbound::{Dns, Filter, allowed_absolute};
use image::{DynamicImage, ImageReader, Limits};

/// The route name an image refusal readout carries.
const ROUTE: &str = "vector-render.image";

/// The most bytes one image URL may hold (`modules.image-url-bytes`).
///
/// The pin caps nothing: `ImageHttpRequest` (994–1028) builds a `Uri` over
/// whatever the draw list names at 999 and fetches it at 1015 at any length.
/// Ferroan's bound is the 8,192 bytes [docs/LIMITS.md](../../../../docs/LIMITS.md)
/// gives `script-http.url-bytes` and `lsl-http.url-bytes`, the two other
/// script-supplied URLs in this repository, and it runs **before** the filter:
/// `parse_absolute_url` copies the userinfo and builds the absolute form over
/// the whole string, so a URL past the bound is refused rather than copied.
pub const URL_BYTES: usize = 8_192;

/// The most bytes one fetched image body may hold
/// (`modules.image-fetched-bytes`).
///
/// The pin caps nothing: 1019 reads the whole body with
/// `ReadAsByteArrayAsync().Result` and hands it to the decoder at whatever
/// length the URL answered. Ferroan's bound is the same 16 MiB
/// [docs/LIMITS.md](../../../../docs/LIMITS.md) gives `asset.remote-body`, the
/// other body this repository fetches from outside, and it runs while the body
/// is read, so a URL answering more is refused rather than buffered.
pub const FETCHED_BYTES: usize = 16 * 1024 * 1024;

/// The largest edge a decoded image may have (`modules.image-dimension`).
///
/// The pin clamps the *canvas* to 1..=2048 (`Draw` 331–338, 349–356) and clamps nothing
/// about the source image, so an image larger than the canvas is scaled into
/// the destination rectangle and clipped by it. Ferroan refuses an edge past
/// 4096: every image the canvas can show at full size, and every image one
/// canvas edge larger, is accepted, the largest decode that implies is 64 MiB
/// of pixels, and above it the only thing a script-chosen URL can buy is an
/// allocation.
pub const MAX_EDGE: u32 = 4096;

/// Why an image could not be decoded.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ImageError {
    /// The URL is longer than [`URL_BYTES`]. The pin builds a `Uri` over any
    /// length; Ferroan refuses before the filter copies it and reports
    /// `modules.image-url-bytes`.
    #[error("the image URL is {observed} bytes, past the {configured} byte limit")]
    UrlTooLong { configured: usize, observed: usize },
    /// The body is longer than [`FETCHED_BYTES`]. The pin reads any length;
    /// Ferroan stops reading at the bound and reports
    /// `modules.image-fetched-bytes`.
    #[error("the fetched image is {observed} bytes, past the {configured} byte limit")]
    TooLong { configured: usize, observed: usize },
    /// An edge is past [`MAX_EDGE`]. Ferroan's bound; the pin decodes any
    /// size, and reports `modules.image-dimension`.
    #[error("the decoded image is {observed} pixels on an edge, past the {configured} pixel limit")]
    TooLarge { configured: u32, observed: u32 },
    /// The body is not one of the formats the pin's decoder reads, the decoder
    /// refused it, or the decoder produced a size its own header does not
    /// describe. The pin answers `null` from `FromEncodedData` and draws the
    /// error box; Ferroan returns this instead of a null, and the caller draws
    /// the same box. The last of the three is unreachable for the six enabled
    /// formats — see the guard in `decode` — and is answered by this variant
    /// rather than by one of its own, because no committed input reaches it and
    /// a public error path nothing can produce is not a readout.
    #[error("the fetched bytes are not an image the decoder reads")]
    NotAnImage,
}

/// The pixels `SKImage.FromEncodedData` at 1020 would have returned, and the
/// two numbers 671 reads for the source rectangle.
#[derive(Debug, Clone, PartialEq)]
pub struct Decoded {
    width: u32,
    height: u32,
    rgba: Vec<u8>,
}

impl Decoded {
    /// `image.Width`, the first number of `SKRect.Create(0, 0, ...)` at 671.
    pub fn width(&self) -> u32 {
        self.width
    }

    /// `image.Height`, the second.
    pub fn height(&self) -> u32 {
        self.height
    }

    /// The bytes per row. Skia's `SKImage` rows are padded to the surface's
    /// row bytes; `image`'s are four bytes per pixel with no padding, and the
    /// blit copies row by row.
    pub fn row_bytes(&self) -> usize {
        self.width as usize * 4
    }

    /// The pixels, straight alpha, four bytes to a pixel.
    pub fn data(&self) -> &[u8] {
        &self.rgba
    }
}

/// `ImageHttpRequest` (994–1028) with its HTTP client injected.
///
/// `fetch` answers the URL with a stream, or with an error when the transport
/// failed or the response was not a success status. Neither is a divergence.
/// 1017–1021 read the body only inside `if (response.IsSuccessStatusCode)`, so
/// a refusal carries no body and is never decoded; and the `catch { }` at 1025
/// swallows everything a transport throws, `GetAsync(url).Result` at 1015
/// rethrowing it as an `AggregateException`, so the method reaches `return null`
/// at 1027. Ferroan answers `Ok(None)` for both, which is that `null`, and both
/// draw the error box.
///
/// `Ok(None)` is the pin's `null` for a URL that is not an absolute URI and
/// for a URL the filter refused; both draw the error box at 684–703 and neither
/// reaches the fetch. An `Err` is a Ferroan bound or a body that did not
/// decode, which the pin also answers `null` for. The URL itself is bounded by
/// [`URL_BYTES`] before any of it is parsed, so a caller cannot make this
/// function allocate over a string it was handed.
///
/// The redirects are the fetch's and not this function's, and that is the one
/// thing a caller has to carry: 1011–1012 build the pin's handler over the
/// same filter so that a redirect is checked at every hop rather than only at
/// the first, and a client that follows them has to ask
/// [`ferroan_outbound::allowed_absolute`] at each one. This function sees one
/// URL, hands it to `fetch` once and never learns what `fetch` connected to.
pub fn from_url<R>(
    url: &str,
    filter: &mut Filter,
    now_seconds: i64,
    dns: &Dns,
    fetch: impl FnOnce(&str) -> std::io::Result<R>,
) -> Result<Option<Decoded>, ImageError>
where
    R: Read,
{
    // The bound runs first, because the filter is what copies the URL.
    if url.len() > URL_BYTES {
        refuse(
            IMAGE_URL_BYTES,
            Kind::Hard,
            URL_BYTES as u64,
            url.len() as u64,
            ROUTE,
        );
        return Err(ImageError::UrlTooLong {
            configured: URL_BYTES,
            observed: url.len(),
        });
    }
    // 999–1003. A refused URL is logged and drawn as the error box; the
    // handler at 1011 is never built, so the fetch is never reached.
    if !matches!(allowed_absolute(filter, url, now_seconds, dns), Some(true)) {
        return Ok(None);
    }
    // 1015–1019, read under the bound. `Take` stops the reader at the bound,
    // so the buffer cannot grow past one byte more than it, and the extra byte
    // is what tells a body of exactly the bound from one past it.
    let opened = match fetch(url) {
        Ok(reader) => reader,
        Err(_) => return Ok(None),
    };
    let mut bytes = Vec::new();
    if opened
        .take(FETCHED_BYTES as u64 + 1)
        .read_to_end(&mut bytes)
        .is_err()
    {
        return Ok(None);
    }
    if bytes.len() > FETCHED_BYTES {
        refuse(
            IMAGE_FETCHED_BYTES,
            Kind::Hard,
            FETCHED_BYTES as u64,
            bytes.len() as u64,
            ROUTE,
        );
        return Err(ImageError::TooLong {
            configured: FETCHED_BYTES,
            observed: bytes.len(),
        });
    }
    decode(&bytes).map(Some)
}

/// `SKImage.FromEncodedData(data)` at 1020: sniff the body, bound what it
/// decodes to, and answer the pixels.
///
/// The body is bounded again here because this function is public and a caller
/// may hold bytes it fetched itself, or one it read from anywhere else.
pub fn decode(bytes: &[u8]) -> Result<Decoded, ImageError> {
    if bytes.len() > FETCHED_BYTES {
        refuse(
            IMAGE_FETCHED_BYTES,
            Kind::Hard,
            FETCHED_BYTES as u64,
            bytes.len() as u64,
            ROUTE,
        );
        return Err(ImageError::TooLong {
            configured: FETCHED_BYTES,
            observed: bytes.len(),
        });
    }
    // The dimensions are read from a reader with no bound on them, so an image
    // past the bound is reported as past the bound rather than as a body the
    // decoder refused: no decoder enabled here checks an allocation bound in
    // its constructor - the `image` crate disables limits in every decoder's -
    // and `png`, `gif` and `jpeg` first meet their limits in a decode pass or
    // an allocation this function has not reached. `bmp`, `ico` and `webp`
    // check no limit at all, and `tiff` has no decoder in this workspace: a
    // tiff body answers `Unsupported` at format detection, before any limit
    // can matter. A 12000x12000 patch of each committed format is pinned by
    // `a_patched_huge_dimension_is_reported_as_past_the_bound_in_every_format`
    // below, and docs/found/Q602.md carries the measurement of 11 December
    // 2026 that refuted the claim this comment first made.
    let (width, height) = match open(bytes, Limits::default())?.into_dimensions() {
        Ok(size) => size,
        Err(_) => return Err(ImageError::NotAnImage),
    };
    if width > MAX_EDGE || height > MAX_EDGE {
        let observed = width.max(height);
        refuse(
            IMAGE_DIMENSION,
            Kind::Hard,
            MAX_EDGE as u64,
            u64::from(observed),
            ROUTE,
        );
        return Err(ImageError::TooLarge {
            configured: MAX_EDGE,
            observed,
        });
    }
    let mut limits = Limits::default();
    limits.max_image_width = Some(MAX_EDGE);
    limits.max_image_height = Some(MAX_EDGE);
    let decoded: DynamicImage = match open(bytes, limits)?.decode() {
        Ok(decoded) => decoded,
        Err(_) => return Err(ImageError::NotAnImage),
    };
    // The pixels are the decoder's and the bound was checked against the
    // header's, so the two have to describe one image. `bmp`, `ico` and `webp`
    // ignore `Limits`, so nothing further in this path checks what the decoder
    // allocated, and a `Decoded` carrying the header's size over the decoder's
    // pixels would hand a blit a `row_bytes` that does not describe its own
    // buffer. With this guard `row_bytes() * height() == data().len()` holds
    // for every value this function can return, including a zero edge.
    //
    // No input in the repository reaches it, and five crafted ones were tried
    // to find one: an ICO directory entry saying 256x256 over a 2x2 PNG and
    // the same saying 1x1, a BMP header four wide over two-pixel rows, and a
    // BMP with a negative height. The first two are refused by `image` 0.25's
    // own ICO decoder, which compares the entry with the embedded PNG and
    // answers "Entry(256, 256) and PNG(2, 2) dimensions do not match!"; the
    // third fails on the rows; the fourth decodes at the header's size because
    // the BMP decoder takes the height's absolute value. The guard stays
    // because the bound is the header's and the pixels are the decoder's, and
    // a future `image` is free to change which of the two wins.
    if decoded.width() != width || decoded.height() != height {
        return Err(ImageError::NotAnImage);
    }
    let rgba = decoded.to_rgba8();
    Ok(Decoded {
        width,
        height,
        rgba: rgba.into_raw(),
    })
}

fn open(bytes: &[u8], limits: Limits) -> Result<ImageReader<Cursor<&[u8]>>, ImageError> {
    let mut reader = ImageReader::new(Cursor::new(bytes));
    reader.limits(limits);
    reader
        .with_guessed_format()
        .map_err(|_| ImageError::NotAnImage)
}

#[cfg(test)]
mod tests {
    use base64::Engine as _;
    use sha2::{Digest, Sha256};

    use super::*;
    use crate::draw::recordings::fixture;

    /// One 2x2 opaque pixel, RGBA 10, 20, 30, 255, in each of the six formats the pin's Skia
    /// decodes, committed under [fixtures/vector-render/formats](../../../../fixtures/vector-render/README.md)
    /// and written once by `image` 0.25.10's own encoders. They are inputs,
    /// not recordings, and on their own they prove nothing: what they are
    /// compared against is `every_format_agrees_with_the_pins_skia_decode`,
    /// which reads the pin's own decode of the same bytes out of the recording.
    /// The format list itself is measured twice against the pin's own native
    /// asset rather than against these files, and both measurements are in
    /// [docs/found/Q602.md](../../../../docs/found/Q602.md).
    const FORMATS: [(&str, &[u8]); 6] = [
        (
            "png",
            include_bytes!("../../../../fixtures/vector-render/formats/png.bin"),
        ),
        (
            "jpeg",
            include_bytes!("../../../../fixtures/vector-render/formats/jpeg.bin"),
        ),
        (
            "webp",
            include_bytes!("../../../../fixtures/vector-render/formats/webp.bin"),
        ),
        (
            "gif",
            include_bytes!("../../../../fixtures/vector-render/formats/gif.bin"),
        ),
        (
            "bmp",
            include_bytes!("../../../../fixtures/vector-render/formats/bmp.bin"),
        ),
        (
            "ico",
            include_bytes!("../../../../fixtures/vector-render/formats/ico.bin"),
        ),
    ];

    /// The four inputs the pin's decoder answers no for. A PNG cut in half and
    /// a hand-built baseline TIFF are D187's measurement's own controls; the text
    /// file is the one that shows the probe answers null rather than yes to
    /// everything; and `wbmp.bin` is the format whose codec the native asset
    /// carries and whose body the pin's call still refuses, which is what makes
    /// D187's six the whole of the pin's set rather than a subset of it. `image`
    /// has no TIFF and no WBMP support, so all four reach
    /// `ImageError::NotAnImage` by a different route, which is the pin's answer
    /// for each of them however it gets there.
    const NEGATIVES: [(&str, &[u8]); 4] = [
        (
            "corrupt-png",
            include_bytes!("../../../../fixtures/vector-render/formats/corrupt-png.bin"),
        ),
        (
            "text",
            include_bytes!("../../../../fixtures/vector-render/formats/text.bin"),
        ),
        (
            "tiff",
            include_bytes!("../../../../fixtures/vector-render/formats/tiff.bin"),
        ),
        (
            "wbmp",
            include_bytes!("../../../../fixtures/vector-render/formats/wbmp.bin"),
        ),
    ];

    /// The BMP's own header carries its width at offset 18, and `bmp` checks no
    /// limit of its own, so this is the edge case only this module's bound
    /// answers.
    const BMP_WIDTH_OFFSET: usize = 18;

    fn filter(blacklist: &str, dns: &Dns) -> Filter {
        Filter::new(blacklist, "", 0, 0, dns).expect("an empty list always parses")
    }

    fn red() -> Cursor<&'static [u8]> {
        Cursor::new(FORMATS[0].1)
    }

    /// The pin's own decoder over the same nine bytes this module decodes.
    ///
    /// The six inputs were written by `image` 0.25.10's own encoders, so a test
    /// over them alone round trips the crate under test and says nothing about
    /// the pin. This compares against the observation instead: what the compiled
    /// `VectorRenderModule`'s `SKImage.FromEncodedData` (1020) answered for each
    /// file, recorded by `cargo xtask vector-render generate` into the
    /// `formats` section of `fixtures/vector-render/draw.json`. The recording's
    /// header is checked before any of it is believed, by `fixture()`.
    ///
    /// Skia holds `Bgra8888` and premultiplies, and the recording states both, so
    /// the rows are converted channel by channel here rather than assumed. Every
    /// alpha is asserted to be 255, which is what makes the pin's premultiplied
    /// row equal the straight-alpha RGBA `image` decodes to and the comparison
    /// exact rather than within a tolerance.
    #[test]
    fn every_format_agrees_with_the_pins_skia_decode() {
        let recording = fixture();
        let recorded = recording["formats"]
            .as_array()
            .expect("the recording holds no formats section");
        assert_eq!(
            recorded.len(),
            FORMATS.len() + NEGATIVES.len(),
            "the recording and this module do not hold the same inputs"
        );
        for entry in recorded {
            let name = entry["name"]
                .as_str()
                .expect("a format record names nothing");
            let input = FORMATS
                .iter()
                .chain(NEGATIVES.iter())
                .find(|(recorded_name, _)| *recorded_name == name)
                .unwrap_or_else(|| {
                    panic!("{name} is recorded and is not one of this module's inputs")
                })
                .1;
            // The recorded observation is of these bytes and not of a file that
            // has since changed under it.
            assert_eq!(entry["bytes"].as_u64(), Some(input.len() as u64), "{name}");
            let digest = format!("{:x}", Sha256::digest(input));
            assert_eq!(
                entry["sha256"].as_str(),
                Some(digest.as_str()),
                "{name}: the recording is not of the committed file"
            );

            if !FORMATS.iter().any(|(format_name, _)| *format_name == name) {
                assert!(
                    entry["decoded"].is_null(),
                    "{name}: the pin decoded a file this module refuses"
                );
                assert_eq!(decode(input), Err(ImageError::NotAnImage), "{name}");
                continue;
            }

            let decoded = decode(input).unwrap_or_else(|error| panic!("{name}: {error}"));
            let size = entry["decoded"].as_str().unwrap_or_else(|| {
                panic!("{name}: the pin answered no size for a file it decoded")
            });
            let (width, height) = size
                .split_once('x')
                .unwrap_or_else(|| panic!("{name}: {size} is not a width and a height"));
            assert_eq!(
                decoded.width(),
                width.parse::<u32>().expect("a width"),
                "{name}"
            );
            assert_eq!(
                decoded.height(),
                height.parse::<u32>().expect("a height"),
                "{name}"
            );
            assert_eq!(
                entry["color_type"].as_str(),
                Some("Bgra8888"),
                "{name}: the pin's pixels are in an order this test does not convert from"
            );
            let alpha_type = entry["alpha_type"]
                .as_str()
                .unwrap_or_else(|| panic!("{name}: the recording states no alpha type"));
            assert!(
                matches!(alpha_type, "Premul" | "Opaque"),
                "{name}: {alpha_type} is neither premultiplied nor opaque"
            );

            let row_bytes = usize::try_from(entry["row_bytes"].as_u64().expect("a row length"))
                .expect("a row length that fits");
            assert_eq!(decoded.row_bytes(), row_bytes, "{name}");
            let pixels = base64::engine::general_purpose::STANDARD
                .decode(entry["pixels"].as_str().expect("no pixels"))
                .expect("the recorded pixels are not base64");
            let height = usize::try_from(decoded.height()).expect("a height that fits");
            let width = usize::try_from(decoded.width()).expect("a width that fits");
            assert_eq!(pixels.len(), row_bytes * height, "{name}");
            for row in 0..height {
                for column in 0..width {
                    let pin = row * row_bytes + column * 4;
                    let ferroan = row * decoded.row_bytes() + column * 4;
                    // Alpha 255 is what makes the pin's premultiplied row equal
                    // the straight alpha this module decodes to.
                    assert_eq!(
                        pixels[pin + 3],
                        255,
                        "{name}: pixel {column},{row} is not opaque"
                    );
                    assert_eq!(
                        &decoded.data()[ferroan..ferroan + 4],
                        &[
                            pixels[pin + 2],
                            pixels[pin + 1],
                            pixels[pin],
                            pixels[pin + 3]
                        ],
                        "{name}: pixel {column},{row} is not what the pin decoded"
                    );
                }
            }
        }
    }

    #[test]
    fn a_body_that_is_not_an_image_is_refused_rather_than_decoded() {
        assert_eq!(decode(b"not an image at all"), Err(ImageError::NotAnImage));
        // A PNG cut in half: the header parses, so the dimensions answer, and
        // the image does not.
        let whole = FORMATS[0].1;
        assert_eq!(
            decode(&whole[..whole.len() / 2]),
            Err(ImageError::NotAnImage)
        );
    }

    #[test]
    fn an_edge_past_the_bound_is_refused_before_the_pixels_are_allocated() {
        let mut wide = FORMATS[4].1.to_vec();
        let edge = (MAX_EDGE + 1).to_le_bytes();
        wide[BMP_WIDTH_OFFSET..BMP_WIDTH_OFFSET + 4].copy_from_slice(&edge);
        assert_eq!(
            decode(&wide),
            Err(ImageError::TooLarge {
                configured: MAX_EDGE,
                observed: MAX_EDGE + 1
            })
        );
        // The patch reached the header the dimension probe reads, so the
        // refusal above is the bound and not a file that never changed. The
        // pixel data is still two pixels wide, which is why this asserts the
        // probe and not a decode.
        let probed = open(&wide, Limits::default())
            .expect("the header parses")
            .into_dimensions()
            .expect("the header carries the dimensions");
        assert_eq!(probed, (MAX_EDGE + 1, 2));
    }

    /// A patched dimension in each committed format's real body answers the
    /// bound with its id, and the probe answers the same dimensions under the
    /// default limits as under unlimited ones: no decoder enabled in this
    /// workspace checks an allocation bound before the probe, so a body far
    /// past the edge is reported as past the edge rather than as a body the
    /// decoder refused. The 512 MiB ceiling of `Limits::default()` sits above
    /// the largest decode the bound implies - 64 MiB of pixels - and is met
    /// only in a decode pass this function's bound prevents, so the ceiling
    /// cannot intercept the probe. docs/found/Q602.md carries the measurement.
    #[test]
    fn a_patched_huge_dimension_is_reported_as_past_the_bound_in_every_format() {
        fn crc32(bytes: &[u8]) -> u32 {
            let mut crc = 0xFFFF_FFFFu32;
            for &b in bytes {
                crc ^= u32::from(b);
                for _ in 0..8 {
                    crc = (crc >> 1) ^ (0xEDB8_8320 & (crc & 1).wrapping_neg());
                }
            }
            !crc
        }
        /// png.bin: signature 8, IHDR length 8..12, type 12..16, width 16..20,
        /// height 20..24, the other five IHDR bytes 24..29, CRC 29..33.
        fn patch_png(w: u32, h: u32) -> Vec<u8> {
            let mut v = FORMATS[0].1.to_vec();
            v[16..20].copy_from_slice(&w.to_be_bytes());
            v[20..24].copy_from_slice(&h.to_be_bytes());
            let crc = crc32(&v[12..29]);
            v[29..33].copy_from_slice(&crc.to_be_bytes());
            v
        }
        /// gif.bin: header 6 bytes, then the logical screen descriptor: width
        /// 6..8 and height 8..10, little-endian.
        fn patch_gif(w: u16, h: u16) -> Vec<u8> {
            let mut v = FORMATS[3].1.to_vec();
            v[6..8].copy_from_slice(&w.to_le_bytes());
            v[8..10].copy_from_slice(&h.to_le_bytes());
            v
        }
        /// jpeg.bin: a real baseline file; find its SOF0 marker and patch the
        /// height and width behind it (marker 2, length 2, precision 1).
        fn patch_jpeg(w: u16, h: u16) -> Vec<u8> {
            let mut v = FORMATS[1].1.to_vec();
            let m = v
                .windows(2)
                .position(|pair| pair == [0xFF, 0xC0])
                .expect("the fixture carries a SOF0 marker");
            v[m + 5..m + 7].copy_from_slice(&h.to_be_bytes());
            v[m + 7..m + 9].copy_from_slice(&w.to_be_bytes());
            v
        }
        /// bmp.bin: the DIB header's width at 18 and height at 22.
        fn patch_bmp(edge: i32) -> Vec<u8> {
            let mut v = FORMATS[4].1.to_vec();
            v[BMP_WIDTH_OFFSET..BMP_WIDTH_OFFSET + 4].copy_from_slice(&edge.to_le_bytes());
            v[BMP_WIDTH_OFFSET + 4..BMP_WIDTH_OFFSET + 8].copy_from_slice(&edge.to_le_bytes());
            v
        }
        /// webp.bin: a VP8L chunk - the fourcc at 12, the `0x2F` signature at
        /// 20 - whose packed dimensions are the little-endian word at 21:
        /// 14-bit width-1 in bits 0..14 and height-1 in bits 14..28, with the
        /// alpha and version bits above them kept. 12000 fits the 14-bit field.
        fn patch_webp(edge: u16) -> Vec<u8> {
            let mut v = FORMATS[2].1.to_vec();
            assert_eq!(&v[12..16], b"VP8L", "the fixture carries a VP8L chunk");
            assert_eq!(v[20], 0x2F, "the VP8L signature byte");
            let dim = u32::from_le_bytes(v[21..25].try_into().expect("a 32-bit word"));
            let span = u32::from(edge - 1);
            let patched = (dim & 0xF000_0000) | span | (span << 14);
            v[21..25].copy_from_slice(&patched.to_le_bytes());
            v
        }
        /// ico.bin: one directory entry over a PNG-compressed inner image, and
        /// `IcoDecoder::dimensions` delegates to that inner decoder, so the
        /// bound is answered from the inner IHDR: the entry's offset at 18, the
        /// PNG signature at that offset, and width, height and the CRC exactly
        /// where `patch_png` finds them over the committed PNG.
        fn patch_ico(edge: u32) -> Vec<u8> {
            let mut v = FORMATS[5].1.to_vec();
            let base = u32::from_le_bytes(v[18..22].try_into().expect("a 32-bit word")) as usize;
            assert_eq!(
                &v[base..base + 8],
                b"\x89PNG\r\n\x1a\n",
                "the entry carries a PNG-compressed image"
            );
            v[base + 16..base + 20].copy_from_slice(&edge.to_be_bytes());
            v[base + 20..base + 24].copy_from_slice(&edge.to_be_bytes());
            let crc = crc32(&v[base + 12..base + 29]);
            v[base + 29..base + 33].copy_from_slice(&crc.to_be_bytes());
            v
        }
        for (name, body) in [
            ("png", patch_png(12000, 12000)),
            ("gif", patch_gif(12000, 12000)),
            ("jpeg", patch_jpeg(12000, 12000)),
            ("bmp", patch_bmp(12000)),
            ("webp", patch_webp(12000)),
            ("ico", patch_ico(12000)),
        ] {
            assert_eq!(
                decode(&body),
                Err(ImageError::TooLarge {
                    configured: MAX_EDGE,
                    observed: 12000
                }),
                "{name}: a body far past the bound must answer the bound, not a decoder refusal"
            );
        }
    }

    #[test]
    fn a_body_past_the_byte_bound_is_refused() {
        let mut big = vec![0u8; FETCHED_BYTES + 1];
        big.extend_from_slice(FORMATS[0].1);
        assert_eq!(
            decode(&big),
            Err(ImageError::TooLong {
                configured: FETCHED_BYTES,
                observed: FETCHED_BYTES + 1 + FORMATS[0].1.len()
            })
        );
    }

    #[test]
    fn a_refused_url_is_never_fetched() {
        let dns = Dns::default();
        // 127.0.0.0/8 is in the blacklist the pin ships and that
        // `Initialise` (231-233) builds the filter from.
        let mut blocked = filter(ferroan_outbound::DEFAULT_BLACKLIST, &dns);
        let mut fetched = 0;
        let answer = from_url("http://127.0.0.1/pic.png", &mut blocked, 0, &dns, |_url| {
            fetched += 1;
            Ok(red())
        })
        .expect("the refusal is the pin's null, not an error");
        assert_eq!(answer, None);
        assert_eq!(fetched, 0, "a refused URL must not reach the fetch");

        // The same URL under a filter with an empty blacklist is fetched.
        let mut allowed = filter("", &dns);
        let answer = from_url("http://127.0.0.1/pic.png", &mut allowed, 0, &dns, |_url| {
            Ok(red())
        })
        .expect("127.0.0.1 answers for itself without a resolver");
        assert!(answer.is_some());
    }

    #[test]
    fn a_url_that_is_not_absolute_is_never_fetched_and_never_filtered() {
        let dns = Dns::default();
        let mut open_filter = filter("", &dns);
        let mut fetched = 0;
        let answer = from_url("not a url", &mut open_filter, 0, &dns, |_url| {
            fetched += 1;
            Ok(red())
        })
        .expect("the pin does not filter this text");
        assert_eq!(answer, None);
        assert_eq!(fetched, 0);
    }

    /// A URL past the bound is refused before the filter parses it, so nothing
    /// copies it and nothing fetches it; one byte under the bound is fetched, so
    /// the bound is not off by one in the other direction.
    #[test]
    fn a_url_past_the_bound_is_refused_before_it_is_parsed_or_fetched() {
        let dns = Dns::default();
        let prefix = "http://127.0.0.1/";
        let mut fetched = 0;
        let mut open_filter = filter("", &dns);
        let long = format!("{prefix}{}", "a".repeat(URL_BYTES));
        let answer = from_url(&long, &mut open_filter, 0, &dns, |_url| {
            fetched += 1;
            Ok(red())
        });
        assert_eq!(
            answer,
            Err(ImageError::UrlTooLong {
                configured: URL_BYTES,
                observed: URL_BYTES + prefix.len()
            })
        );
        assert_eq!(fetched, 0, "a URL past the bound must not reach the fetch");

        let exact = format!("{prefix}{}", "a".repeat(URL_BYTES - prefix.len()));
        assert_eq!(exact.len(), URL_BYTES, "the URL is exactly at the bound");
        let mut open_filter = filter("", &dns);
        let answer = from_url(&exact, &mut open_filter, 0, &dns, |_url| Ok(red()));
        assert!(
            matches!(answer, Ok(Some(_))),
            "a URL of exactly the bound is parsed and fetched"
        );
    }

    #[test]
    fn a_response_that_is_not_a_success_status_carries_no_body() {
        let dns = Dns::default();
        let mut open_filter = filter("", &dns);
        let answer = from_url(
            "http://127.0.0.1/pic.png",
            &mut open_filter,
            0,
            &dns,
            |_url| -> std::io::Result<Cursor<&'static [u8]>> { Err(std::io::Error::other("404")) },
        )
        .expect("the pin answers null, not a throw");
        assert_eq!(answer, None);
    }

    #[test]
    fn a_body_over_the_bound_is_stopped_while_it_is_read() {
        let dns = Dns::default();
        let mut open_filter = filter("", &dns);
        // A URL answering far more than the bound: the read stops at the bound
        // plus the one byte that tells an exact fit from an overflow, and the
        // refusal names what was read rather than what was offered.
        let answer = from_url(
            "http://127.0.0.1/pic.png",
            &mut open_filter,
            0,
            &dns,
            |_url| Ok(std::io::repeat(0u8).take(64 * 1024 * 1024)),
        );
        assert_eq!(
            answer,
            Err(ImageError::TooLong {
                configured: FETCHED_BYTES,
                observed: FETCHED_BYTES + 1
            })
        );
    }
}
