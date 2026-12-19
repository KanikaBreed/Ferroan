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
//   Source/OpenSim.Region.CoreModules/World/Terrain/FileLoaders/LLRAW.cs
//     (HeightmapLookupValue 36-51, BuildLookupHeightTable 60-72,
//      LoadStream 152-179, SaveStream 189-250, FileExtension 252-255,
//      SupportedHeight 256-259, SupportsTileSave 278-281,
//      SupportsExtendedTileSave 283-286, ToString 272-275)
//   Source/OpenSim.Region.CoreModules/World/Terrain/TerrainModule.cs
//     (the loader table's `.raw` row 738, LoadFromStream 440-448,
//      SaveToStream 562-580)
//   Source/OpenSim.Region.Framework/Scenes/TerrainChannel.cs (the indexer 142-156)
//   Source/OpenSim.Framework/TerrainData.cs (the constructor 482-497, the
//     indexer 99-112)
//   OpenSim-NGC/OpenSim-Tranquillity @ 7dbaf74dd6d4c520d31875b7e37a31fade29323a
// Ferroan changes: Copyright (c) 2026 Ferroan contributors,
// SPDX-License-Identifier: MIT

//! The terrain LLRAW loader (Q731, P5.18o).
//!
//! `.raw` is the Linden raw heightmap: thirteen bytes per cell, the first two
//! the height (`byte0 * (byte1 / 128)`, `LLRAW.cs` 172), the other eleven
//! skipped, and no dimension of its own — `LoadStream` (152-179) guesses the
//! square from the file length: the integer cell count's square root, truncated
//! to a multiple of 256 and raised to 256 when smaller, read with the file's
//! first row landing in the channel's last. [`load_llraw`] is that guess and
//! read. A file shorter than the square its length implies runs out of stream
//! inside the read, and which call runs out decides the answer: at a cell's
//! `ReadByte` (172) the pin's `BinaryReader` throws `EndOfStreamException`, and
//! at the last cell's `ReadBytes(11)` (173) it does not, because that call
//! answers the bytes a stream has instead. The eleven lengths one to eleven
//! bytes under the full square are the second kind — the last cell's two height
//! bytes are still in range, its skip short-reads, and the pin answers a
//! complete 256×256 channel, the bytes the stream ran out of being skip bytes
//! that carry no height. `skip` short-reads the same way, as `raw32`'s does,
//! and the recording pins both ends of that window and the first refusing
//! length below it. A square trimmed above 4096 reports
//! [`terrain.edge`](../../../docs/limits/terrain.edge.md) and is refused here,
//! as the RAW32 square is (Q401), while the pin allocates it.
//! The channel's own rules leave no trace on a load: a product of bytes is
//! never NaN or infinity, so the setter drops nothing (152-153), and the data
//! setter's equal-cell skip leaves the +0 a zero height lands on as +0.
//!
//! [`save_llraw`] is `SaveStream` (189-250): every cell's height, negatives
//! clamped to 0 as 204 does, finds an entry of a 65,536-row lookup table
//! (60-72) by the runtime's own binary search shape (213-217) and writes that
//! entry's index as red and green with the pin's fixed eleven other bytes. The
//! table holds every encoding `(i, j)` of every product `i * j` under 256 by
//! 256, valued `i * (j / 128)`, sorted by value — and several entries answer
//! the same height (zero alone has 511), so which one the search lands on
//! decides the bytes. The sort is `Array.Sort`, which is not stable: the
//! arrangement it leaves is part of the format's observable output,
//! [`crate::dotnet_sort`] reproduces the runtime's introsort step for step, and
//! `fixtures/llraw` records the pin's arrangement and the index every outcome
//! class picks ([docs/found/Q731.md](../../../docs/found/Q731.md) records the
//! measurement).
//!
//! A loaded height is always a table value — `byte0 * byte1 / 128` is a product
//! over 128 — so a map that came from this loader only ever saves in the
//! search's found case. Heights from elsewhere (brushes, the initial map) can
//! fall in a gap or above the table, and the recording carries those classes
//! too.
//!
//! The loader table itself, `LoadFromStream`'s `Merge` and `SaveToStream`'s
//! `SupportedHeight > MaxHeight()` gate are P5.18i (Q733), and the download and
//! upload that feed these bytes are P5.18e (Q737) and P5.18j (Q735). Nothing
//! here calls them and nothing here is called by production yet, as
//! [`crate::raw32::load_raw32_section`] is not. The offset `LoadFile` (88-150)
//! and the tile-save `SaveFile` overloads (262-268, 288-291) belong to those
//! rows and are not ported. [`is_llraw_name`] is the predicate the table's
//! `.raw` row answers, with the same ordinal decision
//! [`crate::raw32::is_raw32_name`] records (TB214, D153).

use std::cmp::Ordering;
use std::sync::OnceLock;

use crate::dotnet_sort;
use crate::error::TerrainError;
use crate::height::Heightmap;

