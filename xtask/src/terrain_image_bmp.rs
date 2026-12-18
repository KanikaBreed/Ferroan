// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT

//! The standalone writer for `fixtures/terrain-image/bmp-ferroan-save.bmp`,
//! the BMP body the Q729 row's BMP load and read-back are measured on
//! (P5.18m, the loaders at `TerrainModule.cs` 741–743).
//!
//! `cargo xtask terrain-image write-bmp` builds the body and checks it against
//! the committed file; `cargo xtask terrain-image write-bmp --write` rewrites
//! the committed file with it. The body exists because the pin's own BMP save
//! is dead — its Skia carries no BMP encoder, `SKBitmap.Encode` answers null
//! and `BMP.SaveStream` throws `NullReferenceException` for every map (TB393) —
//! so no pin-written body exists for the pin's BMP **decoder** to be measured
//! on, and Ferroan writes one instead (D267).
//!
//! The first-pass review of the item found the committed body to be
//! `save_terrain_bmp`'s own output — the function under test — committed once
//! and rewritten by nothing else, so the test that holds the function to it
//! (`a_bmp_save_writes_the_bytes_committed_once_and_the_pins_loader_reads_them`
//! in `crates/ferroan-scene/src/terrain_image.rs`) could detect change but not
//! prove the encoder writes a correct BMP. This module is that review's fix:
//! an independent writer of the same 24-bit bottom-up BMP over the same ladder
//! map. It shares no code with `save_terrain_bmp`, with `grayscale_rgba` or
//! with the `image` crate's `BmpEncoder`: it reads the eighteen ladder
//! elevations and the channel size off the recording's own `ladder-values` and
//! `grayscale bitmap` lines, applies the pin's grayscale rule as
//! `GenericSystemDrawing.CreateGrayscaleBitmapFromMap`
//! (`FileLoaders/GenericSystemDrawing.cs` 269–304 at Pin10 `7dbaf74dd6`)
//! states it — `(int)map[x, y] * 2` at 292, clamped at 295–298 into the
//! 256-entry palette at 273 — tiles the values the oracle's `Map` tiles them
//! (`tools/terrain-image-oracle/Program.cs`, `(x + 2y) % 18` over a 16x16
//! channel), and writes the container from the format's specification. The
//! two implementations agreeing on all 822 bytes is the external reference
//! the byte comparison lacks without it, and the pin's BMP decoder reading the
//! body back to the recorded channel (`load BMP ferroan-save`, `decode BMP
//! ferroan-save`) is the pin-side anchor both share.
//!
//! The tests below hold the generator to the committed body, the body to the
//! layout the fixture README claims and the recording's eight recorded
//! grayscale cells carry, and the recorded edge to the production
//! `terrain.image-edge` range that keeps a tampered recording from authorizing
//! an allocation the checked arithmetic would still carry, so a drifted pair
//! fails `cargo test --workspace`, and `cargo xtask check`, rather than
//! surfacing only at the oracle.
//! Regenerating the body after an intentional change is `--write`'s job; the
//! fixture README carries the recipe, and the recording's `bmp-ferroan-save`
//! line plus `cargo xtask terrain-image verify` are what make an
//! unadjudicated drift redden the oracle leg too.

use std::process::ExitCode;

use sha2::{Digest, Sha256};

use crate::repo_root;

/// The fixture directory under the repository root.
const FIXTURES: &str = "fixtures/terrain-image";

/// The recording the generator reads its map off, and the oracle writes.
const CASES: &str = "cases.txt";

/// The BMP body file, both the check's reference and `--write`'s target.
const BODY: &str = "bmp-ferroan-save.bmp";

/// The file header's length: `BM`, the file size, the reserved pair and the
/// pixel-data offset, 2 + 4 + 4 + 4 bytes.
const FILE_HEADER: usize = 14;

/// The `BITMAPINFOHEADER`'s length, 40 bytes, so the pixel data starts at 54
/// — the offset the committed body carries and the one a BMP decoder reads.
const INFO_HEADER: usize = 40;

