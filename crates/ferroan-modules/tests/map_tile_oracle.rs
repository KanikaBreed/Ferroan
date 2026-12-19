// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT

//! The pre-encode map tile bitmaps `tools/maptile-oracle` recorded from the pin
//! (P5.57, Q672, and the prim pass of P5.57a, Q673).
//!
//! `cargo xtask maptile generate` builds a real Pin10 `Scene`, sets the
//! heightmap and the region settings, stores the case's terrain textures through
//! the scene's asset service and calls `MapImageModule.CreateMapTile`. What it
//! records per case is the SHA-256 of the bitmap that call answered, in logical
//! RGBA row major from the top left, and the SHA-256 of the heightmap it was
//! drawn from. Nothing here re-encodes, stores or compares a Ferroan renderer
//! against itself: the figure compared is the pin's.
//!
//! Each case line also carries every input the pin saw — the pattern the
//! heightmap was built from, the water height, the eight elevation levels, the
//! four terrain texture ids and the five colour keys — so this test rebuilds
//! those inputs rather than reading them from a list of its own. A case whose
//! heightmap digest does not match is a disagreement about the pattern, and one
//! whose bitmap digest does not match is a disagreement about a renderer.
//!
//! Q673 adds `prims.txt` and `prims-digest.txt` beside `cases.txt`: the same
//! terrain cases with prims in the scene, recording the read-back of every part
//! `DrawObjectVolume` will see and the bitmap's pixels rather than only their
//! digest, because the two rasterizers' antialiasing is not bit-identical and
//! [section 5 item 1](../../../docs/plans/PHASE5-REGION-FEATURES.md) compares
//! the prim pass within 2 per channel. The terrain half of those bitmaps is the
//! Q672 renderer's, which `cases.txt` proves matches exactly.
//!
//! Q673's rotation measurement sits beside them: `rotprobe.txt` and
//! `rotprobe-digest.txt` record the sweep in which `tools/maptile-oracle`
//! compares the shipped `UtopiaSkye.OpenMetaverse` 1.2.9 rotation operator
//! with the transcription `crates/ferroan-modules/src/prim_pass.rs`
//! reproduces, over 200,000 fixed-seed draws. The verdict line is that
//! sweep's answer, and the 64 samples are the operator's own answers, which
//! `the_rotation_is_open_metavises_operator_to_the_bit` compares `rotate`
//! against bit for bit.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::borrow::Cow;
use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};

use base64::{Engine as _, engine::general_purpose::STANDARD};
use sha2::{Digest, Sha256};
use uuid::Uuid;

use ferroan_modules::{MapColours, Prim, Terrain, TileFailure, create_map_tile};

/// The names `tools/maptile-oracle`'s `Cases()` yields, in the order it yields
/// them: seven shaded and twelve textured, at 16, 32 and 256 per side. The two
/// counts are the array's own, read off its `shaded-` and `textured-` prefixes
/// rather than written from the fixture, and they moved with `shaded-overflow-16`
/// at the seventeenth round and `shaded-positive-overflow-16` at this one; the
/// split is the half of the count a single added case moves, and it is the half
/// this comment got wrong the second time.
///
/// The digest beside the fixture proves `cases.txt` and `digest.txt` agree with
/// each other and not that either is the recording this row's evidence is: both
/// are rewritten together whenever the oracle is run, so a case renamed, or one
/// swapped for another of the same count, leaves it green and a floor of 19
/// leaves it green too. These names are the identity of the nineteen bitmaps
/// `every_recorded_bitmap_matches_the_pin` compares against each case's
/// `bitmap_digest`, and they are read from the oracle's own `Name =` literals
/// rather than from the fixture, so the assertion compares the recording against
/// what the oracle defines and not against itself. A case added to the oracle is
/// added here with it.
const CASE_NAMES: [&str; 19] = [
    "shaded-flat-16",
    "shaded-ramp-32",
    "shaded-block-16",
    "shaded-keys-16",
    "shaded-ramp-256",
    "textured-stock-16",
    "textured-asset-32",
    "textured-legacy-16",
    "textured-undecodable-16",
    "textured-corners-32",
    "textured-blank-16",
    "textured-keys-16",
    "textured-branches-16",
    "textured-water-16",
    "textured-ramp-256",
    "textured-highlight-16",
    "textured-inverted-16",
    "shaded-overflow-16",
    "shaded-positive-overflow-16",
];

/// The number of fields a case line carries.
const FIELDS: usize = 26;

/// The revision `fixtures/maptile/cases.txt` line 1 has to name.
///
/// `tools/maptile-oracle/Program.cs` carries the same literal as its
/// `const string Pin` and `cargo xtask maptile generate` writes the fixture at
/// it, so a fixture regenerated at another pin fails here and not only in the
/// live workflow's `maptile verify`. Testing the length alone would accept any
/// 40-hex revision, and this row's evidence is the bitmap the pin at this
/// revision answered.
const FIXTURE_REVISION: &str = "7dbaf74dd6d4c520d31875b7e37a31fade29323a";

fn fixtures() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../fixtures/maptile")
        .to_path_buf()
}

fn sha256_hex(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

/// One recorded case, with every input the pin saw.
struct Case {
    name: String,
    textured: bool,
    width: i32,
    height: i32,
    water: f64,
    /// Elevation1 and Elevation2, in wire order SW, NW, SE, NE.
    start: [f64; 4],
    range: [f64; 4],
    terrain_textures: [Uuid; 4],
    /// `MapColorWater`, then `MapColor1` to `MapColor4`.
    colours: [String; 5],
    heightmap_digest: String,
    bitmap_digest: String,
    pattern: String,
}

impl Case {
    /// The five colour keys as the pin reads them.
    fn colours(&self) -> MapColours {
        MapColours::from_keys(
            &self.colours[0],
            [
                self.colours[1].as_str(),
                self.colours[2].as_str(),
                self.colours[3].as_str(),
                self.colours[4].as_str(),
            ],
        )
        .unwrap_or_else(|error| panic!("case {}: {error}", self.name))
    }

    fn terrain(&self) -> Terrain<'static> {
        Terrain {
            cells: Cow::Owned(heightmap(&self.pattern, self.width, self.height)),
            width: self.width,
            height: self.height,
            water_height: self.water,
            start_heights: self.start,
            height_ranges: self.range,
            terrain_textures: self.terrain_textures,
        }
    }
}

