// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT

//! The recorded pin's answers, compared with this crate.
//!
//! `fixtures/vector-render/draw.json` is what
//! `cargo xtask vector-render generate` recorded from the compiled
//! `VectorRenderModule` at the pin `docs/REFERENCES.md` names. Every value
//! below is read out of that file; nothing here is an expectation copied from
//! this crate's own reading of the C#.
//!
//! The recording's header is checked before any of it is believed, the way
//! `crates/ferroan-scene/tests/sky_water_frames.rs` does it: `cargo xtask
//! vector-render verify` re-derives the file and is not part of `cargo xtask
//! check`, so on its own the default run would take whatever the file holds.
//!
//! What the recording reproduces, and what it does not, is set out in
//! [tools/vector-render-oracle/README.md](../../../../tools/vector-render-oracle/README.md).
//! In short: the size and `IsReuseable` come from the pin's public
//! `ConvertData`, the background colour from its reflected `ParseColor`, the
//! integer read from its reflected `parseIntParam` and the colour-name table
//! from its reflected `s_namedColors`. The parameter walk itself is transcribed
//! in the oracle, because `Draw`'s locals are not reachable, and the alpha
//! clamp (363–384) is the one piece with no pin code to call at all. The
//! transcribed width and height are checked against the size the pin returned
//! for every case. The transcribed alpha is checked against the port's own:
//! the walk test below compares its parsed alpha and background colour with the
//! recorded `harness` values for every case it walks, and the bitmap comparison
//! rebuilds the clear colour from the port's parse rather than reading the
//! recording's, so its digests agreeing is both that `tiny_skia::Pixmap::fill`
//! reproduces the pin's `SKCanvas.Clear` for whatever colour each side computed
//! and that the two transcriptions of 363–384 agree. What neither check settles
//! is whether a transcription agrees with the pin: the clamp has no pin-side
//! observable in this row, the only carrier of the alpha being the J2K
//! codestream at 469, which nothing here decodes.

use base64::Engine as _;
use sha2::{Digest, Sha256};

use super::canvas::Bitmap;
use super::colour::SkColor;
use super::dotnet;
use super::named_colours;
use super::params::{self, ParamError};

const FIXTURE: &str = include_str!("../../../../fixtures/vector-render/draw.json");

/// The recording, with its header checked before any of it is believed.
///
/// `pub(crate)` because `draw::image`'s tests compare against the same file.
pub(crate) fn fixture() -> serde_json::Value {
    let value: serde_json::Value = serde_json::from_str(FIXTURE)
        .expect("fixtures/vector-render/draw.json is not the recording");
    let pin = value["pin"]
        .as_str()
        .expect("the recording names no pin it was recorded at");
    assert_eq!(
        pin,
        pinned_revision(),
        "the recording was made at {pin}, and docs/REFERENCES.md does not pin that for \
         OpenSim-Tranquillity; regenerate it with `cargo xtask vector-render generate`"
    );
    let sources = value["sources"]
        .as_array()
        .expect("the recording names no sources");
    for want in [
        "Source/OpenSim.Region.CoreModules/Scripting/VectorRender/VectorRenderModule.cs",
        "Source/OpenSim.Region.CoreModules/Scripting/DynamicTexture/DynamicTexture.cs",
    ] {
        assert!(
            sources.iter().any(|source| source.as_str() == Some(want)),
            "the recording does not name {want} among {:?}, so it is not this module's",
            sources
        );
    }
    value
}

/// The revision `docs/REFERENCES.md` pins for `OpenSim-Tranquillity`, read the
/// way `xtask/src/oracle_reference.rs` `row_revision` reads it: the table row
/// whose first cell is that checkout, and the first backticked 40-hex in it.
/// The `OpenSim-Tranquillity-jolt` row does not match that prefix, and this is
/// not a Jolt recording: D157 keeps the Jolt oracles on Pin9 and everything
/// else, this fixture included, on Pin10.
fn pinned_revision() -> String {
    let text = include_str!("../../../../docs/REFERENCES.md");
    for line in text.lines() {
        let trimmed = line.trim();
        if !trimmed.starts_with("| `OpenSim-Tranquillity`") {
            continue;
        }
        let bytes = trimmed.as_bytes();
        let mut index = 0;
        while index + 42 <= bytes.len() {
            if bytes[index] == b'`' && bytes[index + 41] == b'`' {
                let hash = &trimmed[index + 1..index + 41];
                if hash.len() == 40 && hash.bytes().all(|byte| byte.is_ascii_hexdigit()) {
                    return hash.to_ascii_lowercase();
                }
            }
            index += 1;
        }
        panic!("the OpenSim-Tranquillity row of docs/REFERENCES.md names no 40-character revision");
    }
    panic!("docs/REFERENCES.md has no OpenSim-Tranquillity row");
}