/// The pin's palette size: `const int palette = 256;`
/// (`GenericSystemDrawing.cs` 273), the ceiling the clamp at 295–298 works
/// against.
const PALETTE: i32 = 256;

/// The edge bound the generator's input obeys. `terrain.image-edge`
/// (`docs/limits/terrain.image-edge.md`) refuses an edge outside 16..=4096
/// before the cell buffer is allocated — 4096 is `Constants.MaximumRegionSize`,
/// the side `terrain.edge` gives the heightmap, and 16 is
/// `Constants.TerrainPatchSize`, below which the pin's taint array sizes to
/// zero words — and the generator allocates its body from the recorded edge
/// the same way, so it refuses the same range first: the recorded edge is a
/// handful of characters in the recording, the body it authorizes is
/// `width * height * 3 + 54` bytes, and the checked conversions in
/// `build_body` catch an overflow there, not a magnitude.
const EDGE_FLOOR: usize = 16;
const EDGE_CEILING: usize = 4096;

/// `cargo xtask terrain-image write-bmp [--write]`.
///
/// Without `--write` the command never touches the fixture: it builds the body
/// and fails unless the body is the committed file byte for byte. With
/// `--write` it rewrites the committed file, the regeneration path the fixture
/// README's recipe names; the oracle recording is then stale until
/// `cargo xtask terrain-image generate` re-runs over the new body.
pub fn write(regenerate: bool) -> ExitCode {
    match run(regenerate) {
        Ok(()) => ExitCode::SUCCESS,
        Err(text) => {
            eprintln!("terrain-image write-bmp: {text}");
            ExitCode::FAILURE
        }
    }
}

fn run(regenerate: bool) -> Result<(), String> {
    let path = repo_root().join(FIXTURES).join(BODY);
    let body = build_body()?;
    let sha = sha256_hex(&body);
    if !regenerate {
        let committed =
            std::fs::read(&path).map_err(|error| format!("{}: {error}", path.display()))?;
        if committed == body {
            println!(
                "the generator's body is the committed body: {} bytes, sha256 {sha}",
                body.len()
            );
            return Ok(());
        }
        return Err(format!(
            "the generator's body is not the committed body: the generator writes {} bytes (sha256 {sha}), the committed file holds {} bytes (sha256 {}); an intentional change regenerates the body with --write and re-records the oracle with `cargo xtask terrain-image generate`, any other difference is a drift to fix",
            body.len(),
            committed.len(),
            sha256_hex(&committed)
        ));
    }
    let before = std::fs::read(&path).ok();
    std::fs::write(&path, &body).map_err(|error| format!("{}: {error}", path.display()))?;
    match before {
        Some(old) if old == body => println!(
            "the generator's body is the committed body already: {} bytes, sha256 {sha}",
            body.len()
        ),
        Some(old) => println!(
            "rewrote {}: was {} bytes (sha256 {}), now {} bytes (sha256 {sha}); re-record the oracle with `cargo xtask terrain-image generate`",
            path.display(),
            old.len(),
            sha256_hex(&old),
            body.len()
        ),
        None => println!(
            "wrote {}: {} bytes, sha256 {sha}",
            path.display(),
            body.len()
        ),
    }
    Ok(())
}