/// `fixtures/maptile/cases.txt` and the digest beside it.
fn cases() -> Vec<Case> {
    let text = fs::read_to_string(fixtures().join("cases.txt"))
        .unwrap_or_else(|error| panic!("cases.txt: {error}"));
    let digest = fs::read_to_string(fixtures().join("digest.txt"))
        .unwrap_or_else(|error| panic!("digest.txt: {error}"));
    assert_eq!(
        digest.trim(),
        sha256_hex(text.as_bytes()),
        "digest.txt does not match cases.txt"
    );

    let mut lines = text.lines();
    let first = lines.next().unwrap_or_else(|| panic!("cases.txt is empty"));
    let Some(revision) = first.strip_prefix("pin ") else {
        panic!("cases.txt line 1 is not a pin: {first:?}");
    };
    assert_eq!(
        revision, FIXTURE_REVISION,
        "the fixture was generated at {revision:?}, not at the recorded revision"
    );
    let layout = lines
        .next()
        .unwrap_or_else(|| panic!("cases.txt has no layout line"));
    assert!(
        layout.starts_with("layout colour-type ") && layout.contains(" alpha-type "),
        "cases.txt line 2 is not the layout the oracle recorded: {layout:?}"
    );

    let mut parsed = Vec::new();
    for (index, text_line) in lines.enumerate() {
        let line = index + 3;
        assert!(
            text_line.starts_with("case "),
            "cases.txt line {line} is not a case: {text_line:?}"
        );
        let fields: Vec<&str> = text_line.split(' ').collect();
        assert_eq!(
            fields.len(),
            FIELDS,
            "case at line {line} carries {} fields, not {FIELDS}",
            fields.len()
        );
        assert_eq!(fields[0], "case");
        let number = |slot: usize| -> f64 {
            fields[slot]
                .parse()
                .unwrap_or_else(|error| panic!("case field {slot} of line {line}: {error}"))
        };
        let texture = |slot: usize| -> Uuid {
            fields[slot].parse().unwrap_or_else(|error| {
                panic!("terrain texture field {slot} of line {line}: {error}")
            })
        };
        parsed.push(Case {
            name: fields[1].to_owned(),
            textured: match fields[2] {
                "shaded" => false,
                "textured" => true,
                other => panic!("case at line {line} names renderer {other:?}"),
            },
            width: fields[3].parse().unwrap(),
            height: fields[4].parse().unwrap(),
            water: number(5),
            start: [number(6), number(7), number(8), number(9)],
            range: [number(10), number(11), number(12), number(13)],
            terrain_textures: [texture(14), texture(15), texture(16), texture(17)],
            colours: [
                fields[18].to_owned(),
                fields[19].to_owned(),
                fields[20].to_owned(),
                fields[21].to_owned(),
                fields[22].to_owned(),
            ],
            heightmap_digest: fields[23].to_owned(),
            bitmap_digest: fields[24].to_owned(),
            pattern: fields[25].to_owned(),
        });
    }
    let names: Vec<&str> = parsed.iter().map(|case| case.name.as_str()).collect();
    assert_eq!(
        names,
        CASE_NAMES.to_vec(),
        "the fixture does not record the cases the oracle defines, in the order it defines them"
    );
    assert!(parsed.iter().any(|case| !case.textured), "no shaded case");
    assert!(parsed.iter().any(|case| case.textured), "no textured case");
    parsed
}

/// `fixtures/maptile/textures.txt`, each line's SHA-256 checked. These are the
/// JPEG 2000 bytes the oracle stored in the scene's asset service, and the same
/// bytes `ferroan_modules` decodes with `pnj2k`.
fn textures() -> HashMap<Uuid, Vec<u8>> {
    let text = fs::read_to_string(fixtures().join("textures.txt"))
        .unwrap_or_else(|error| panic!("textures.txt: {error}"));
    let mut found = HashMap::new();
    for (index, line) in text.lines().enumerate() {
        if line.starts_with('#') || line.trim().is_empty() {
            continue;
        }
        let fields: Vec<&str> = line.split(' ').collect();
        assert_eq!(
            fields.len(),
            3,
            "textures.txt line {} carries {} fields",
            index + 1,
            fields.len()
        );
        let id: Uuid = fields[0].parse().unwrap();
        let bytes = hex_decode(fields[2]);
        assert_eq!(
            sha256_hex(&bytes),
            fields[1],
            "texture {id} does not match its digest"
        );
        assert!(
            found.insert(id, bytes).is_none(),
            "texture {id} is listed twice"
        );
    }
    assert!(!found.is_empty(), "textures.txt holds no textures");
    found
}

fn hex_decode(text: &str) -> Vec<u8> {
    assert!(text.len().is_multiple_of(2), "an odd hex length {text:?}");
    (0..text.len() / 2)
        .map(|index| {
            u8::from_str_radix(&text[index * 2..index * 2 + 2], 16)
                .unwrap_or_else(|error| panic!("hex {text:?}: {error}"))
        })
        .collect()
}

/// The heightmap the oracle's `HeightAt` builds, Y outer and X inner, which is
/// the order `Terrain::cells` keeps.
///
/// `flat:<value>`, `ramp:<base>:<dx>:<dy>`,
/// `block:<base>:<raised>:<x0>:<x1>:<y0>:<y1>`,
/// `checker:<period>:<lo>:<hi>` and `cells:<v0>:<v1>:...`, `cells` naming
/// every cell in this function's own order. The sum is computed in `double`
/// and cast to `float` once, as the oracle's does, the block's four bounds
/// are `int`s compared against `int` cell indices, and the checker alternates
/// its two levels by the parity of the cell's block of `period` cells, the
/// integer division both sides carry.
fn heightmap(pattern: &str, width: i32, height: i32) -> Vec<f32> {
    let fields: Vec<&str> = pattern.split(':').collect();
    // Every field is read through this one, so a pattern that carries too few of
    // them names the pattern and the slot it wanted. A `cells` list shorter than
    // `width * height` indexes at `1 + y * width + x`, and a `block` with its
    // bounds missing indexes at 3 to 6; indexing the list directly would answer
    // "index out of bounds: the len is N but the index is M" for both and leave a
    // reader to work out which pattern and which field.
    let field = |slot: usize| -> &str {
        fields
            .get(slot)
            .copied()
            .unwrap_or_else(|| panic!("pattern {pattern:?} carries no field {slot}"))
    };
    let value = |slot: usize| -> f64 {
        field(slot)
            .parse()
            .unwrap_or_else(|error| panic!("pattern {pattern:?} field {slot}: {error}"))
    };
    let whole = |slot: usize| -> i32 {
        field(slot)
            .parse()
            .unwrap_or_else(|error| panic!("pattern {pattern:?} field {slot}: {error}"))
    };
    let mut cells = Vec::with_capacity((width * height) as usize);
    for y in 0..height {
        for x in 0..width {
            let elevation = match fields.first().copied() {
                Some("flat") => value(1),
                Some("ramp") => value(1) + value(2) * f64::from(x) + value(3) * f64::from(y),
                Some("block") => {
                    // Two `x` bounds and then two `y` bounds, the order
                    // `HeightAt` in the oracle reads them in.
                    let (x0, x1, y0, y1) = (whole(3), whole(4), whole(5), whole(6));
                    if x >= x0 && x <= x1 && y >= y0 && y <= y1 {
                        value(1) + value(2)
                    } else {
                        value(1)
                    }
                }
                Some("cells") => {
                    // The list names every cell of the map in this loop's own
                    // order, `y` outer and `x` inner, which is the order
                    // `Terrain::cells` keeps and the order the oracle digests. A
                    // transposed reading therefore changes the heightmap digest
                    // instead of passing.
                    let index = usize::try_from(1 + y * width + x)
                        .unwrap_or_else(|error| panic!("pattern {pattern:?} cell index: {error}"));
                    value(index)
                }
                Some("checker") => {
                    // The cell alternates by the parity of its block of
                    // `period` cells, the integer division the oracle's
                    // `HeightAt` carries.
                    let period = whole(1);
                    if (x / period + y / period) % 2 == 0 {
                        value(2)
                    } else {
                        value(3)
                    }
                }
                other => panic!("pattern {pattern:?} names {other:?}"),
            };
            cells.push(elevation as f32);
        }
    }
    cells
}

/// What the pin's asset service answered for one id: the stored bytes for an id
/// the fixture carries, and nothing for one it does not. `AssetService.Get`
/// answers null for an unknown id, and `fetchTexture` turns that into its
/// default colour.
fn fetch(textures: &HashMap<Uuid, Vec<u8>>, id: Uuid) -> Result<Option<Vec<u8>>, TileFailure> {
    Ok(textures.get(&id).cloned())
}

/// `Terrain::cells` is `y * width + x` of `float`s, little endian, which is the
/// order the oracle digests the heightmap in.
fn flatten(cells: &[f32]) -> Vec<u8> {
    let mut bytes = Vec::with_capacity(cells.len() * 4);
    for value in cells {
        bytes.extend_from_slice(&value.to_le_bytes());
    }
    bytes
}