fn hex(digest: &[u8]) -> String {
    let mut out = String::with_capacity(digest.len() * 2);
    for byte in digest {
        out.push(char::from_digit(u32::from(byte >> 4), 16).expect("a hex digit"));
        out.push(char::from_digit(u32::from(byte & 0x0f), 16).expect("a hex digit"));
    }
    out
}

/// A recorded `0xAARRGGBB`.
fn recorded_color(value: &serde_json::Value, what: &str) -> SkColor {
    let text = value
        .as_str()
        .unwrap_or_else(|| panic!("{what} is not a colour string"));
    let body = text
        .strip_prefix("0x")
        .unwrap_or_else(|| panic!("{what} is not 0xAARRGGBB: {text}"));
    assert_eq!(body.len(), 8, "{what} is not eight hex digits: {text}");
    let mut parsed: u32 = 0;
    for digit in body.bytes() {
        let value = if digit.is_ascii_digit() {
            u32::from(digit - b'0')
        } else {
            u32::from(digit.to_ascii_lowercase() - b'a' + 10)
        };
        parsed = parsed * 16 + value;
    }
    SkColor(parsed)
}

#[test]
fn the_recording_is_this_modules_at_the_pinned_revision() {
    let value = fixture();
    let cases = value["cases"]
        .as_array()
        .expect("the recording holds no cases");
    // The floor is the count the recording holds today, not a round number
    // below it: a floor that low lets a regression delete a dozen cases and
    // still pass, which is the one failure a floor exists to catch. Adding a
    // case keeps this green; losing one turns it red, and raising it is part
    // of the commit that adds the case.
    assert!(
        cases.len() >= 87,
        "the recording holds {} cases, and the port's clamps are only interesting \
         because there are this many of them",
        cases.len()
    );
    // The culture `Draw`'s lowercase (304) and `Convert.ToInt32` ran under. The
    // oracle forces the invariant culture at startup — D184 measures the
    // answers parting under a host locale, and the fixture is the invariant
    // recording — so the culture the recording names is the empty string on
    // every host, and that is what the port's lowercase and its integer edges
    // assume: the recording holds `'１２'` answering -1 and `'5'` answering 5,
    // which a culture with native digits or a Turkish one would answer
    // differently.
    assert_eq!(
        value["culture"].as_str(),
        Some(""),
        "the recording ran under {:?}, and the oracle forces the invariant culture \
         the port's lowercase and integer edges assume; a recording under any \
         other culture is not the one this port was measured against",
        value["culture"].as_str()
    );
}

#[test]
fn the_font_is_the_one_file_both_sides_name() {
    let value = fixture();
    let font = &value["font"];
    assert_eq!(font["family"].as_str(), Some("DejaVu Sans"));
    // The family the module holds after `Initialise` read `[VectorRender]
    // font_name` at 227. This is the proof the configuration read answered: a
    // module that never ran `Initialise`, or an INI whose section or key did not
    // match, still holds `Arial` from 99, and the oracle records that value
    // rather than the one it meant to set.
    assert_eq!(
        font["module_family"].as_str(),
        font["family"].as_str(),
        "the pin did not take the font from [VectorRender] font_name"
    );
    // The family the typeface built from the committed file reports. A renamed
    // or substituted file would name another family, and then the two sides
    // would not be drawing with one font.
    assert_eq!(
        font["typeface_family"].as_str(),
        Some("DejaVu Sans"),
        "the committed font does not report DejaVu Sans, so the two sides name \
         different fonts"
    );
    // The recording names a file inside its own fixture directory, so the path
    // is the same on every host, and this test opens that file and hashes it:
    // a stale path, a deleted font or a wrong digest fails here instead of
    // passing over a record nobody can check.
    let path = font["path"]
        .as_str()
        .unwrap_or_else(|| panic!("the recording names no font file"));
    assert_eq!(
        path, "fonts/DejaVuSans.ttf",
        "the recording names a font file outside the fixture directory: {path}"
    );
    let file = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../fixtures/vector-render")
        .join(path);
    let bytes = std::fs::read(&file).unwrap_or_else(|error| {
        panic!(
            "the font file {} the recording names cannot be read: {error}",
            file.display()
        )
    });
    let digest = font["sha256"]
        .as_str()
        .expect("the font file has no digest");
    let actual = hex(&Sha256::digest(&bytes));
    assert_eq!(
        actual, digest,
        "the committed font file hashes to {actual} and the recording carries {digest}"
    );
    assert_eq!(
        font["size_bytes"].as_u64(),
        Some(bytes.len() as u64),
        "the recording's font size is not the committed file's"
    );
}