/// Builds the body: the ladder map's grayscale pixels behind a 24-bit
/// bottom-up BMP header, from the recording's own lines and nothing else.
fn build_body() -> Result<Vec<u8>, String> {
    let cases = std::fs::read_to_string(repo_root().join(FIXTURES).join(CASES))
        .map_err(|error| format!("cases.txt: {error}"))?;
    let (width, height) = recorded_edge(&cases)?;
    let values = ladder_values(&cases)?;
    // The row stride rounds each row's `width * 3` BGR bytes up to the four
    // bytes a BMP row carries; at the recording's 16 the stride is the
    // pixels' own 48 and no row carries padding. The sizes are checked
    // multiplications, and `recorded_edge` has refused an edge outside the
    // production range before this point, so a tampered recording refuses
    // before any of these numbers can authorize an allocation.
    let stride = width
        .checked_mul(3)
        .and_then(|bytes| bytes.checked_add(3))
        .map(|padded| padded / 4 * 4)
        .ok_or("the recorded edge overflows the row stride")?;
    let image_size = stride
        .checked_mul(height)
        .ok_or("the recorded edge overflows the image size")?;
    let file_size = image_size
        .checked_add(FILE_HEADER + INFO_HEADER)
        .ok_or("the recorded edge overflows the file size")?;
    // Every size the header carries is a u32 or an i32 there, so each
    // conversion is checked rather than cast: a tampered recording refuses
    // instead of truncating into a field a decoder reads.
    let file_size_field =
        u32::try_from(file_size).map_err(|_| "the file size overflows the header's u32")?;
    let width_field =
        i32::try_from(width).map_err(|_| "the recorded width overflows the header's i32")?;
    let height_field =
        i32::try_from(height).map_err(|_| "the recorded height overflows the header's i32")?;
    let image_size_field =
        u32::try_from(image_size).map_err(|_| "the image size overflows the header's u32")?;
    let mut out = Vec::with_capacity(file_size);
    // The file header: the magic, the file size, the reserved pair and the
    // pixel-data offset. The pin's decoder reads the offset to find the rows;
    // the reserved pair is zero in every BMP this repository has seen.
    out.extend_from_slice(b"BM");
    push_u32(&mut out, file_size_field);
    push_u32(&mut out, 0);
    push_u32(&mut out, (FILE_HEADER + INFO_HEADER) as u32);
    // The info header: 40 bytes, the recorded edge, one plane, 24 bits per
    // pixel, `BI_RGB` compression, the image size, and the zero resolution,
    // colours-used and important-colours fields the committed body carries.
    // A positive height is what makes the BMP bottom-up: the file's first row
    // is the image's bottom row.
    push_u32(&mut out, INFO_HEADER as u32);
    push_i32(&mut out, width_field);
    push_i32(&mut out, height_field);
    push_u16(&mut out, 1);
    push_u16(&mut out, 24);
    push_u32(&mut out, 0);
    push_u32(&mut out, image_size_field);
    push_i32(&mut out, 0);
    push_i32(&mut out, 0);
    push_u32(&mut out, 0);
    push_u32(&mut out, 0);
    // The rows, bottom-up. The pin's builder writes map row `y` to bitmap row
    // `height - y - 1` (`GenericSystemDrawing.cs` 300), so map row 0 sits at
    // the bitmap's bottom row and the BMP's bottom-up order puts it first in
    // the file: file row `k` carries map row `k`, pixels left to right, each
    // its three colour bytes BGR — the grayscale pixel's `(g, g, g)` in the
    // pin's palette entry 280. Ferroan's encoder reaches the same layout the
    // other way round, a top-to-bottom buffer whose last row is the file's
    // first; the agreement between the two is the measurement.
    let padding = stride - width * 3;
    for map_row in 0..height {
        for x in 0..width {
            let gray = grayscale_index(values[(x + 2 * map_row) % values.len()]);
            out.push(gray);
            out.push(gray);
            out.push(gray);
        }
        out.extend(std::iter::repeat_n(0u8, padding));
    }
    Ok(out)
}