/// Every recorded case: the heightmap this side rebuilds digests to the recorded
/// one, and the bitmap `create_map_tile` answers digests to the recorded one.
#[test]
fn every_recorded_bitmap_matches_the_pin() {
    let textures = textures();
    for case in cases() {
        let terrain = case.terrain();
        assert_eq!(
            sha256_hex(&flatten(&terrain.cells)),
            case.heightmap_digest,
            "case {}: the heightmap this side rebuilt is not the one the pin drew",
            case.name
        );

        let fetcher = |id: Uuid| fetch(&textures, id);
        let map = create_map_tile(
            &terrain,
            case.textured,
            &case.colours(),
            &fetcher,
            &[],
            [256, 256],
        )
        .unwrap_or_else(|error| panic!("case {}: {error}", case.name));
        assert_eq!(
            (map.width(), map.height()),
            (case.width, case.height),
            "case {}: the bitmap is not the heightmap's size",
            case.name
        );
        assert_eq!(
            sha256_hex(map.as_bytes()),
            case.bitmap_digest,
            "case {}: the bitmap is not the one the pin's CreateMapTile answered",
            case.name
        );
    }
}

/// The renderer choice shows wherever the terrain is above water, and an
/// all-water tile is the water key and nothing else.
///
/// Two claims, both the pin's. Above water the two renderers paint differently —
/// the shaded one writes `(height, 100, height)` at `ShadedMapTileRenderer.cs`
/// 130, the textured one an HSV interpolation between the four terrain textures
/// at `TexturedMapTileRenderer.cs` 381–393 — so a tile with land tells the two
/// apart, and a renderer that ignored `TextureOnMapTile` would not match every
/// recorded digest above. Below water both write `m_color_water` whatever the
/// depth (256 and 436, beside the two dead depth computations), so an all-water
/// tile is uniform and carries the key alone: a renderer that leaked its depth
/// into the water, or ignored the key, fails here.
#[test]
fn the_renderer_choice_shows_wherever_the_terrain_is_above_water() {
    let textures = textures();
    for case in cases() {
        let terrain = case.terrain();
        let water_height = case.water as f32;
        let above_water = terrain.cells.iter().any(|cell| *cell > water_height);
        let colours = case.colours();
        let fetcher = |id: Uuid| fetch(&textures, id);
        let chosen =
            create_map_tile(&terrain, case.textured, &colours, &fetcher, &[], [256, 256]).unwrap();
        let other = create_map_tile(
            &terrain,
            !case.textured,
            &colours,
            &fetcher,
            &[],
            [256, 256],
        )
        .unwrap();
        if above_water {
            assert_ne!(
                chosen.as_bytes(),
                other.as_bytes(),
                "case {}: the two renderers answered the same bitmap over terrain above water",
                case.name
            );
        } else {
            let pixel = [
                colours.water.red,
                colours.water.green,
                colours.water.blue,
                colours.water.alpha,
            ];
            for (name, bitmap) in [(case.textured, &chosen), (!case.textured, &other)] {
                let bytes = bitmap.as_bytes();
                assert_eq!(
                    bytes.len() % 4,
                    0,
                    "case {}: a bitmap is not a whole number of pixels",
                    case.name
                );
                for chunk in bytes.as_chunks::<4>().0 {
                    assert_eq!(
                        chunk,
                        pixel.as_slice(),
                        "case {}: an all-water tile is not uniform {}, rendered {}",
                        case.name,
                        case.colours[0],
                        if name { "textured" } else { "shaded" }
                    );
                }
            }
        }
    }
}

/// The names `tools/maptile-oracle`'s `PrimCases()` yields, in the order it
/// yields them. As with `CASE_NAMES`, these are read from the oracle's own
/// `Name =` literals rather than from the fixture, so the assertion compares
/// the recording against what the oracle defines and not against itself: a case
/// renamed, added or dropped leaves this red until the two are changed together.
const PRIM_CASE_NAMES: [&str; 11] = [
    "prim-box-16",
    "prim-inverse-16",
    "prim-grey-16",
    "prim-rotate-16",
    "prim-tilt-16",
    "prim-zsort-16",
    "prim-filters-16",
    "prim-outside-16",
    "prim-nan-16",
    "prim-textured-16",
    "prim-flip-16x32",
];

/// The cases whose prims the pin's filters skip, so the recorded bitmap is the
/// terrain renderer's alone. `prim-outside-16` is refused by
/// `PositionIsInCurrentRegion` and `prim-nan-16` by the non-finite check at
/// `MapImageModule.cs` 371-374. The two assertions below lean on this list in
/// both directions: a case listed here whose recording carries a dot is a
/// filter the pin does not have, and one left out whose recording is
/// terrain-only is a filter the port dropped.
const SKIPPED_PRIM_CASES: [&str; 2] = ["prim-outside-16", "prim-nan-16"];

/// One recorded prim case: the terrain inputs of a `Case`, the prims the pin
/// drew or skipped, the region sizes the position check reads, and the pixels.
struct PrimCaseRecord {
    name: String,
    textured: bool,
    width: i32,
    height: i32,
    water: f64,
    start: [f64; 4],
    range: [f64; 4],
    terrain_textures: [Uuid; 4],
    colours: [String; 5],
    heightmap_digest: String,
    pattern: String,
    region: [i32; 2],
    prims: Vec<Prim>,
    pixels: Vec<u8>,
}

impl PrimCaseRecord {
    fn colours(&self) -> MapColours {
        MapColours::from_keys(
            &self.colours[0],
            [
                self.colours[1].as_str(),
                self.colours[2].as_str(),
                self.colours[3].as_str(),
                self.colours[4].as_str(),
            ],
        )
        .unwrap_or_else(|error| panic!("case {}: {error}", self.name))
    }

    fn terrain(&self) -> Terrain<'static> {
        Terrain {
            cells: Cow::Owned(heightmap(&self.pattern, self.width, self.height)),
            width: self.width,
            height: self.height,
            water_height: self.water,
            start_heights: self.start,
            height_ranges: self.range,
            terrain_textures: self.terrain_textures,
        }
    }
}

/// One prim record as the oracle wrote it: thirteen `;`-separated fields,
/// `local_id;px;py;pz;qx;qy;qz;qw;sx;sy;sz;pcode;tex`, the last `none` or four
/// `,`-separated floats. The floats are C#'s shortest round-tripping `float`
/// form, which `parse::<f32>()` answers with the same bits, `NaN` included.
fn parse_prim_record(text: &str, line: usize, index: usize) -> Prim {
    let parts: Vec<&str> = text.split(';').collect();
    assert_eq!(
        parts.len(),
        13,
        "prim record {index} of line {line} carries {} fields, not 13",
        parts.len()
    );
    let float = |slot: usize| -> f32 {
        parts[slot].parse().unwrap_or_else(|error| {
            panic!("prim record {index} of line {line}, field {slot}: {error}")
        })
    };
    let texture = if parts[12] == "none" {
        None
    } else {
        let rgba: Vec<&str> = parts[12].split(',').collect();
        assert_eq!(
            rgba.len(),
            4,
            "prim record {index} of line {line}: the texture is not four channels"
        );
        let channel = |slot: usize| -> f32 {
            rgba[slot].parse().unwrap_or_else(|error| {
                panic!("prim record {index} of line {line}, texture channel {slot}: {error}")
            })
        };
        Some([channel(0), channel(1), channel(2), channel(3)])
    };
    Prim {
        local_id: parts[0].parse().unwrap_or_else(|error| {
            panic!("prim record {index} of line {line}, local id: {error}")
        }),
        position: [float(1), float(2), float(3)],
        rotation: [float(4), float(5), float(6), float(7)],
        scale: [float(8), float(9), float(10)],
        pcode: parts[11]
            .parse()
            .unwrap_or_else(|error| panic!("prim record {index} of line {line}, pcode: {error}")),
        texture_rgba: texture,
    }
}