/// `Constants.RegionSize`, the square's trim step (`LLRAW.cs` 158).
const REGION: i32 = 256;

/// The bytes one cell holds: two height bytes and eleven the loader skips
/// (`LLRAW.cs` 172-173).
const CELL: usize = 13;

/// The height divisor (`LLRAW.cs` 68, 132, 172).
const DIVISOR: f32 = 128.0;

/// The lookup table's row count: `256 * 256` encodings (`LLRAW.cs` 62).
const TABLE_LEN: usize = 256 * 256;

/// The `.raw` suffix the loader table registers (`TerrainModule.cs` 738).
///
/// The pin's `EndsWith` is culture-sensitive; Ferroan matches the suffix with
/// ordinal `ends_with` and refuses a name that matches `.raw` only through an
/// ICU ignorable code point, the decision [`crate::raw32::is_raw32_name`]
/// records (TB214, D153).
pub fn is_llraw_name(filename: &str) -> bool {
    filename.ends_with(".raw")
}

/// Decode one LLRAW blob the way `LLRAW.LoadStream` (152-179) fills a
/// `TerrainChannel`.
///
/// The square comes from the length: the cell count's square root truncated to
/// a multiple of 256 and at least 256. A square above [`crate::height::MAX_EDGE`] reports
/// [`terrain.edge`](../../../docs/limits/terrain.edge.md) and returns
/// [`TerrainError::Edge`] before the cell buffer is allocated; the pin allocates
/// that square. A length whose square root will not cast to an `int` is
/// [`TerrainError::Llraw`], as the RAW32 guard is. A file that runs out of
/// stream at a cell's `ReadByte` is [`TerrainError::Llraw`] where the pin's
/// `BinaryReader` throws `EndOfStreamException`, and the recording names the
/// pin's exception. Every length under the full square runs out of stream
/// except the eleven one to eleven bytes under it: there the last cell's
/// `ReadBytes(11)` short-reads and both sides answer a complete channel.
pub fn load_llraw(bytes: &[u8]) -> Result<Heightmap, TerrainError> {
    let edge = trimmed_edge(bytes.len())?;
    let side = usize::try_from(edge).map_err(|_| TerrainError::Llraw)?;
    let count = side.checked_mul(side).ok_or(TerrainError::Llraw)?;
    let mut cells = vec![0.0f32; count];
    let mut pos = 0usize;
    for y in 0..edge {
        for x in 0..edge {
            // `bs.ReadByte() * (bs.ReadByte() / 128.0f)` (172): the left byte
            // first, both exact as floats, the product exact under 2^17 and
            // the halving exact, so the height is `byte0 * byte1 / 128` with
            // no rounding anywhere.
            let whole = read_byte(bytes, &mut pos)?;
            let part = read_byte(bytes, &mut pos)?;
            skip(bytes, &mut pos, CELL - 2);
            let value = f32::from(whole) * (f32::from(part) / DIVISOR);
            // The file's first row lands in the channel's last (172): the
            // row is `edge - 1 - y`, and `y * edge + x` is the order
            // [`Heightmap::cells`] keeps.
            let row = usize::try_from(edge - 1 - y).map_err(|_| TerrainError::Llraw)?;
            let column = usize::try_from(x).map_err(|_| TerrainError::Llraw)?;
            cells[row * side + column] = value;
        }
    }
    Ok(Heightmap::from_cells(edge, edge, cells))
}

/// Encode one heightmap the way `LLRAW.SaveStream` (189-250) writes a stream.
///
/// The thirteen bytes per cell are the pin's: the chosen entry's index as red
/// and green, blue 20, four zeros, four `0xFF`s, then red and green again. The
/// row flip is the load's inverse (201). A map with a side at or below zero
/// writes nothing, as the pin's loops do. The map's own invariant — every cell
/// present — is what makes the indexing total.
pub fn save_llraw(map: &Heightmap) -> Vec<u8> {
    let table = lookup_table();
    let width = usize::try_from(map.width().max(0)).unwrap_or_default();
    let height = usize::try_from(map.height().max(0)).unwrap_or_default();
    let cells = map.cells();
    let mut out = Vec::with_capacity(width.saturating_mul(height).saturating_mul(CELL));
    for y in 0..height {
        // `map[x, (map.Height - 1) - y]` (201): the file's first row is the
        // channel's last.
        let row = height - 1 - y;
        for x in 0..width {
            let Some(&value) = cells.get(row * width + x) else {
                break;
            };
            let index = chosen_index(table, value);
            let red = u8::try_from(index & 0xFF).unwrap_or_default();
            let green = u8::try_from((index >> 8) & 0xFF).unwrap_or_default();
            // 233-245: red, green, blue 20, four zeros, four 0xFFs, red, green.
            out.extend_from_slice(&[red, green, 20, 0, 0, 0, 0, 255, 255, 255, 255, red, green]);
        }
    }
    out
}