/// The channel size the recording's `grayscale bitmap` line answers, the
/// `16x16` of `grayscale bitmap 16x16 colortype 6 …`: the bitmap every
/// grayscale save encodes, and the ladder map's own size, the oracle building
/// both from the one 16x16 channel. The edge is refused outside the
/// production `terrain.image-edge` range before `build_body` allocates from
/// it, so a tampered recording cannot authorize a body the arithmetic would
/// still carry.
fn recorded_edge(cases: &str) -> Result<(usize, usize), String> {
    let line = cases
        .lines()
        .find(|line| line.starts_with("grayscale bitmap "))
        .ok_or("the recording has no `grayscale bitmap` line")?;
    let fields: Vec<&str> = line.split_whitespace().collect();
    let edge = fields
        .get(2)
        .ok_or("the `grayscale bitmap` line carries no edge")?;
    let (width, height) = edge
        .split_once('x')
        .ok_or_else(|| format!("the recorded edge {edge:?} is not WxH"))?;
    let width: usize = width
        .parse()
        .map_err(|error| format!("the recorded width {width:?}: {error}"))?;
    let height: usize = height
        .parse()
        .map_err(|error| format!("the recorded height {height:?}: {error}"))?;
    // The production bound, refused here before `build_body` allocates from
    // the numbers: the checked multiplications below stop an overflow, not a
    // large-but-representable edge, and `10000x10000` is eleven characters
    // of recording that would otherwise authorize a 300 MB body and the loop
    // over it — with `--write`, written to the fixture path. A zero edge is
    // inside this refusal, not a case of its own.
    if !(EDGE_FLOOR..=EDGE_CEILING).contains(&width)
        || !(EDGE_FLOOR..=EDGE_CEILING).contains(&height)
    {
        return Err(format!(
            "the recording records a {width}x{height} channel; `terrain.image-edge` bounds each side at {EDGE_FLOOR} to {EDGE_CEILING} pixels and the generator allocates its body from the edge"
        ));
    }
    Ok((width, height))
}

/// The eighteen ladder elevations the recording's `ladder-values` line
/// carries, colon-joined so the line stays one field wide whatever the
/// values' own text (`Oracle.Invariant`). The oracle tiles them over the
/// channel at `(x + 2y) % 18`, asymmetric in x and in y, so a transposed or a
/// vertically flipped reading moves the digest instead of passing; the count
/// is the oracle's contract, the same the item's `ladder_map` test helper
/// asserts.
fn ladder_values(cases: &str) -> Result<Vec<f32>, String> {
    let line = cases
        .lines()
        .find(|line| line.starts_with("ladder-values "))
        .ok_or("the recording has no `ladder-values` line")?;
    let fields: Vec<&str> = line.split_whitespace().collect();
    let joined = fields
        .get(1)
        .ok_or("the `ladder-values` line carries no values")?;
    let values: Vec<f32> = joined
        .split(':')
        .map(|value| {
            value
                .parse::<f32>()
                .map_err(|error| format!("ladder value {value}: {error}"))
        })
        .collect::<Result<Vec<f32>, String>>()?;
    if values.len() != 18 {
        return Err(format!(
            "the recording carries {} ladder values, not the eighteen the oracle tiles",
            values.len()
        ));
    }
    Ok(values)
}

/// The pin's grayscale rule for one elevation, `CreateGrayscaleBitmapFromMap`
/// (`GenericSystemDrawing.cs` 269–304) at Pin10 `7dbaf74dd6`: `(int)map[x, y]
/// * 2` at 292, then the clamp at 295–298 into the palette's 256 entries, and
/// the palette entry `(byte)i, (byte)i, (byte)i, 255` at 280.
///
/// The cast is C#'s, not Rust's: `(int)` on a float compiles to `cvttsd2si`,
/// which answers the integer indefinite value (`i32::MIN`) for NaN, both
/// infinities and every magnitude the destination cannot hold, and the `* 2`
/// that follows is unchecked, so `i32::MIN * 2` wraps to 0 and the clamp sends
/// it to gray 0. Rust's `as` saturates instead, so the two are written out
/// rather than left to the language — the same transcription
/// `grayscale_index` in `crates/ferroan-scene/src/terrain_image.rs` makes of
/// the same C#, kept here rather than shared so this writer stays independent
/// of the code under test. The ladder carries no NaN or infinity, so the
/// branch is the rule's completeness and not a case the fixture reaches.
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
    } else if doubled >= PALETTE {
        (PALETTE - 1) as u8
    } else {
        doubled as u8
    }
}

fn push_u16(out: &mut Vec<u8>, value: u16) {
    out.extend_from_slice(&value.to_le_bytes());
}