/// `fixtures/maptile/prims.txt` and the digest beside it. A case line carries
/// twenty-eight inputs, then one field per prim record, then the recorded
/// pixels as base64: `29 + records` fields in all.
fn prim_cases() -> Vec<PrimCaseRecord> {
    let text = fs::read_to_string(fixtures().join("prims.txt"))
        .unwrap_or_else(|error| panic!("prims.txt: {error}"));
    let digest = fs::read_to_string(fixtures().join("prims-digest.txt"))
        .unwrap_or_else(|error| panic!("prims-digest.txt: {error}"));
    assert_eq!(
        digest.trim(),
        sha256_hex(text.as_bytes()),
        "prims-digest.txt does not match prims.txt"
    );

    let mut lines = text.lines();
    let first = lines.next().unwrap_or_else(|| panic!("prims.txt is empty"));
    let Some(revision) = first.strip_prefix("pin ") else {
        panic!("prims.txt line 1 is not a pin: {first:?}");
    };
    assert_eq!(
        revision, FIXTURE_REVISION,
        "the fixture was generated at {revision:?}, not at the recorded revision"
    );
    let layout = lines
        .next()
        .unwrap_or_else(|| panic!("prims.txt has no layout line"));
    assert!(
        layout.starts_with("layout colour-type ") && layout.contains(" alpha-type "),
        "prims.txt line 2 is not the layout the oracle recorded: {layout:?}"
    );

    let mut parsed = Vec::new();
    for (index, text_line) in lines.enumerate() {
        let line = index + 3;
        assert!(
            text_line.starts_with("case "),
            "prims.txt line {line} is not a case: {text_line:?}"
        );
        let fields: Vec<&str> = text_line.split(' ').collect();
        assert!(
            fields.len() >= 29,
            "case at line {line} carries {} fields, fewer than the twenty-eight inputs and a pixel list",
            fields.len()
        );
        assert_eq!(fields[0], "case");
        let records = fields[27]
            .parse::<usize>()
            .unwrap_or_else(|error| panic!("case at line {line}, prim count: {error}"));
        assert!(records > 0, "case at line {line} holds no prims");
        assert_eq!(
            fields.len(),
            29 + records,
            "case at line {line} carries {} fields, not 29 + {records} prim records",
            fields.len()
        );
        let number = |slot: usize| -> f64 {
            fields[slot]
                .parse()
                .unwrap_or_else(|error| panic!("case field {slot} of line {line}: {error}"))
        };
        let texture = |slot: usize| -> Uuid {
            fields[slot].parse().unwrap_or_else(|error| {
                panic!("terrain texture field {slot} of line {line}: {error}")
            })
        };
        let prims = fields[28..28 + records]
            .iter()
            .enumerate()
            .map(|(index, record)| parse_prim_record(record, line, index))
            .collect();
        let pixels = STANDARD
            .decode(fields[28 + records])
            .unwrap_or_else(|error| panic!("case at line {line}, pixels: {error}"));
        assert_eq!(
            pixels.len(),
            (fields[3].parse::<i32>().unwrap() * fields[4].parse::<i32>().unwrap()) as usize * 4,
            "case at line {line} records {} pixel bytes for a {}x{} tile",
            pixels.len(),
            fields[3],
            fields[4]
        );
        parsed.push(PrimCaseRecord {
            name: fields[1].to_owned(),
            textured: match fields[2] {
                "shaded" => false,
                "textured" => true,
                other => panic!("case at line {line} names renderer {other:?}"),
            },
            width: fields[3].parse().unwrap(),
            height: fields[4].parse().unwrap(),
            water: number(5),
            start: [number(6), number(7), number(8), number(9)],
            range: [number(10), number(11), number(12), number(13)],
            terrain_textures: [texture(14), texture(15), texture(16), texture(17)],
            colours: [
                fields[18].to_owned(),
                fields[19].to_owned(),
                fields[20].to_owned(),
                fields[21].to_owned(),
                fields[22].to_owned(),
            ],
            heightmap_digest: fields[23].to_owned(),
            pattern: fields[24].to_owned(),
            region: [fields[25].parse().unwrap(), fields[26].parse().unwrap()],
            prims,
            pixels,
        });
    }
    let names: Vec<&str> = parsed.iter().map(|case| case.name.as_str()).collect();
    assert_eq!(
        names,
        PRIM_CASE_NAMES.to_vec(),
        "the fixture does not record the prim cases the oracle defines, in the order it defines them"
    );
    parsed
}

/// Every recorded prim case: the heightmap this side rebuilds digests to the
/// recorded one, the bitmap `create_map_tile` answers matches the recorded
/// pixels within the section 5 item 1 tolerance of 2 per channel, and the
/// recording itself proves the pass ran — a drawn case carries a dot the
/// terrain renderer alone does not answer, and a skipped one answers nothing.
#[test]
fn every_recorded_prim_bitmap_matches_the_pin() {
    let textures = textures();
    for case in prim_cases() {
        let terrain = case.terrain();
        assert_eq!(
            sha256_hex(&flatten(&terrain.cells)),
            case.heightmap_digest,
            "case {}: the heightmap this side rebuilt is not the one the pin drew",
            case.name
        );

        let fetcher = |id: Uuid| fetch(&textures, id);
        let map = create_map_tile(
            &terrain,
            case.textured,
            &case.colours(),
            &fetcher,
            &case.prims,
            case.region,
        )
        .unwrap_or_else(|error| panic!("case {}: {error}", case.name));
        assert_eq!(
            (map.width(), map.height()),
            (case.width, case.height),
            "case {}: the bitmap is not the heightmap's size",
            case.name
        );
        assert_eq!(
            map.as_bytes().len(),
            case.pixels.len(),
            "case {}: the bitmap is not the recorded pixel count",
            case.name
        );
        for (index, (got, want)) in map.as_bytes().iter().zip(&case.pixels).enumerate() {
            assert!(
                got.abs_diff(*want) <= 2,
                "case {}: byte {index} of {} is {got}, the pin recorded {want}",
                case.name,
                case.width * case.height * 4
            );
        }

        // The recording proves the pass ran. The terrain renderer alone answers
        // the same bitmap for a case the pin skipped and a different one for a
        // case it drew, so a port that dropped the pass entirely would fail the
        // drawn cases here and not only in the byte loop above.
        let bare = create_map_tile(
            &terrain,
            case.textured,
            &case.colours(),
            &fetcher,
            &[],
            case.region,
        )
        .unwrap_or_else(|error| panic!("case {}: {error}", case.name));
        let dot = bare
            .as_bytes()
            .iter()
            .zip(&case.pixels)
            .any(|(got, want)| got.abs_diff(*want) > 2);
        if SKIPPED_PRIM_CASES.contains(&case.name.as_str()) {
            assert!(
                !dot,
                "case {}: the pin skipped every prim, so the recording is not the terrain renderer's alone",
                case.name
            );
        } else {
            assert!(
                dot,
                "case {}: the recording carries no dot, so the comparison above proves nothing",
                case.name
            );
        }
    }
}