/// One `HeightmapLookupValue` (`LLRAW.cs` 36-51): the original slot's index and
/// the height it encodes.
#[derive(Clone, Copy, Debug)]
struct LookupValue {
    /// `i + j * 256`, the slot the build loop wrote it to (68).
    index: u16,
    /// `(float)((double)i * ((double)j / 128.0d))` (68), exact for every
    /// `i, j < 256`: the product is under 2^17 and the halving a power of two.
    value: f32,
}

/// The table `SaveStream` builds on first use and drops after each save
/// (191-192, 249). The build is deterministic, so one cached table answers the
/// same one every rebuild would; the sort is the runtime's introsort, ported.
fn lookup_table() -> &'static [LookupValue] {
    static TABLE: OnceLock<Vec<LookupValue>> = OnceLock::new();
    TABLE.get_or_init(build_lookup_table)
}

/// `BuildLookupHeightTable` (60-72): every `(i, j)` pair under 256 by 256, in
/// slot order, sorted by value with the runtime's own sort.
fn build_lookup_table() -> Vec<LookupValue> {
    let mut table = Vec::with_capacity(TABLE_LEN);
    for j in 0..256u32 {
        for i in 0..256u32 {
            table.push(LookupValue {
                index: (i + j * 256) as u16,
                value: ((i as f64) * ((j as f64) / 128.0)) as f32,
            });
        }
    }
    // The pin's loop is `for i { for j { table[i + (j * 256)] } }`, so slot
    // `i + j * 256` holds `(i, j)`; walking `j` outer and pushing in slot order
    // fills the same slots.
    dotnet_sort::sort(&mut table, |a, b| value_order(a.value, b.value));
    table
}

/// `float.CompareTo` over two table values or a value and the search target:
/// NaN above every number and equal to itself, −0 equal to +0. The table's
/// values are finite and non-negative, so the ordering is the plain one; the
/// NaN arms stand for a target a degenerate map could carry, which the clamp at
/// 204 does not catch.
fn value_order(a: f32, b: f32) -> Ordering {
    match a.partial_cmp(&b) {
        Some(order) => order,
        None if a.is_nan() && b.is_nan() => Ordering::Equal,
        None if a.is_nan() => Ordering::Greater,
        None => Ordering::Less,
    }
}

/// `SaveStream`'s search (213-217): the index the pin writes for a cell at
/// `target`. The clamp is 204's; the search is the runtime's binary search
/// shape, and a miss takes the entry below the insertion point, `~index - 1`
/// as 215 writes it.
fn chosen_index(table: &[LookupValue], target: f32) -> u16 {
    let clamped = if target < 0.0 { 0.0 } else { target };
    let found = binary_search(table, clamped);
    let position = if found < 0 { (!found) - 1 } else { found };
    // The position is inside the table for every target the clamp admits: a
    // target at or above zero is never below the table's first row, and a miss
    // above the last row takes that row (the probe's `above max` case).
    let position = usize::try_from(position).unwrap_or(table.len() - 1);
    table[position].index
}

/// `Array.BinarySearch` over the sorted table: the window's middle, Equal
/// answers the index, Less narrows above, Greater below, and a miss answers
/// `~low`, the runtime's own probe sequence.
fn binary_search(table: &[LookupValue], target: f32) -> i32 {
    let mut low: i32 = 0;
    let mut high = i32::try_from(table.len()).unwrap_or(i32::MAX) - 1;
    while low <= high {
        let mid = low + ((high - low) >> 1);
        let order = value_order(table[mid as usize].value, target);
        if order == Ordering::Equal {
            return mid;
        }
        if order == Ordering::Less {
            low = mid + 1;
        } else {
            high = mid - 1;
        }
    }
    !low
}

/// `LoadStream`'s dimension guess (154-160): the square root of the integer
/// cell count, truncated toward zero, minus its remainder over 256, and at
/// least 256. A square above [`crate::height::MAX_EDGE`] reports `terrain.edge` and returns
/// [`TerrainError::Edge`]; the pin allocates that square, as it does for RAW32,
/// and this loader refuses it (Q401). A length whose square root will not cast
/// to an `int` is [`TerrainError::Llraw`]: the C# cast is undefined there and
/// the guard refuses it, as [`crate::raw32`]'s does.
fn trimmed_edge(byte_len: usize) -> Result<i32, TerrainError> {
    let cells = byte_len / CELL;
    let dimension = (cells as f64).sqrt();
    if !dimension.is_finite() || dimension < 0.0 || dimension > f64::from(i32::MAX) {
        return Err(TerrainError::Llraw);
    }
    let dim = dimension.floor() as i32;
    // The C# `%` on the non-negative `(int)dimension` is this remainder.
    let mut trimmed = dim - dim.rem_euclid(REGION);
    if trimmed < REGION {
        trimmed = REGION;
    }
    crate::height::check_edge(trimmed)?;
    Ok(trimmed)
}

/// One byte of a cell, the pin's `ReadByte`, which throws at the end of the
/// stream.
fn read_byte(bytes: &[u8], pos: &mut usize) -> Result<u8, TerrainError> {
    let Some(&byte) = bytes.get(*pos) else {
        return Err(TerrainError::Llraw);
    };
    *pos += 1;
    Ok(byte)
}