#[test]
fn every_recorded_parameter_string_walks_what_the_pin_walked() {
    let value = fixture();
    let mut walked = 0;
    let mut refused = 0;
    for case in value["cases"].as_array().expect("the cases array") {
        let name = case["name"].as_str().expect("a case names itself");
        let extra = case["extra"]
            .as_str()
            .expect("a case carries its parameters");
        let harness = &case["harness"];

        if let Some(error) = harness.get("error") {
            // `altdatadelim:` with no character: the pin throws
            // IndexOutOfRangeException at 398, which leaves Draw and reaches
            // its caller. Ferroan returns the refusal instead of unwinding.
            assert_eq!(error.as_str(), Some("IndexOutOfRangeException"), "{name}");
            assert_eq!(
                params::parse(extra),
                Err(ParamError::EmptyAltDataDelim),
                "{name}: the pin threw and the port did not"
            );
            refused += 1;
            continue;
        }

        let parsed = params::parse(extra)
            .unwrap_or_else(|error| panic!("{name}: the port refused {extra:?}: {error}"));
        assert_eq!(
            parsed.width,
            harness["width"].as_u64().expect("a recorded width") as u32,
            "{name}: width for {extra:?}"
        );
        assert_eq!(
            parsed.height,
            harness["height"].as_u64().expect("a recorded height") as u32,
            "{name}: height for {extra:?}"
        );
        assert_eq!(
            parsed.alpha,
            harness["alpha"].as_u64().expect("a recorded alpha") as u16,
            "{name}: alpha for {extra:?}"
        );
        assert_eq!(
            parsed.bg_color,
            recorded_color(&harness["bg_color"], &format!("{name} bg_color")),
            "{name}: background for {extra:?}"
        );
        assert_eq!(
            parsed.alt_data_delim,
            harness["alt_data_delim"]
                .as_str()
                .and_then(|text| text.chars().next())
                .unwrap_or_else(|| panic!("{name}: the recording holds no delimiter")),
            "{name}: delimiter for {extra:?}"
        );

        // The size the pin's own ConvertData returned, which is Draw's clamped
        // width and height and not the oracle's transcription of them.
        let pin = &case["pin"];
        assert_eq!(
            parsed.width,
            pin["size"]["width"].as_u64().expect("a recorded pin width") as u32,
            "{name}: width against the pin's own Size for {extra:?}"
        );
        assert_eq!(
            parsed.height,
            pin["size"]["height"]
                .as_u64()
                .expect("a recorded pin height") as u32,
            "{name}: height against the pin's own Size for {extra:?}"
        );
        assert!(
            harness["parse_crosscheck"].as_bool() == Some(true),
            "{name}: the recording's own parse disagrees with the size the pin returned, \
             so the recording is wrong and must be regenerated"
        );
        walked += 1;
    }
    // Eighty-six of the eighty-seven cases walk: `altdatadelim_empty` throws inside
    // the pin's own delimiter read and records no bitmap, which the assertion
    // below counts as the one refusal.
    assert!(
        walked >= 86,
        "only {walked} cases walked, the recording is short"
    );
    assert_eq!(
        refused, 1,
        "the recording holds {refused} refusals, expected the one"
    );
}