/// `fixtures/maptile/rotprobe.txt` and the digest beside it agree, its first
/// line names the recorded revision, and its sweep verdict is the passing one:
/// the samples in that file are what
/// `the_rotation_is_open_metavises_operator_to_the_bit` in
/// `crates/ferroan-modules/src/prim_pass.rs` compares `rotate` against bit for
/// bit, and `cargo xtask maptile verify` re-runs the sweep and diffs the file.
#[test]
fn the_rotation_probe_records_a_passing_sweep() {
    let text = fs::read_to_string(fixtures().join("rotprobe.txt"))
        .unwrap_or_else(|error| panic!("rotprobe.txt: {error}"));
    let digest = fs::read_to_string(fixtures().join("rotprobe-digest.txt"))
        .unwrap_or_else(|error| panic!("rotprobe-digest.txt: {error}"));
    assert_eq!(
        digest.trim(),
        sha256_hex(text.as_bytes()),
        "rotprobe-digest.txt does not match rotprobe.txt"
    );
    let mut lines = text.lines();
    let first = lines
        .next()
        .unwrap_or_else(|| panic!("rotprobe.txt is empty"));
    let Some(revision) = first.strip_prefix("pin ") else {
        panic!("rotprobe.txt line 1 is not a pin: {first:?}");
    };
    assert_eq!(
        revision, FIXTURE_REVISION,
        "the fixture was generated at {revision:?}, not at the recorded revision"
    );
    let second = lines
        .next()
        .unwrap_or_else(|| panic!("rotprobe.txt has no sweep line"));
    assert_eq!(
        second, "sweep seed 99 draws 200000 mismatches 0",
        "the recorded sweep did not pass: {second:?}"
    );
}

/// The names `tools/maptile-oracle`'s `AssetCases()` yields, in the order it
/// yields them (Q674, P5.58). As with `CASE_NAMES` and `PRIM_CASE_NAMES`, these
/// are read from the oracle's own `Name =` literals rather than from the
/// fixture, so the assertion compares the recording against what the oracle
/// defines and not against itself.
const ASSET_CASE_NAMES: [&str; 7] = [
    "asset-terrain-16",
    "asset-prim-16",
    "asset-replace-16",
    "asset-local-16",
    "asset-sale-16",
    "asset-scale-512",
    "asset-scale-checker-512",
];

/// One recorded asset case: the terrain inputs of a `PrimCaseRecord`, the
/// region's two sizes, the `LocalV1MapAssets` value, the previous asset ids,
/// the for-sale cells, the prims, the scene's region id and name, the
/// pre-encode bitmap, the two stored assets and the four confirmations.
struct AssetCaseRecord {
    name: String,
    textured: bool,
    width: i32,
    height: i32,
    water: f64,
    start: [f64; 4],
    range: [f64; 4],
    terrain_textures: [Uuid; 4],
    colours: [String; 5],
    heightmap_digest: String,
    pattern: String,
    region_size: [u32; 2],
    local: bool,
    old_terrain: Uuid,
    old_parcel: Uuid,
    sale_cells: Vec<(i32, i32)>,
    prims: Vec<Prim>,
    region_id: Uuid,
    region_name: String,
    bitmap_kind: String,
    bitmap_data: String,
    terrain: Option<RecordedAsset>,
    parcel: Option<RecordedAsset>,
    terrain_id_set: bool,
    parcel_id_set: bool,
    old_terrain_deleted: bool,
    old_parcel_deleted: bool,
}

impl AssetCaseRecord {
    fn colours(&self) -> MapColours {
        MapColours::from_keys(
            &self.colours[0],
            [
                self.colours[1].as_str(),
                self.colours[2].as_str(),
                self.colours[3].as_str(),
                self.colours[4].as_str(),
            ],
        )
        .unwrap_or_else(|error| panic!("case {}: {error}", self.name))
    }

    fn terrain(&self) -> Terrain<'static> {
        Terrain {
            cells: Cow::Owned(heightmap(&self.pattern, self.width, self.height)),
            width: self.width,
            height: self.height,
            water_height: self.water,
            start_heights: self.start,
            height_ranges: self.range,
            terrain_textures: self.terrain_textures,
        }
    }

    /// `GenerateOverlay`'s `GetLandObject(xx, yy)` answer for the recorded
    /// channel: the for-sale bit at the recorded cells and its absence
    /// everywhere else in the region. The pin's proxy answers a parcel without
    /// the bit at the rest (and a null outside the region, which the scan's own
    /// coordinates never reach); the module tests the bit alone, so the two
    /// answers are the same to it. The bit is the module's own constant, which
    /// `asset_cases` asserts against the `for-sale-flag` the oracle recorded
    /// from the pin's enum, so the two cannot drift apart unnoticed.
    fn land_flags(&self, x: i32, y: i32) -> Option<u32> {
        let cell = (
            x / ferroan_modules::map_assets::LAND_UNIT,
            y / ferroan_modules::map_assets::LAND_UNIT,
        );
        if self.sale_cells.contains(&cell) {
            Some(ferroan_modules::map_assets::PARCEL_FOR_SALE)
        } else {
            Some(0)
        }
    }
}

/// One stored asset as the pin stored it: the JPEG's bytes and the metadata
/// around them (`WorldMapModule.cs` 1612-1621, 1644-1653).
struct RecordedAsset {
    jpeg: Vec<u8>,
    name: String,
    description: String,
    asset_type: i8,
    flags: i32,
    local: bool,
    temporary: bool,
    creator_id: String,
}