/// The eleven skipped bytes, the pin's `ReadBytes(11)` (173), which answers the
/// bytes a stream has instead of throwing at the end: at the lengths one to
/// eleven bytes under the full square the last cell's skip short-reads and the
/// pin still answers a complete 256×256 channel, the bytes the stream runs out
/// of being skip bytes that carry no height. A well-formed square always holds
/// all eleven (the read consumed `trimmed * trimmed * 13` bytes and
/// `trimmed * trimmed <= len / 13`), so the short-read stands for the lengths
/// the trim guard does not refuse. `raw32::skip` is the same shape, for the
/// same reason.
fn skip(bytes: &[u8], pos: &mut usize, count: usize) {
    let room = bytes.len().saturating_sub(*pos);
    *pos += count.min(room);
}

#[cfg(test)]
mod tests {
    use super::*;

    // -----------------------------------------------------------------------
    // The recording. `fixtures/llraw/cases.txt` is what the pinned loaders
    // answered at Pin10 `7dbaf74dd6`, written by `cargo xtask llraw generate`,
    // and `body.raw`, `trim.raw`, `short.raw`, `empty.raw` are its inputs and
    // `save-ladder.raw` the pin's save bytes. Every assertion below compares
    // Ferroan with that recording; none compares Ferroan with Ferroan.
    // -----------------------------------------------------------------------