fn push_i32(out: &mut Vec<u8>, value: i32) {
    out.extend_from_slice(&value.to_le_bytes());
}

fn push_u32(out: &mut Vec<u8>, value: u32) {
    out.extend_from_slice(&value.to_le_bytes());
}

/// The SHA-256 hex digest, the shape the recording's digest lines and
/// `digest.txt` carry.
fn sha256_hex(bytes: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(bytes);
    hasher
        .finalize()
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The generator reproduces the committed body byte for byte, and the
    /// committed body is the one the recording's `bmp-ferroan-save` line
    /// carries the size and SHA-256 of — the line the oracle wrote when it
    /// read the committed file at Pin10 `7dbaf74dd6`. Expected values come
    /// from the recording and the committed file, never from the encoder under
    /// test: this module shares no code with `save_terrain_bmp`.
    #[test]
    fn the_generator_reproduces_the_committed_body() {
        let body = build_body().unwrap_or_else(|error| panic!("the generator: {error}"));
        let committed = std::fs::read(repo_root().join(FIXTURES).join(BODY))
            .unwrap_or_else(|error| panic!("{BODY}: {error}"));
        assert_eq!(
            body, committed,
            "the generator's body is the committed body"
        );
        let cases = std::fs::read_to_string(repo_root().join(FIXTURES).join(CASES))
            .unwrap_or_else(|error| panic!("cases.txt: {error}"));
        let line = cases
            .lines()
            .find(|line| line.starts_with("bmp-ferroan-save "))
            .unwrap_or_else(|| panic!("the recording has no `bmp-ferroan-save` line"))
            .split_whitespace()
            .map(str::to_owned)
            .collect::<Vec<String>>();
        assert_eq!(line[1].parse::<usize>().unwrap(), committed.len());
        assert_eq!(
            line[2],
            sha256_hex(&committed),
            "the body the recording read is the committed body"
        );
    }

    /// The committed body is the layout it claims to be: the 54-byte header
    /// over a 16x16 24-bit bottom-up channel with the fields the fixture
    /// README names, and the recording's eight grayscale cells at the file
    /// positions the pin's row flip puts them in — bitmap cell `(x, y)` is
    /// map row `height - 1 - y`, and file row `k` carries map row `k`, so the
    /// cell sits at `54 + (height - 1 - y) * stride + x * 3`. Expected values
    /// come from the recording's `grayscale bitmap` line, the pin's own
    /// builder's answer reached by reflection; the generator's body is held to
    /// the same bytes by the test above.
    #[test]
    fn the_bmp_body_is_the_layout_it_claims_to_be() {
        let bytes = std::fs::read(repo_root().join(FIXTURES).join(BODY))
            .unwrap_or_else(|error| panic!("{BODY}: {error}"));
        let cases = std::fs::read_to_string(repo_root().join(FIXTURES).join(CASES))
            .unwrap_or_else(|error| panic!("cases.txt: {error}"));
        let (width, height) = recorded_edge(&cases).unwrap_or_else(|error| {
            panic!("the recorded edge: {error}");
        });
        let stride = width * 3;
        assert_eq!(stride % 4, 0, "the committed row carries no padding");
        let u16_at = |at: usize| u16::from_le_bytes(bytes[at..at + 2].try_into().unwrap());
        let u32_at = |at: usize| u32::from_le_bytes(bytes[at..at + 4].try_into().unwrap());
        let i32_at = |at: usize| i32::from_le_bytes(bytes[at..at + 4].try_into().unwrap());
        assert_eq!(&bytes[0..2], b"BM", "the file magic");
        assert_eq!(u32_at(2), bytes.len() as u32, "the file size");
        assert_eq!(u32_at(6), 0, "the reserved pair");
        assert_eq!(u32_at(10), 54, "the pixel-data offset");
        assert_eq!(u32_at(14), 40, "the info header's size");
        assert_eq!(i32_at(18), width as i32, "the width");
        assert_eq!(i32_at(22), height as i32, "the height, positive: bottom-up");
        assert_eq!(u16_at(26), 1, "one plane");
        assert_eq!(u16_at(28), 24, "24 bits per pixel");
        assert_eq!(u32_at(30), 0, "BI_RGB compression");
        assert_eq!(u32_at(34), (stride * height) as u32, "the image size");
        assert_eq!(i32_at(38), 0, "the x resolution");
        assert_eq!(i32_at(42), 0, "the y resolution");
        assert_eq!(u32_at(46), 0, "the colours used");
        assert_eq!(u32_at(50), 0, "the important colours");
        assert_eq!(bytes.len(), 54 + stride * height, "the whole file");
        // The recording's eight cells, each an opaque gray the pin's builder
        // wrote, at the file positions above.
        let line = cases
            .lines()
            .find(|line| line.starts_with("grayscale bitmap "))
            .unwrap_or_else(|| panic!("the recording has no `grayscale bitmap` line"))
            .split_whitespace()
            .map(str::to_owned)
            .collect::<Vec<String>>();
        let cells_at = line
            .iter()
            .position(|field| field == "cells")
            .unwrap_or_else(|| panic!("the `grayscale bitmap` line has no `cells`"))
            + 1;
        let cells = &line[cells_at..];
        assert!(!cells.is_empty(), "the recording named no cells");
        for entry in cells {
            let (point, colour) = entry
                .split_once('=')
                .unwrap_or_else(|| panic!("cell {entry} has no '='"));
            let (x, y) = point
                .trim_start_matches('(')
                .trim_end_matches(')')
                .split_once(',')
                .unwrap_or_else(|| panic!("point {point} has no ','"));
            let x: usize = x.parse().unwrap_or_else(|error| panic!("x {x}: {error}"));
            let y: usize = y.parse().unwrap_or_else(|error| panic!("y {y}: {error}"));
            let channels: Vec<u8> = colour
                .split(',')
                .map(|value| {
                    value
                        .parse::<u8>()
                        .unwrap_or_else(|e| panic!("channel {value}: {e}"))
                })
                .collect();
            assert_eq!(channels.len(), 4, "a cell is RGBA");
            assert_eq!(
                channels,
                vec![channels[0], channels[0], channels[0], 255],
                "the grayscale bitmap's cell {entry} is not an opaque gray"
            );
            assert!(
                x < width && y < height,
                "cell {entry} is outside the channel"
            );
            let at = 54 + (height - 1 - y) * stride + x * 3;
            assert_eq!(
                &bytes[at..at + 3],
                &[channels[2], channels[1], channels[0]],
                "cell {entry} is not the colour the pin's builder wrote at its file position"
            );
        }
    }

    /// The recorded edge is refused outside the production `terrain.image-edge`
    /// range before `build_body` allocates from it: the recording carries a
    /// handful of characters, the body it would authorize is
    /// `width * height * 3 + 54` bytes, and the checked conversions catch an
    /// overflow, not a magnitude. Both ends of the bound refuse with the id
    /// named, a zero edge is inside the floor's refusal, and the bound's own
    /// ends answer — the recording's 16 and the ceiling's 4096.
    #[test]
    fn the_recorded_edge_is_bounded_before_any_allocation() {
        let over = recorded_edge("grayscale bitmap 4097x16 colortype 6\n")
            .expect_err("the ceiling refuses");
        assert!(
            over.contains("terrain.image-edge"),
            "the ceiling's refusal names the bound: {over}"
        );
        let under =
            recorded_edge("grayscale bitmap 15x15 colortype 6\n").expect_err("the floor refuses");
        assert!(
            under.contains("terrain.image-edge"),
            "the floor's refusal names the bound: {under}"
        );
        let zero = recorded_edge("grayscale bitmap 0x0 colortype 6\n")
            .expect_err("the floor refuses a zero edge too");
        assert!(zero.contains("terrain.image-edge"), "{zero}");
        let (width, height) = recorded_edge("grayscale bitmap 16x4096 colortype 6\n")
            .expect("the bound's own ends answer");
        assert_eq!((width, height), (16, 4096));
    }
}