/// `fixtures/maptile/assets.txt` and the digest beside it, and the header's
/// five constants against the Rust constants they name.
fn asset_cases() -> Vec<AssetCaseRecord> {
    use ferroan_modules::map_assets::{
        ASSET_TYPE_TEXTURE, LAND_UNIT, MAPTILE_FLAG, PARCEL_FOR_SALE, REGION_SIZE,
    };
    let text = fs::read_to_string(fixtures().join("assets.txt"))
        .unwrap_or_else(|error| panic!("assets.txt: {error}"));
    let digest = fs::read_to_string(fixtures().join("assets-digest.txt"))
        .unwrap_or_else(|error| panic!("assets-digest.txt: {error}"));
    assert_eq!(
        digest.trim(),
        sha256_hex(text.as_bytes()),
        "assets-digest.txt does not match assets.txt"
    );

    let mut lines = text.lines();
    let first = lines
        .next()
        .unwrap_or_else(|| panic!("assets.txt is empty"));
    let Some(revision) = first.strip_prefix("pin ") else {
        panic!("assets.txt line 1 is not a pin: {first:?}");
    };
    assert_eq!(
        revision, FIXTURE_REVISION,
        "the fixture was generated at {revision:?}, not at the recorded revision"
    );

    // The header ties the five constants the module carries to the pin's own
    // answers for them.
    let header = |lines: &mut std::str::Lines<'_>, prefix: &str| -> String {
        let line = lines
            .next()
            .unwrap_or_else(|| panic!("assets.txt has no {prefix} line"));
        line.strip_prefix(prefix)
            .unwrap_or_else(|| panic!("assets.txt line is not a {prefix}: {line:?}"))
            .trim()
            .to_owned()
    };
    let asset_type = header(&mut lines, "asset-type ");
    let maptile_flag = header(&mut lines, "maptile-flag ");
    let land_unit = header(&mut lines, "land-unit ");
    let region_size = header(&mut lines, "region-size ");
    let for_sale_flag = header(&mut lines, "for-sale-flag ");
    assert_eq!(
        asset_type.parse::<i8>().unwrap(),
        ASSET_TYPE_TEXTURE,
        "AssetType.Texture"
    );
    assert_eq!(
        maptile_flag.parse::<i32>().unwrap(),
        MAPTILE_FLAG,
        "AssetFlags.Maptile"
    );
    assert_eq!(
        land_unit.parse::<i32>().unwrap(),
        LAND_UNIT,
        "Constants.LandUnit"
    );
    assert_eq!(
        region_size.parse::<u32>().unwrap(),
        REGION_SIZE,
        "Constants.RegionSize"
    );
    // The sale bit the overlay's scan tests at 1723, recorded because nothing
    // else ties the module's constant to the pin's enum: the oracle's sale
    // channel sets the bit through `ParcelFlags.ForSale` and the cases below
    // answer that same constant, so a drifted Rust value would still paint the
    // recorded rect and verify.
    assert_eq!(
        for_sale_flag.parse::<u32>().unwrap(),
        PARCEL_FOR_SALE,
        "ParcelFlags.ForSale"
    );

    let mut parsed = Vec::new();
    for (index, text_line) in lines.enumerate() {
        // Line 1 is the pin, lines 2 to 6 the five constants, so the first case
        // is line 7.
        let line = index + 7;
        assert!(
            text_line.starts_with("case "),
            "assets.txt line {line} is not a case: {text_line:?}"
        );
        let fields: Vec<&str> = text_line.split(' ').collect();
        assert_eq!(fields[0], "case");
        let records = fields[31]
            .parse::<usize>()
            .unwrap_or_else(|error| panic!("case at line {line}, prim count: {error}"));
        assert_eq!(
            fields.len(),
            58 + records,
            "case at line {line} carries {} fields, not 58 + {records} prim records",
            fields.len()
        );
        let number = |slot: usize| -> f64 {
            fields[slot]
                .parse()
                .unwrap_or_else(|error| panic!("case field {slot} of line {line}: {error}"))
        };
        let texture = |slot: usize| -> Uuid {
            fields[slot].parse().unwrap_or_else(|error| {
                panic!("terrain texture field {slot} of line {line}: {error}")
            })
        };
        let bool_field = |slot: usize| -> bool {
            match fields[slot] {
                "true" => true,
                "false" => false,
                other => panic!("field {slot} of line {line} is not a bool: {other:?}"),
            }
        };
        let prims = fields[32..32 + records]
            .iter()
            .enumerate()
            .map(|(index, record)| parse_prim_record(record, line, index))
            .collect();
        let sale_cells = if fields[30] == "-" {
            Vec::new()
        } else {
            fields[30]
                .split(';')
                .map(|cell| {
                    let pair: Vec<&str> = cell.split(',').collect();
                    assert_eq!(pair.len(), 2, "sale cell {cell:?} is not x,y");
                    (pair[0].parse().unwrap(), pair[1].parse().unwrap())
                })
                .collect()
        };
        let after = 32 + records;
        let asset = |base: usize| -> Option<RecordedAsset> {
            if fields[base] != "true" {
                assert_eq!(
                    fields[base + 1..base + 9],
                    ["-"; 8],
                    "an absent asset's fields"
                );
                return None;
            }
            Some(RecordedAsset {
                jpeg: STANDARD
                    .decode(fields[base + 1])
                    .unwrap_or_else(|error| panic!("case at line {line}, asset JPEG: {error}")),
                name: fields[base + 2].to_owned(),
                description: fields[base + 3].to_owned(),
                asset_type: fields[base + 4].parse().unwrap(),
                flags: fields[base + 5].parse().unwrap(),
                local: bool_field(base + 6),
                temporary: bool_field(base + 7),
                creator_id: fields[base + 8].to_owned(),
            })
        };
        parsed.push(AssetCaseRecord {
            name: fields[1].to_owned(),
            textured: match fields[2] {
                "shaded" => false,
                "textured" => true,
                other => panic!("case at line {line} names renderer {other:?}"),
            },
            width: fields[3].parse().unwrap(),
            height: fields[4].parse().unwrap(),
            water: number(5),
            start: [number(6), number(7), number(8), number(9)],
            range: [number(10), number(11), number(12), number(13)],
            terrain_textures: [texture(14), texture(15), texture(16), texture(17)],
            colours: [
                fields[18].to_owned(),
                fields[19].to_owned(),
                fields[20].to_owned(),
                fields[21].to_owned(),
                fields[22].to_owned(),
            ],
            heightmap_digest: fields[23].to_owned(),
            pattern: fields[24].to_owned(),
            region_size: [fields[25].parse().unwrap(), fields[26].parse().unwrap()],
            local: bool_field(27),
            old_terrain: fields[28].parse().unwrap(),
            old_parcel: fields[29].parse().unwrap(),
            sale_cells,
            prims,
            region_id: fields[after].parse().unwrap(),
            region_name: fields[after + 1].to_owned(),
            bitmap_kind: fields[after + 2].to_owned(),
            bitmap_data: fields[after + 3].to_owned(),
            terrain: asset(after + 4),
            parcel: asset(after + 13),
            terrain_id_set: bool_field(after + 22),
            parcel_id_set: bool_field(after + 23),
            old_terrain_deleted: bool_field(after + 24),
            old_parcel_deleted: bool_field(after + 25),
        });
    }
    let names: Vec<&str> = parsed.iter().map(|case| case.name.as_str()).collect();
    assert_eq!(
        names,
        ASSET_CASE_NAMES.to_vec(),
        "the fixture does not record the asset cases the oracle defines, in the order it defines them"
    );
    assert!(!parsed.is_empty());
    parsed
}

/// The in-memory asset service the comparison stores into: what was stored and
/// what was deleted, in the order the call made them.
struct RecordedStore {
    stored: Vec<ferroan_modules::map_assets::StoredAsset>,
    deleted: Vec<Uuid>,
}

/// The mean absolute error between two equal-length RGBA buffers, over the
/// colour channels and over all four together — the metric section 5 item 1
/// records, in the shape `draw::codestream`'s test uses for the JPEG 2000 half.
fn mae(a: &[u8], b: &[u8], channels: usize) -> f64 {
    assert_eq!(a.len(), b.len(), "the two decodes are not the same size");
    let mut sum = 0u128;
    let mut count = 0u128;
    let (left, _) = a.as_chunks::<4>();
    let (right, _) = b.as_chunks::<4>();
    for (left, right) in left.iter().zip(right.iter()) {
        for channel in 0..channels {
            sum += (left[channel] as i128 - right[channel] as i128).unsigned_abs();
            count += 1;
        }
    }
    assert!(count > 0);
    sum as f64 / count as f64
}

/// Decode one side's JPEG with the one decoder the row names.
fn decode_jpeg(bytes: &[u8], case: &str, side: &str) -> image::RgbaImage {
    image::load_from_memory(bytes)
        .unwrap_or_else(|error| panic!("case {case}: the {side} JPEG does not decode: {error}"))
        .to_rgba8()
}

/// How far this side's mean rect colour may sit from the pin's, on the two
/// channels that carry the discovery. Measured on the recorded sale overlay:
/// the pin's rect averages `(179.6, 164.3, 43.8)` and a premultiplied encode
/// answers `(187.1, 166.9, 5.6)`, while a straight one answers about
/// `(248, 223, 9)` — red and green separate the two hypotheses by 62 and 55
/// against an encoder disagreement of 8 and 3. Blue is not one of them: the two
/// hypotheses differ by 2 there, and the pin's own decode bleeds to 75 at the
/// rect's edge pixels, a four-metre rect being smaller than the 8x8 block its
/// chroma is sampled in.
const RECT_MEAN_TOLERANCE: f64 = 20.0;

/// How far one edge of the sale rect's bounding box may sit from the pin's. The
/// two sides are different JPEG encoders and the cut at luma 50 is a threshold:
/// a ringing pixel crossing it moves one box edge at most one pixel — the
/// measured margins are 44 and 47, the pin's decode ringing to 5.94 outside the
/// rect and this side's to 3.00 — while the smallest displacement the pin's own
/// formula produces moves an edge four pixels or more, `landTileSize` being
/// `Constants.LandUnit` (4 metres, `Constants.cs` 56), and a dropped flip at
/// 1760 moves it 244. One pixel is the tolerance between those two scales; the
/// expectation stays the pin's decode, not a literal (`docs/found/Q674.md`).
const RECT_PLACE_TOLERANCE: u32 = 1;

