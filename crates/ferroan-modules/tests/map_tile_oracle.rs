// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT

//! The pre-encode map tile bitmaps `tools/maptile-oracle` recorded from the pin
//! (P5.57, Q672).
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

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::borrow::Cow;
use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};

use sha2::{Digest, Sha256};
use uuid::Uuid;

use ferroan_modules::{MapColours, Terrain, TileFailure, create_map_tile};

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
/// `block:<base>:<raised>:<x0>:<x1>:<y0>:<y1>` and
/// `cells:<v0>:<v1>:...`, the last naming every cell in this function's own
/// order. The sum is computed in `double` and cast to `float` once, as the
/// oracle's does, and the block's four bounds are `int`s compared against `int`
/// cell indices.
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
        let map = create_map_tile(&terrain, case.textured, &case.colours(), &fetcher)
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
        let chosen = create_map_tile(&terrain, case.textured, &colours, &fetcher).unwrap();
        let other = create_map_tile(&terrain, !case.textured, &colours, &fetcher).unwrap();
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