    fn fixture(name: &str) -> std::path::PathBuf {
        std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../fixtures/llraw")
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

    /// The `(x,y)=value` entries a recording line wrote after its `cells` key.
    fn cells_after(fields: &[String]) -> Vec<String> {
        let at = fields
            .iter()
            .position(|field| field == "cells")
            .unwrap_or_else(|| panic!("the recording line has no `cells`"))
            + 1;
        fields[at..].to_vec()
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

    /// `Oracle.ChannelDigest`: SHA-256 over every cell's little-endian float
    /// bits, y outer and x inner, which is the order [`Heightmap::cells`] keeps.
    fn channel_digest(map: &Heightmap) -> String {
        let mut bytes = Vec::with_capacity(map.cells().len() * 4);
        for value in map.cells() {
            bytes.extend_from_slice(&value.to_le_bytes());
        }
        sha256_hex(&bytes)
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

    /// The twenty ladder values, in the order the fixture names them.
    fn ladder_values(cases: &str) -> Vec<f32> {
        let line = recorded(cases, "ladder-values ");
        line[1]
            .split(':')
            .map(|value| {
                value
                    .parse::<f32>()
                    .unwrap_or_else(|error| panic!("ladder value {value}: {error}"))
            })
            .collect()
    }

    /// A channel tiling `values` at (x + 2y) mod values.Length, the map the
    /// recording's saves are made from. The index is asymmetric in x and in y,
    /// so a transposed or a vertically flipped reading moves the bytes instead
    /// of passing.
    fn tiled_map(width: i32, height: i32, values: &[f32]) -> Heightmap {
        let width = width as usize;
        let height = height as usize;
        let mut cells = vec![0.0f32; width * height];
        for y in 0..height {
            for x in 0..width {
                cells[y * width + x] = values[(x + 2 * y) % values.len()];
            }
        }
        Heightmap::from_cells(width as i32, height as i32, cells)
    }

    /// The body's documented layout, regenerated: the eighteen special cells on
    /// the channel's bottom row and the sweep everywhere else.
    fn body_pattern() -> Vec<u8> {
        // (b0, b1) per special x, in x order 0..=16 then 255.
        let specials: [(u8, u8); 18] = [
            (0, 0),
            (1, 1),
            (128, 1),
            (16, 8),
            (1, 128),
            (64, 2),
            (2, 64),
            (0, 100),
            (100, 0),
            (200, 51),
            (127, 64),
            (254, 32),
            (128, 64),
            (255, 128),
            (100, 128),
            (127, 255),
            (251, 255),
            (255, 255),
        ];
        let sweep = |x: u32, cy: u32| -> (u8, u8) {
            (
                ((37 * x + 91 * cy + 11) % 256) as u8,
                ((53 * x + 17 * cy + 29) % 256) as u8,
            )
        };
        let mut out = Vec::with_capacity(256 * 256 * CELL);
        for fy in 0..256u32 {
            // The file's first row lands in the channel's last row.
            let cy = 255 - fy;
            for x in 0..256u32 {
                let (b0, b1) = if cy == 0 {
                    match x {
                        0..=16 => specials[x as usize],
                        255 => specials[17],
                        _ => sweep(x, cy),
                    }
                } else {
                    sweep(x, cy)
                };
                out.extend_from_slice(&[b0, b1, 20, 0, 0, 0, 0, 255, 255, 255, 255, b0, b1]);
            }
        }
        out
    }

    /// The committed body is the layout the fixture README documents, so a
    /// fixture cannot be regenerated against bytes the run invented.
    #[test]
    fn the_body_is_the_pattern_it_claims_to_be() {
        let body = input("body.raw");
        assert_eq!(body.len(), 256 * 256 * CELL);
        assert_eq!(
            body,
            body_pattern(),
            "body.raw is not the documented layout"
        );
        let line = recorded(&cases(), "body ");
        assert_eq!(line[1], "851968");
        assert_eq!(line[2], sha256_hex(&body));
    }

    /// The recording names the pin that answered it and the size and SHA-256
    /// of every committed input; `the_body_is_the_pattern_it_claims_to_be`
    /// holds the body to its own line. This holds the rest to theirs, so an
    /// input swapped after the commit reddens here and not only in the
    /// oracle's verify, and a recording regenerated at another pin reddens
    /// here too.
    #[test]
    fn the_inputs_are_the_bytes_the_recording_names() {
        let cases = cases();
        let line = recorded(&cases, "pin ");
        assert_eq!(line[1], "7dbaf74dd6d4c520d31875b7e37a31fade29323a");
        for (name, len) in [("trim", 257 * 257 * CELL), ("short", 100), ("empty", 0)] {
            let bytes = input(&format!("{name}.raw"));
            assert_eq!(bytes.len(), len, "{name}.raw is not the size above");
            let line = recorded(&cases, &format!("{name} "));
            assert_eq!(line[1], len.to_string(), "{name}.raw's recorded size");
            assert_eq!(
                line[2],
                sha256_hex(&bytes),
                "{name}.raw is not the recorded bytes"
            );
        }
    }

    #[test]
    fn the_body_loads_to_the_pins_channel() {
        let map = load_llraw(&input("body.raw")).unwrap();
        assert_eq!(map.width(), 256);
        assert_eq!(map.height(), 256);
        let line = recorded(&cases(), "load body ");
        assert_eq!(line[3], "256x256");
        assert_eq!(channel_digest(&map), line[4]);
        assert_recorded_cells(&map, &cells_after(&line));
    }

    #[test]
    fn a_trimmed_square_trims_to_the_first_region() {
        // 257x257 cells' worth: the square root lands on 257, the trim to a
        // multiple of 256 takes it to 256, and the trailing 6,669 bytes are
        // never read. The channel is the body's.
        let trim = input("trim.raw");
        assert_eq!(trim.len(), 257 * 257 * CELL);
        let map = load_llraw(&trim).unwrap();
        let line = recorded(&cases(), "load trim ");
        assert_eq!(line[3], "256x256");
        assert_eq!(channel_digest(&map), line[4]);
        let body = load_llraw(&input("body.raw")).unwrap();
        assert_eq!(channel_digest(&body), recorded(&cases(), "load body ")[4]);
    }

    #[test]
    fn trailing_bytes_are_ignored() {
        // Two bytes past the square: the integer division by 13 still answers
        // 65,536 cells, so the square is 256 and the tail is never read. The
        // oracle derives the same two bytes from the committed body in both
        // modes.
        let mut body = input("body.raw");
        body.push(0xA5);
        body.push(0x2B);
        let map = load_llraw(&body).unwrap();
        let line = recorded(&cases(), "load tail ");
        assert_eq!(line[3], "256x256");
        assert_eq!(channel_digest(&map), line[4]);
    }

    #[test]
    fn a_short_file_fails() {
        let err = load_llraw(&input("short.raw")).unwrap_err();
        assert!(matches!(err, TerrainError::Llraw));
        let line = recorded(&cases(), "load short ").join(" ");
        assert!(
            line.contains("EndOfStreamException"),
            "the recording does not name the pin's exception: {line}"
        );
    }

    #[test]
    fn an_empty_file_fails() {
        let err = load_llraw(&input("empty.raw")).unwrap_err();
        assert!(matches!(err, TerrainError::Llraw));
        let line = recorded(&cases(), "load empty ").join(" ");
        assert!(
            line.contains("EndOfStreamException"),
            "the recording does not name the pin's exception: {line}"
        );
    }

    /// The short-read window the pin's `ReadBytes(11)` (173) leaves: a body one
    /// to eleven bytes under the full square still answers a complete
    /// 256×256 channel, because the bytes the stream runs out of are the last
    /// cell's skip bytes and carry no height. The oracle derives both ends of
    /// the window from the committed body in both modes and records each
    /// derived input's own length and SHA-256 beside the committed inputs'
    /// lines, so the window is pinned by the recording and not by the
    /// arithmetic here: `cut1` is the top, where ten of the eleven skip bytes
    /// remain, and `cut11` the bottom, where none do.
    #[test]
    fn the_missing_skip_bytes_short_read_as_the_pins_does() {
        let cases = cases();
        let body = input("body.raw");
        let whole = recorded(&cases, "load body ")[4].to_owned();
        for (name, missing) in [("cut1", 1usize), ("cut11", 11)] {
            let derived = recorded(&cases, &format!("{name} "));
            assert_eq!(
                derived[1],
                (body.len() - missing).to_string(),
                "{name} is not the body less {missing} bytes"
            );
            let cut = body[..body.len() - missing].to_vec();
            assert_eq!(
                derived[2],
                sha256_hex(&cut),
                "{name} is not the recorded bytes"
            );

            let map = load_llraw(&cut).unwrap();
            let line = recorded(&cases, &format!("load {name} "));
            assert_eq!(
                line[3], "256x256",
                "{name} is not the complete channel the pin answered"
            );
            assert_eq!(
                channel_digest(&map),
                line[4],
                "{name} is not the channel the pin answered"
            );
            assert_recorded_cells(&map, &cells_after(&line));
            // What the window claims: the bytes the stream ran out of are skip
            // bytes, so the channel is the body's own and not a short read's.
            assert_eq!(line[4], whole, "{name} is not the body's own channel");
        }
    }

    /// One byte below the window the last cell's second `ReadByte` (172) is
    /// past the end and the pin throws, which is the refusal `short.raw` and
    /// `empty.raw` already record. The window belongs to `ReadBytes` and not to
    /// `ReadByte`, and this is the length where this loader's refusal starts.
    #[test]
    fn one_byte_below_the_window_the_pins_read_byte_throws() {
        let cases = cases();
        let body = input("body.raw");
        let derived = recorded(&cases, "cut12 ");
        assert_eq!(derived[1], (body.len() - 12).to_string());
        let cut = body[..body.len() - 12].to_vec();
        assert_eq!(derived[2], sha256_hex(&cut));
        let err = load_llraw(&cut).unwrap_err();
        assert!(matches!(err, TerrainError::Llraw));
        let line = recorded(&cases, "load cut12 ").join(" ");
        assert!(
            line.contains("EndOfStreamException"),
            "the recording does not name the pin's exception: {line}"
        );
    }

    #[test]
    fn the_save_matches_the_pins_bytes() {
        let cases = cases();
        let map = tiled_map(16, 16, &ladder_values(&cases));
        let saved = save_llraw(&map);
        let file = input("save-ladder.raw");
        assert_eq!(saved.len(), 16 * 16 * CELL);
        assert_eq!(saved, file, "the save is not the pin's bytes");
        let line = recorded(&cases, "save ladder wrote ");
        assert_eq!(line[3], saved.len().to_string());
        assert_eq!(line[5], sha256_hex(&saved));
        let head = recorded(&cases, "save ladder head ");
        assert_eq!(
            head[3],
            first_bytes_hex(&saved, 16),
            "the head is not the save's first bytes"
        );
        // The map the pin saved is the map the port tiles: its size and the
        // digest of every cell's float bits, so the save comparison above runs
        // over the recorded input and not merely over bytes that agree.
        let line = recorded(&cases, "map ladder ");
        assert_eq!(line[2], "16");
        assert_eq!(line[3], "16");
        assert_eq!(
            channel_digest(&map),
            line[4],
            "the port tiles a different map than the pin saved"
        );
    }

    fn first_bytes_hex(bytes: &[u8], count: usize) -> String {
        bytes[..count]
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect()
    }

    /// The runs of equal value in the sorted table, as (first position, value).
    fn blocks(table: &[LookupValue]) -> Vec<(usize, f32)> {
        let mut out = Vec::new();
        let mut k = 0;
        while k < table.len() {
            out.push((k, table[k].value));
            while k + 1 < table.len() && table[k + 1].value == table[k].value {
                k += 1;
            }
            k += 1;
        }
        out
    }

    #[test]
    fn the_lookup_table_matches_the_pins_arrangement() {
        let table = lookup_table();
        assert_eq!(table.len(), TABLE_LEN);
        for k in 1..table.len() {
            assert!(
                table[k].value >= table[k - 1].value,
                "the table is not sorted at {k}"
            );
        }
        // What the recording says about the table itself, read beside the
        // facts asserted above: the built row count and its sorted answer.
        let line = recorded(&cases(), "table built ");
        assert_eq!(line[2], TABLE_LEN.to_string());
        assert_eq!(line[4], "true");
        let mut arrangement = Vec::with_capacity(TABLE_LEN * 2);
        for entry in table {
            arrangement.extend_from_slice(&entry.index.to_le_bytes());
        }
        let line = recorded(&cases(), "arrangement ");
        assert_eq!(line[1], TABLE_LEN.to_string());
        assert_eq!(
            line[2],
            sha256_hex(&arrangement),
            "the ported introsort left a different arrangement than the pin's"
        );
        let line = recorded(&cases(), "blocks ");
        let here = blocks(table);
        assert_eq!(line[1], here.len().to_string());
        // The oracle records these in C#'s "R" format, the shortest
        // round-trip spelling; the values, not the spellings, are the claim.
        assert_eq!(
            line[3].parse::<f32>().ok(),
            Some(here[0].1),
            "the first block value is not the pin's"
        );
        assert_eq!(
            line[5].parse::<f32>().ok(),
            Some(here[here.len() - 1].1),
            "the last block value is not the pin's"
        );
    }

    #[test]
    fn the_lookup_outcomes_match_the_pins_search() {
        // The whole outcome domain of the save's search: the index it picks
        // for every block's own value (the found case), then for every value
        // plus one two-hundred-and-fifty-sixth (the gap case), then for 1000
        // (above the table). Equal-height encodings are what decide the saved
        // bytes, and this is every one of the choices.
        let table = lookup_table();
        let here = blocks(table);
        let mut chosen = Vec::with_capacity(here.len() * 2 + 1);
        for (_, value) in &here {
            chosen.push(chosen_index(table, *value));
        }
        for (_, value) in &here {
            chosen.push(chosen_index(table, value + 1.0 / 256.0));
        }
        chosen.push(chosen_index(table, 1000.0));
        let mut bytes = Vec::with_capacity(chosen.len() * 2);
        for index in &chosen {
            bytes.extend_from_slice(&index.to_le_bytes());
        }
        let line = recorded(&cases(), "outcomes ");
        assert_eq!(line[2], here.len().to_string());
        assert_eq!(line[4], here.len().to_string());
        assert_eq!(line[6], "1");
        assert_eq!(
            after_sha(&line),
            sha256_hex(&bytes),
            "the ported search picked a different index than the pin's"
        );
    }

    #[test]
    fn the_round_trip_matches_the_pins() {
        let cases = cases();
        let values = ladder_values(&cases);
        let map = tiled_map(256, 256, &values);
        let saved = save_llraw(&map);
        assert_eq!(saved.len(), 256 * 256 * CELL);
        let line = recorded(&cases, "roundtrip save ");
        assert_eq!(line[2], saved.len().to_string());
        assert_eq!(line[4], sha256_hex(&saved));
        let reloaded = load_llraw(&saved).unwrap();
        let line = recorded(&cases, "roundtrip reload ");
        assert_eq!(line[3], "256x256");
        assert_eq!(channel_digest(&reloaded), line[4]);
        assert_recorded_cells(&reloaded, &cells_after(&line));
    }

    #[test]
    fn the_module_path_is_the_ports_composition() {
        // The oracle drives the pin's own `TerrainModule.LoadFromStream` and
        // `SaveToStream` over a real scene (440-448, 562-580): the channel the
        // scene answers after the body load, and the bytes the module's save
        // writes from that channel. The port has no module and no `Merge` —
        // those are Q733's — but the lines the module measured are
        // compositions this row can answer: `load_llraw` over the body against
        // the channel the viewer received, and `save_llraw` over that channel
        // against the module's own save, which is the found-case arrangement
        // over a real region-size map with the body's ties in it. The load's
        // verdict and the gate's silence are read as the recorded answers they
        // are; the gate branch itself is Q733's and the port deliberately has
        // no counterpart.
        let cases = cases();
        let map = load_llraw(&input("body.raw")).unwrap();

        let line = recorded(&cases, "module load .raw ");
        assert_eq!(
            fields_after(&line, ".raw")[0],
            "loaded",
            "the module did not load the body"
        );

        let line = recorded(&cases, "module channel after .raw load ");
        assert_eq!(
            channel_digest(&map),
            line[5],
            "the pin's scene channel is not the port's load of the body"
        );

        let line = recorded(&cases, "module cells after .raw load ");
        assert_recorded_cells(&map, &fields_after(&line, "load"));

        let line = recorded(&cases, "module save .raw wrote ");
        let saved = save_llraw(&map);
        assert_eq!(line[4], saved.len().to_string());
        assert_eq!(
            line[6],
            sha256_hex(&saved),
            "the module's save of the loaded body is not the port's composition"
        );

        // The gate over the 5000 m scene: `SupportedHeight` (4096) at or below
        // `MaxHeight()`, so the branch at 568 selects no loader and the save
        // writes nothing, silently.
        let line = recorded(&cases, "module save .raw gate ");
        assert_eq!(
            fields_after(&line, "gate").join(" "),
            "wrote nothing",
            "the gate branch is not the recorded silence"
        );
    }

    #[test]
    fn the_names_are_the_registration() {
        assert!(is_llraw_name("terrain.raw"));
        assert!(is_llraw_name(".raw"));
        assert!(!is_llraw_name("terrain.r32"));
        assert!(!is_llraw_name("terrain.RAW"), "the match is ordinal");
        assert!(!is_llraw_name("raw"));
        assert!(!is_llraw_name("terrain.raw "));
    }

    #[test]
    fn the_loader_facts_are_the_tables_row() {
        // `loader LLRAW`: the identity the pin's own class publishes — what
        // the loader table's `.raw` row (738) registers and the gate and the
        // message paths read. The port's counterpart of the extension is the
        // predicate, and of `SupportedHeight` the cap `check_edge` enforces;
        // the table row itself, the gate and the message are Q733's.
        let line = recorded(&cases(), "loader LLRAW ");
        assert_eq!(line[1], "LLRAW");
        assert_eq!(fields_after(&line, "type")[0], "LLRAW");
        let extension = fields_after(&line, "extension")[0].clone();
        assert!(
            is_llraw_name(&extension),
            "the predicate refuses the loader's own extension"
        );
        assert_eq!(
            fields_after(&line, "supported-height")[0],
            crate::height::MAX_EDGE.to_string(),
            "the cap is not the loader's SupportedHeight"
        );
        assert_eq!(fields_after(&line, "tile-save")[0], "false");
        assert_eq!(fields_after(&line, "extended-tile-save")[0], "false");
        assert_eq!(fields_after(&line, "tostring").join(" "), "LL/SL RAW");
    }

    #[test]
    fn the_crosschecks_are_the_ports_search() {
        // Every `crosscheck` line the oracle recorded: the thirteen bytes the
        // pin's own save wrote for one cell at the target, and whether the
        // pin's reflected table predicted them. The port answers the same
        // thirteen bytes from its table and its search, so each line is read
        // and the reflection agreement stands with the bytes, not beside
        // them. The eight targets carry the clamp (−1), the found cases
        // (0, 1, 0.5, 100, the table's maximum), the above-maximum case (511)
        // and a gap (0.3).
        let cases = cases();
        let table = lookup_table();
        let mut seen = 0;
        for line in cases.lines().filter(|l| l.starts_with("crosscheck ")) {
            let fields: Vec<String> = line.split_whitespace().map(str::to_owned).collect();
            let target_text = fields[1]
                .strip_prefix("t=")
                .unwrap_or_else(|| panic!("a crosscheck line has no target: {line}"));
            let target: f32 = target_text
                .parse()
                .unwrap_or_else(|error| panic!("target {target_text}: {error}"));
            assert_eq!(
                fields_after(&fields, "match")[0],
                "true",
                "the pin's own reflection crosscheck did not match"
            );
            let bytes = &fields_after(&fields, "bytes")[0];
            let index = chosen_index(table, target);
            let red = u8::try_from(index & 0xFF).unwrap_or_default();
            let green = u8::try_from((index >> 8) & 0xFF).unwrap_or_default();
            let cell = [red, green, 20, 0, 0, 0, 0, 255, 255, 255, 255, red, green];
            assert_eq!(
                hex(&cell),
                *bytes,
                "the port's search wrote different bytes for {target_text}"
            );
            seen += 1;
        }
        assert_eq!(seen, 8, "the recording carries eight crosschecks");
    }

    #[test]
    fn a_square_above_the_region_cap_is_refused() {
        assert_eq!(trimmed_edge(4096 * 4096 * CELL).unwrap(), 4096);
        let _guard = crate::parcels::limits_lock();
        let before = crate::parcels::limit_hits("terrain.edge", "refuse");
        // 4352 is a multiple of 256 above the cap: the trim lands on it and
        // `check_edge` reports.
        let len: usize = 4352 * 4352 * CELL;
        let err = trimmed_edge(len).unwrap_err();
        assert!(matches!(err, TerrainError::Edge));
        assert_eq!(
            crate::parcels::limit_hits("terrain.edge", "refuse"),
            before + 1
        );
        // The RAW32 battery's reported length re-expressed in cells: a square
        // of 994,947 sides. No input was saved. The trim reports
        // `terrain.edge` and does not allocate it.
        let reported: usize = 994_947 * 994_947 * CELL;
        let err = trimmed_edge(reported).unwrap_err();
        assert!(matches!(err, TerrainError::Edge));
        assert_eq!(
            crate::parcels::limit_hits("terrain.edge", "refuse"),
            before + 2
        );
    }

    #[test]
    fn a_zero_height_saves_as_the_pins_zero_entry() {
        // The pin's zero block has 511 encodings and `Array.Sort` does not keep
        // them in slot order: the recording's crosscheck line for t=0 is what
        // the save writes, and the first cell of the ladder save is that cell.
        let cases = cases();
        let map = tiled_map(16, 16, &[0.0]);
        let saved = save_llraw(&map);
        let line = recorded(&cases, "crosscheck t=0 ");
        let bytes_at = fields_after(&line, "bytes");
        assert_eq!(bytes_at[0].len(), CELL * 2);
        assert_eq!(hex(&saved[..CELL]), bytes_at[0], "the zero cell differs");
        // Every cell of this map is zero, so every cell carries it.
        assert!(saved.chunks(CELL).all(|cell| hex(cell) == bytes_at[0]));
    }

    fn fields_after(line: &[String], key: &str) -> Vec<String> {
        let at = line
            .iter()
            .position(|field| field == key)
            .unwrap_or_else(|| panic!("the recording line has no `{key}`"))
            + 1;
        line[at..].to_vec()
    }

    fn hex(bytes: &[u8]) -> String {
        bytes.iter().map(|byte| format!("{byte:02x}")).collect()
    }
}