/// The bounding box of a bright-pixel list, `(min_x, min_y, max_x, max_y)`. The
/// caller has asserted the list is not empty.
fn bright_bbox(rect: &[(u32, u32, [u8; 3])]) -> (u32, u32, u32, u32) {
    rect.iter().fold(
        (u32::MAX, u32::MAX, 0, 0),
        |(min_x, min_y, max_x, max_y), (x, y, _)| {
            (min_x.min(*x), min_y.min(*y), max_x.max(*x), max_y.max(*y))
        },
    )
}

/// The bright pixels of a decoded image — JPEG luma over 50 — as their position
/// and their colour, in row-major order. The parcel overlay is black except for
/// the sale rect, whose premultiplied yellow reads luma ~155. The cut sits in a
/// measured gap on both sides: outside the rect the pin's own decode rings to
/// luma 5.94 at most and this side's to 3.00, while the dimmest rect pixel is
/// 152.86 at the pin's and 152.15 here, so these are the rect's own pixels and
/// nothing else on either side (`docs/found/Q674.md` carries the measurement).
///
/// The rect is 16 pixels of 65536, so the row's metrics cannot carry its two
/// discoveries: a rect painted at the pin's flipped place (`WorldMapModule.cs`
/// 1760) answers the same whole-image MAE to hundredths, and an encode that
/// dropped the premultiply differs at exactly these sixteen pixels while moving
/// it by about 0.007. A local MAE cannot either — between the two sides' decodes
/// it measures 16.27 over the rect and 9.15 over the rect plus a one-pixel
/// margin on the correct implementation, because the two sides are different
/// JPEG encoders and a four-metre rect is smaller than the 8x8 block its chroma
/// is sampled in — so position and colour are read off the pin's own decode as
/// a bounding box within `RECT_PLACE_TOLERANCE` and per-channel means within
/// `RECT_MEAN_TOLERANCE`. An exactly equal set of thresholded pixels is not the
/// witness: one ringing pixel crossing the cut would fail that with no behaviour
/// change.
fn bright_pixels(bytes: &[u8], width: usize) -> Vec<(u32, u32, [u8; 3])> {
    let mut out = Vec::new();
    let (pixels, _) = bytes.as_chunks::<4>();
    for (index, pixel) in pixels.iter().enumerate() {
        let luma = 0.299 * pixel[0] as f64 + 0.587 * pixel[1] as f64 + 0.114 * pixel[2] as f64;
        if luma > 50.0 {
            out.push((
                (index % width) as u32,
                (index / width) as u32,
                [pixel[0], pixel[1], pixel[2]],
            ));
        }
    }
    out
}

/// The mean of one colour channel over a list of bright pixels.
fn channel_mean(rect: &[(u32, u32, [u8; 3])], channel: usize) -> f64 {
    rect.iter()
        .map(|(_, _, colour)| f64::from(colour[channel]))
        .sum::<f64>()
        / rect.len() as f64
}

/// Every recorded asset case, end to end (Q674, P5.58): the pre-encode bitmap
/// under section 5 item 1 — the digest for a terrain-only case, the pixels
/// within 2 for the prim case — then the row's own comparison, the stored JPEG
/// decoded with one decoder against that item's encoding metric, and the
/// metadata, the ids and the deletions the pin's `GenerateMaptile` left.
#[test]
fn every_recorded_asset_case_matches_the_pin() {
    let textures = textures();
    for case in asset_cases() {
        let terrain = case.terrain();
        assert_eq!(
            sha256_hex(&flatten(&terrain.cells)),
            case.heightmap_digest,
            "case {}: the heightmap this side rebuilt is not the one the pin drew",
            case.name
        );

        // The pre-encode bitmap, the row's first comparison.
        let fetcher = |id: Uuid| fetch(&textures, id);
        let region: [i32; 2] = [case.region_size[0] as i32, case.region_size[1] as i32];
        let map = ferroan_modules::create_map_tile(
            &terrain,
            case.textured,
            &case.colours(),
            &fetcher,
            &case.prims,
            region,
        )
        .unwrap_or_else(|error| panic!("case {}: {error}", case.name));
        assert_eq!(
            (map.width(), map.height()),
            (case.width, case.height),
            "case {}: the bitmap is not the heightmap's size",
            case.name
        );
        match case.bitmap_kind.as_str() {
            "digest" => assert_eq!(
                sha256_hex(map.as_bytes()),
                case.bitmap_data,
                "case {}: the bitmap is not the one the pin's CreateMapTile answered",
                case.name
            ),
            "pixels" => {
                let want = STANDARD
                    .decode(&case.bitmap_data)
                    .unwrap_or_else(|error| panic!("case {}: pixels: {error}", case.name));
                assert_eq!(
                    want.len(),
                    map.as_bytes().len(),
                    "case {}: the recorded pixel count is not the bitmap's",
                    case.name
                );
                for (index, (got, want)) in map.as_bytes().iter().zip(&want).enumerate() {
                    assert!(
                        got.abs_diff(*want) <= 2,
                        "case {}: byte {index} of {} is {got}, the pin recorded {want}",
                        case.name,
                        case.width * case.height * 4
                    );
                }
            }
            other => panic!("case {}: bitmap kind {other:?}", case.name),
        }

        // The call itself, over an in-memory asset service. The two callbacks
        // share one `RefCell`, because the module holds them as two `&dyn`s.
        let store = std::cell::RefCell::new(RecordedStore {
            stored: Vec::new(),
            deleted: Vec::new(),
        });
        let land = |x: i32, y: i32| case.land_flags(x, y);
        let generated = ferroan_modules::generate_map_tile(
            &ferroan_modules::TileRegion {
                region_id: case.region_id,
                region_name: &case.region_name,
                region_size: case.region_size,
                local_v1_map_assets: case.local,
            },
            &ferroan_modules::StoredTileIds {
                terrain_image_id: case.old_terrain,
                parcel_image_id: case.old_parcel,
            },
            Some(&map),
            &land,
            &|asset| {
                store.borrow_mut().stored.push(asset.clone());
                Ok(())
            },
            &|id| {
                store.borrow_mut().deleted.push(id);
                Ok(())
            },
        )
        .unwrap_or_else(|error| panic!("case {}: {error}", case.name));

        // The deletes (1562-1575): the old ids the call deleted, in the pin's
        // order, and the cached tile cleared with the terrain's (1566). The
        // recording's confirmations are the pin's asset service answering null
        // for a deleted id.
        assert_eq!(
            generated.deleted_terrain,
            (!case.old_terrain.is_nil()).then_some(case.old_terrain),
            "case {}: the previous terrain asset was not deleted",
            case.name
        );
        assert_eq!(
            generated.deleted_parcel,
            (!case.old_parcel.is_nil()).then_some(case.old_parcel),
            "case {}: the previous parcel asset was not deleted",
            case.name
        );
        assert_eq!(
            generated.cached_image_cleared,
            !case.old_terrain.is_nil(),
            "case {}: the cached tile's clear does not follow the terrain delete",
            case.name
        );
        // The deletes were called, in the pin's order, with the old ids.
        assert_eq!(
            store.borrow().deleted,
            [case.old_terrain, case.old_parcel]
                .iter()
                .copied()
                .filter(|id| !id.is_nil())
                .collect::<Vec<Uuid>>(),
            "case {}: the delete calls are not the pin's",
            case.name
        );
        // The pin's own confirmations: a case that carried an old id recorded
        // its deletion — the asset service answering null for it — beside the
        // module's delete call above. Together they are the row's "previous
        // terrain and parcel assets are deleted".
        if !case.old_terrain.is_nil() {
            assert!(
                case.old_terrain_deleted,
                "case {}: the pin's asset service still answers the old terrain id {}",
                case.name, case.old_terrain
            );
        }
        if !case.old_parcel.is_nil() {
            assert!(
                case.old_parcel_deleted,
                "case {}: the pin's asset service still answers the old parcel id {}",
                case.name, case.old_parcel
            );
        }
        // The store's count is the pin's: one stored asset per id the row
        // carries after the call.
        assert_eq!(
            store.borrow().stored.len(),
            usize::from(case.terrain_id_set) + usize::from(case.parcel_id_set),
            "case {}: the store holds not what the pin stored",
            case.name
        );

        // The settings row (1628-1629, 1657-1658): each id set as recorded,
        // and the stored asset's own id.
        assert_eq!(
            generated.terrain_image_id.is_nil(),
            !case.terrain_id_set,
            "case {}: the terrain id's set answer is not the pin's",
            case.name
        );
        assert_eq!(
            generated.parcel_image_id.is_nil(),
            !case.parcel_id_set,
            "case {}: the parcel id's set answer is not the pin's",
            case.name
        );

        // The two stored assets, field by field, and their JPEGs against the
        // encoding metric.
        compare_stored_asset(&case, "terrain", generated.terrain.as_ref());
        compare_stored_asset(&case, "parcel", generated.parcel.as_ref());
        assert!(
            generated.save_settings,
            "case {}: the row was written and must be saved",
            case.name
        );
        assert!(
            generated.terrain_failure.is_none(),
            "case {}: the terrain failed: {:?}",
            case.name,
            generated.terrain_failure
        );
        // No recorded case fails its overlay encode either: each one either
        // stores the overlay or has no parcel for sale, and neither records a
        // failure — 1769-1776's catch logs and answers null, and 1736's no-sale
        // null is not a failure.
        assert!(
            generated.overlay_failure.is_none(),
            "case {}: the overlay failed: {:?}",
            case.name,
            generated.overlay_failure
        );
    }
}