#[test]
fn every_recorded_bitmap_is_the_one_the_pin_drew() {
    let value = fixture();
    let mut compared = 0;
    for case in value["cases"].as_array().expect("the cases array") {
        let name = case["name"].as_str().expect("a case names itself");
        let Some(bitmap) = case.get("bitmap").filter(|b| !b.is_null()) else {
            continue;
        };
        let extra = case["extra"]
            .as_str()
            .expect("a case carries its parameters");
        let parsed = params::parse(extra)
            .unwrap_or_else(|error| panic!("{name}: the port refused {extra:?}: {error}"));

        let width = bitmap["width"].as_u64().expect("a recorded width") as u32;
        let height = bitmap["height"].as_u64().expect("a recorded height") as u32;
        assert_eq!(
            parsed.width, width,
            "{name}: the bitmap is not the size the parse gave"
        );
        assert_eq!(
            parsed.height, height,
            "{name}: the bitmap is not the size the parse gave"
        );

        let mut drawn = Bitmap::new(width, height)
            .unwrap_or_else(|| panic!("{name}: {width}x{height} will not allocate"));
        assert_eq!(
            drawn.row_bytes() as u64,
            bitmap["row_bytes"].as_u64().expect("a recorded row length"),
            "{name}: the row length is not the width times four"
        );
        drawn.clear(parsed.clear_color());

        let digest = hex(&Sha256::digest(drawn.data()));
        assert_eq!(
            digest,
            bitmap["sha256"]
                .as_str()
                .unwrap_or_else(|| panic!("{name}: no digest")),
            "{name}: the pre-encode bitmap differs from the one the pin drew for {extra:?}"
        );

        if let Some(pixels) = bitmap["pixels"].as_str() {
            let want = base64::engine::general_purpose::STANDARD
                .decode(pixels)
                .unwrap_or_else(|error| {
                    panic!("{name}: the recorded pixels are not base64: {error}")
                });
            assert_eq!(
                drawn.data(),
                want.as_slice(),
                "{name}: the pixels differ from the recorded ones for {extra:?}"
            );
            compared += 1;
        }
    }
    // Eleven of the eighty-six recorded bitmaps fall under the oracle's
    // 4096-pixel limit and carry their rows; the rest are compared by digest.
    // Eighty-six, not eighty-seven: `altdatadelim_empty` records no bitmap.
    assert!(
        compared >= 11,
        "only {compared} recorded bitmaps carried their pixels, so the comparison is \
         over digests alone"
    );
}

#[test]
fn the_integer_reads_match_the_pins_parse_int_param() {
    let value = fixture();
    let mut checked = 0;
    for entry in value["int_params"].as_array().expect("the integer reads") {
        let text = entry["text"].as_str().expect("a read names its text");
        let recorded = &entry["result"];
        // `parseIntParam` catches every exception and answers -1, so it never
        // throws; a "threw" here would mean the recording changed shape.
        let want = recorded
            .as_i64()
            .unwrap_or_else(|| panic!("parseIntParam({text:?}) recorded {recorded}, not a number"));
        let got = dotnet::int_param(text);
        assert_eq!(
            got,
            i32::try_from(want).ok().filter(|value| *value != -1),
            "parseIntParam({text:?}): the pin answered {want} and the port answered {got:?}"
        );
        checked += 1;
    }
    assert!(checked >= 51, "only {checked} integer reads recorded");
}

#[test]
fn the_colour_reads_match_the_pins_parse_color() {
    let value = fixture();
    let mut checked = 0;
    for entry in value["colour_cases"].as_array().expect("the colour reads") {
        let text = entry["value"].as_str().expect("a read names its value");
        let default = recorded_color(&entry["default"], "a colour default");
        let recorded = &entry["color"];
        let want = recorded_color(recorded, &format!("ParseColor({text:?})"));
        assert_eq!(
            params::parse_color(text, default),
            want,
            "ParseColor({text:?}, {default:?}): the pin answered {want:?}"
        );
        checked += 1;
    }
    assert!(checked >= 82, "only {checked} colour reads recorded");
}

#[test]
fn named_colours_are_the_pins_dictionary() {
    let value = fixture();
    let recorded = value["named_colors"]
        .as_object()
        .expect("the recording holds no colour-name dictionary");
    assert_eq!(
        recorded.len(),
        named_colours::NAMED_COLOURS.len(),
        "the port holds {} names and the pin's dictionary holds {}",
        named_colours::NAMED_COLOURS.len(),
        recorded.len()
    );
    for (name, want) in recorded {
        let want = recorded_color(
            &serde_json::Value::String(want.as_str().expect("a colour").to_string()),
            name,
        );
        let got = named_colours::lookup(name)
            .unwrap_or_else(|| panic!("the port has no colour named {name}"));
        assert_eq!(got, want, "the port's {name} differs from the pin's");
        // The pin's dictionary is compared ignoring case, so the port has to be
        // too, in both directions.
        let folded = name.to_ascii_lowercase();
        assert_eq!(
            named_colours::lookup(&folded),
            Some(want),
            "the port does not fold {name} to {folded} the way the pin's comparer does"
        );
    }
}