/// One stored asset: the metadata against the recording, and the JPEG decoded
/// with one decoder against the encoding metric — at most 3 per channel over
/// the colour channels and over all four together.
fn compare_stored_asset(
    case: &AssetCaseRecord,
    side: &str,
    generated: Option<&ferroan_modules::map_assets::StoredAsset>,
) {
    let recorded = if side == "terrain" {
        case.terrain.as_ref()
    } else {
        case.parcel.as_ref()
    };
    match (recorded, generated) {
        (None, None) => {}
        (Some(recorded), Some(generated)) => {
            assert_eq!(
                generated.name, recorded.name,
                "case {}: the {} name",
                case.name, side
            );
            assert_eq!(
                generated.description, recorded.description,
                "case {}: the {} description",
                case.name, side
            );
            assert_eq!(
                generated.asset_type, recorded.asset_type,
                "case {}: the {} asset type",
                case.name, side
            );
            assert_eq!(
                generated.flags, recorded.flags,
                "case {}: the {} flags",
                case.name, side
            );
            assert_eq!(
                generated.local, recorded.local,
                "case {}: the {} Local flag",
                case.name, side
            );
            assert_eq!(
                generated.temporary, recorded.temporary,
                "case {}: the {} Temporary flag",
                case.name, side
            );
            assert_eq!(
                generated.creator_id, recorded.creator_id,
                "case {}: the {} creator",
                case.name, side
            );
            let pin = decode_jpeg(&recorded.jpeg, &case.name, "pin");
            let ours = decode_jpeg(&generated.data, &case.name, "ferroan");
            assert_eq!(
                (pin.width(), pin.height()),
                (ours.width(), ours.height()),
                "case {}: the {} JPEGs are not the same size",
                case.name,
                side
            );
            let rgb = mae(pin.as_raw(), ours.as_raw(), 3);
            let all = mae(pin.as_raw(), ours.as_raw(), 4);
            assert!(
                rgb <= 3.0,
                "case {}: the {} colour-channel MAE is {rgb}, past 3",
                case.name,
                side
            );
            assert!(
                all <= 3.0,
                "case {}: the {} four-channel MAE is {all}, past 3",
                case.name,
                side
            );
            if side == "parcel" {
                // The rect is 16 pixels of 65536, so neither MAE above carries
                // the row's two discoveries: a rect painted at the pin's flipped
                // place (`WorldMapModule.cs` 1760, `regionSizeY - landTileSize -
                // (y * landTileSize)`) answers the same whole-image MAE to
                // hundredths, and an encode that dropped the premultiply differs
                // at exactly those sixteen pixels while moving it by ~0.007
                // (`docs/found/Q674.md`). So take both where the rect is and what
                // colour it carries from the pin's own decode — the expectation
                // is the recorded bytes, not this crate's premultiply and not a
                // literal written from its output.
                let pin_rect = bright_pixels(pin.as_raw(), pin.width() as usize);
                let ours_rect = bright_pixels(ours.as_raw(), ours.width() as usize);
                assert!(
                    !pin_rect.is_empty(),
                    "case {}: the pin's overlay carries no sale rect",
                    case.name
                );
                assert!(
                    !ours_rect.is_empty(),
                    "case {}: the overlay carries no sale rect here, the pin's carries {} bright pixels",
                    case.name,
                    pin_rect.len()
                );
                // The place, as bounding boxes within a pixel of the pin's: the
                // two sides are different JPEG encoders, so an exactly equal set
                // of thresholded pixels would fail on one ringing pixel crossing
                // the cut with no behaviour change, while every displacement the
                // pin's formula constants can produce is four pixels or more.
                let pin_box = bright_bbox(&pin_rect);
                let ours_box = bright_bbox(&ours_rect);
                for (edge, got, want) in [
                    ("left", ours_box.0, pin_box.0),
                    ("top", ours_box.1, pin_box.1),
                    ("right", ours_box.2, pin_box.2),
                    ("bottom", ours_box.3, pin_box.3),
                ] {
                    let delta = got.abs_diff(want);
                    assert!(
                        delta <= RECT_PLACE_TOLERANCE,
                        "case {}: the overlay's sale rect {edge} edge is at {got}, the pin's at {want}, {delta} past the {RECT_PLACE_TOLERANCE}-pixel tolerance — {} bright pixels here, {} at the pin",
                        case.name,
                        ours_rect.len(),
                        pin_rect.len()
                    );
                }
                // The mean over the rect, not the worst pixel: the pin's own
                // decode bleeds at the rect's edge pixels, so a per-pixel bound
                // would have to admit 72 and would then admit the straight
                // colour too. Averaged over all sixteen, the bleed falls to 8 on
                // red and 3 on green, and those two channels are where the two
                // hypotheses are 62 and 55 apart.
                for (channel, name) in [(0usize, "red"), (1, "green")] {
                    let pin_mean = channel_mean(&pin_rect, channel);
                    let ours_mean = channel_mean(&ours_rect, channel);
                    let delta = (pin_mean - ours_mean).abs();
                    assert!(
                        delta <= RECT_MEAN_TOLERANCE,
                        "case {}: the overlay's rect {name} mean is {ours_mean:.1} and the pin's {pin_mean:.1}, {delta:.1} apart, past {RECT_MEAN_TOLERANCE} — the pin's rect carries the premultiplied (187, 168, 7) and a straight encode answers (248, 223, 9)",
                        case.name
                    );
                }
            }
        }
        (recorded, generated) => panic!(
            "case {}: the {} asset's presence is {} here and {} at the pin",
            case.name,
            side,
            if generated.is_some() { "there" } else { "not" },
            if recorded.is_some() { "there" } else { "not" }
        ),
    }
}
