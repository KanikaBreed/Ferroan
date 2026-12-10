// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT

//! The sky and water frames against `fixtures/skywater/frames.json`, the
//! recording `cargo xtask skywater generate` makes from the pinned `SkyData`
//! and `WaterData` (`Source/OpenSim.Framework/ViewerSky.cs` and
//! `ViewerWater.cs`) and from `ViewerEnvironment`'s four angle statics.
//!
//! Three things are compared, and none of them is a Ferroan round trip. The
//! seven recorded frames: a Rust frame built from the recorded fields writes
//! back the notation the pin wrote, in both forms, and gathers the assets the
//! pin gathered. The 63 recorded reads: a fresh Rust frame reads the recorded
//! body and answers the fields, the notation and the error the pin answered.
//! And the two default frames: the port's own field initialisers are the pin's.
//!
//! The recording's header is checked before any of it is believed: `pin` has to
//! be the revision `docs/REFERENCES.md` names for `OpenSim-Tranquillity`, read
//! out of that file rather than written down a second time here, and `sources`
//! has to be the four files it came from. `cargo xtask skywater verify`
//! re-derives the fixture from the pin and compares it, but it needs a clean
//! pin checkout under `.scratch/oracle-sources` and is not part of
//! `cargo xtask check`, so without this a fixture recorded at a stale revision
//! would pass every test below.
//!
//! Integration tests are a test crate; the production lints stay on the library.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
// The 46-key and 14-key dumps are one `json!` object each, and the macro
// expands one level per key.
#![recursion_limit = "256"]

use std::collections::BTreeMap;
use std::path::PathBuf;

use ferroan_llsd::{Llsd, from_notation, to_notation};
use ferroan_scene::{ASSET_TYPE_TEXTURE, AbsCoefData, FrameError, MCoefData, SkyData, WaterData};
use serde_json::{Value, json};
use uuid::Uuid;

/// Four coefficient sets, six texture ids and the 36 public fields of
/// `ViewerSky.cs` 133-175. The row states the pin's own 36 and cites 133-174;
/// the pin runs to 175 (`planet_radius`), which `docs/found/Q569a.md` records.
/// The row's count is what the dump is, so this part adds no count bound.
const SKY_FIELDS: usize = 46;

/// `ViewerWater.cs` 35-49.
const WATER_FIELDS: usize = 14;

/// The four `Source/OpenSim.Framework` files the recording is of. The P5.80a row
/// names the first two; `docs/found/Q569a.md` records the other two, the angle
/// statics `ToWLOSD` and `FromWLOSD` call (`ViewerEnvironment.cs` 131-210) and
/// the `AddToGatheredIds` helper `GatherAssets` calls (`Util.cs` 3704-3709).
const SOURCES: [&str; 4] = [
    "Source/OpenSim.Framework/ViewerSky.cs",
    "Source/OpenSim.Framework/ViewerWater.cs",
    "Source/OpenSim.Framework/ViewerEnvironment.cs",
    "Source/OpenSim.Framework/Util.cs",
];

/// The revision `docs/REFERENCES.md` pins for `OpenSim-Tranquillity`, read the
/// way `xtask/src/oracle_reference.rs` `row_revision` reads it: the table row
/// whose first cell is that checkout, and the first backticked 40-hex in it. The
/// `OpenSim-Tranquillity-jolt` row does not match that prefix, and this is not a
/// Jolt recording — D157 keeps the five `cargo xtask jolt` oracles on Pin9 and
/// everything else, this fixture included, on Pin10.
fn pinned_revision() -> String {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../docs/REFERENCES.md");
    let text = std::fs::read_to_string(&path)
        .unwrap_or_else(|error| panic!("could not read {}: {error}", path.display()));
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
        panic!(
            "the OpenSim-Tranquillity row of {} names no 40-character revision",
            path.display()
        );
    }
    panic!("{} has no OpenSim-Tranquillity row", path.display());
}

/// The recording, with its header checked before any of it is believed.
///
/// `cargo xtask skywater verify` re-derives the fixture from the pin and
/// compares it, but it needs a clean pin checkout under `.scratch/oracle-sources`
/// and is not part of `cargo xtask check`, so on its own the default run would
/// take whatever `frames.json` holds — a fixture recorded at a stale revision,
/// or copied from another oracle, would pass every test here. The header is
/// what the recording says it is: the pin it was made at, read back out of
/// `docs/REFERENCES.md` rather than written down a second time, and the four
/// files it came from.
fn fixture() -> Value {
    let path =
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/skywater/frames.json");
    let text = std::fs::read_to_string(&path)
        .unwrap_or_else(|error| panic!("could not read {}: {error}", path.display()));
    let fixture: Value = serde_json::from_str(&text)
        .unwrap_or_else(|error| panic!("{} is not the recording: {error}", path.display()));
    let pin = fixture["pin"]
        .as_str()
        .unwrap_or_else(|| panic!("{} names no pin it was recorded at", path.display()));
    assert_eq!(
        pin,
        pinned_revision(),
        "{} was recorded at {pin}, and docs/REFERENCES.md does not pin that for \
         OpenSim-Tranquillity; regenerate it with `cargo xtask skywater generate`",
        path.display()
    );
    let sources = fixture["sources"]
        .as_array()
        .unwrap_or_else(|| panic!("{} names no sources", path.display()));
    assert_eq!(
        sources.len(),
        SOURCES.len(),
        "{} names {} source files, this port follows {}",
        path.display(),
        sources.len(),
        SOURCES.len()
    );
    for (index, want) in SOURCES.iter().enumerate() {
        let found = sources[index]
            .as_str()
            .unwrap_or_else(|| panic!("{} names a source that is not text", path.display()));
        assert_eq!(
            found,
            *want,
            "{} was recorded from different files than this port follows",
            path.display()
        );
    }
    fixture
}

fn text(value: &Value, what: &str) -> String {
    value
        .as_str()
        .unwrap_or_else(|| panic!("expected a {what}, found {value}"))
        .to_owned()
}

fn boolean(value: &Value, what: &str) -> bool {
    value
        .as_bool()
        .unwrap_or_else(|| panic!("expected a {what}, found {value}"))
}

/// Every number in the recording is a C# `float` written as the shortest text
/// that reads back as the same float, so a number is read as `f64` and narrowed
/// to `f32`. That is exact: the text round trips through `f32` on its own.
fn real(value: &Value) -> f32 {
    value
        .as_f64()
        .unwrap_or_else(|| panic!("expected a number, found {value}")) as f32
}

fn number(value: f32) -> Value {
    json!(f64::from(value))
}

fn entries_at(value: &Value, count: usize) -> Vec<&Value> {
    let entries = value
        .as_array()
        .unwrap_or_else(|| panic!("expected an array of {count}, found {value}"));
    assert_eq!(
        entries.len(),
        count,
        "the recording holds an array of {count}, found {value}"
    );
    entries.iter().collect()
}

fn real2(value: &Value) -> [f32; 2] {
    let entries = entries_at(value, 2);
    [real(entries[0]), real(entries[1])]
}

fn real3(value: &Value) -> [f32; 3] {
    let entries = entries_at(value, 3);
    [real(entries[0]), real(entries[1]), real(entries[2])]
}

fn real4(value: &Value) -> [f32; 4] {
    let entries = entries_at(value, 4);
    [
        real(entries[0]),
        real(entries[1]),
        real(entries[2]),
        real(entries[3]),
    ]
}

fn out2(value: [f32; 2]) -> Value {
    json!([f64::from(value[0]), f64::from(value[1])])
}

fn out3(value: [f32; 3]) -> Value {
    json!([
        f64::from(value[0]),
        f64::from(value[1]),
        f64::from(value[2])
    ])
}

fn out4(value: [f32; 4]) -> Value {
    json!([
        f64::from(value[0]),
        f64::from(value[1]),
        f64::from(value[2]),
        f64::from(value[3])
    ])
}

fn uuid_at(value: &Value) -> Uuid {
    let written = text(value, "uuid");
    Uuid::parse_str(&written)
        .unwrap_or_else(|error| panic!("{written} is not a uuid the recording can name: {error}"))
}

fn id_out(value: Uuid) -> Value {
    json!(value.to_string())
}

/// A number is equal when it is the same `f32`, which is what every number in
/// the recording is: the pin writes a C# `float` as the shortest text that reads
/// back as that float, so its text is not the same `f64` as the float it names
/// widened (`-6.6666667e-5f` records as `-6.666667e-05`, whose `f64` differs from
/// the float's own value in the eighth digit). Comparing the `f32` bits also
/// keeps `-0` apart from `0`. A string, a bool and a null compare as they are;
/// an array compares element by element; an object compares its keys and their
/// values.
fn same(got: &Value, want: &Value) -> bool {
    match (got, want) {
        (Value::Number(left), Value::Number(right)) => same_f32(left.as_f64(), right.as_f64()),
        (Value::String(left), Value::String(right)) => left == right,
        (Value::Bool(left), Value::Bool(right)) => left == right,
        (Value::Null, Value::Null) => true,
        (Value::Array(left), Value::Array(right)) => {
            left.len() == right.len() && left.iter().zip(right).all(|(got, want)| same(got, want))
        }
        (Value::Object(left), Value::Object(right)) => {
            left.len() == right.len()
                && left
                    .iter()
                    .all(|(key, value)| right.get(key).is_some_and(|want| same(value, want)))
        }
        _ => false,
    }
}

fn same_f32(left: Option<f64>, right: Option<f64>) -> bool {
    match (left, right) {
        (Some(left), Some(right)) => (left as f32).to_bits() == (right as f32).to_bits(),
        _ => false,
    }
}

/// Compares key by key, so a failure names the field instead of printing two
/// hundred numbers.
fn assert_same(got: &Value, want: &Value, what: &str) {
    let (Value::Object(got), Value::Object(want)) = (got, want) else {
        assert!(
            same(got, want),
            "{what} differs\n  pin:  {want}\n  port: {got}"
        );
        return;
    };
    assert_eq!(
        got.len(),
        want.len(),
        "{what}: the port named {} keys, the pin {}",
        got.len(),
        want.len()
    );
    for (key, expected) in want {
        match got.get(key) {
            None => panic!("{what}: the port has no {key}"),
            Some(found) if !same(found, expected) => {
                panic!("{what}: {key} differs\n  pin:  {expected}\n  port: {found}")
            }
            Some(_) => {}
        }
    }
    for key in got.keys() {
        assert!(want.contains_key(key), "{what}: the pin has no {key}");
    }
}

/// Splits a notation into its real tokens and the same text with every one of
/// them replaced by `#`. A real token is an `r` outside a single-quoted string
/// followed by the sign, digits, dot and exponent that follow it; the `r` inside
/// a key or a string value is quoted and so is skipped.
fn notation_parts(value: &str) -> (Vec<String>, String) {
    let mut tokens = Vec::new();
    let mut shape = String::new();
    let mut quoted = false;
    let mut chars = value.chars().peekable();
    while let Some(ch) = chars.next() {
        if quoted {
            shape.push(ch);
            if ch == '\'' {
                quoted = false;
            }
            continue;
        }
        match ch {
            '\'' => {
                quoted = true;
                shape.push(ch);
            }
            'r' => {
                let mut token = String::new();
                token.push(ch);
                shape.push('#');
                while let Some(next) = chars.peek() {
                    if matches!(next, '-' | '+' | '.' | 'e' | 'E' | '0'..='9') {
                        token.push(*next);
                        chars.next();
                    } else {
                        break;
                    }
                }
                tokens.push(token);
            }
            other => shape.push(other),
        }
    }
    (tokens, shape)
}

/// Two texts that name the same real and differ in nothing but the last digit,
/// which is what an exact tie looks like: `…62` and `…63` for the `f64`
/// `0.70682525634765625`, whose shortest text ends in a 5.
fn one_digit_apart(left: &str, right: &str) -> bool {
    let left: Vec<char> = left.chars().collect();
    let right: Vec<char> = right.chars().collect();
    if left.len() != right.len() || left.len() < 2 {
        return false;
    }
    let last = left.len() - 1;
    left[..last].iter().zip(&right[..last]).all(|(a, b)| a == b)
        && left[last]
            .to_digit(10)
            .is_some_and(|a| right[last].to_digit(10).is_some_and(|b| a.abs_diff(b) == 1))
}

/// The one `f64` this comparator tolerates a last-digit difference on: the exact
/// widening of `f32` `0x3f34f280`, whose shortest decimal ends in a 5 and which
/// .NET and `ferroan_llsd` spell differently (`…62` against `…63`).
/// `docs/found/Q569a.md` records the value, the count and why the fix is not in
/// this item. Naming the value is what keeps the comparison byte-for-byte
/// everywhere else: a general "one last digit may differ" allowance would also
/// pass any future one-digit spelling difference in a real nobody expected to
/// differ, and this would not catch it.
const TIE_BITS: u64 = 0x3fe6_9e50_0000_0000;

/// Compares two notations. Every byte that is not a real has to match, and so
/// does the count of reals; each real has to be the same `f64`. The one
/// difference the two sides are allowed is the tie above, and it is allowed only
/// on that value: anything else fails, including a `-0` against a `0`, a
/// different value, and a one-digit spelling difference in any other real.
fn assert_notation(got: &str, want: &str, what: &str) {
    if got == want {
        return;
    }
    let (got_tokens, got_shape) = notation_parts(got);
    let (want_tokens, want_shape) = notation_parts(want);
    assert_eq!(
        got_shape, want_shape,
        "{what} differs outside its reals\n  pin:  {want}\n  port: {got}"
    );
    assert_eq!(
        got_tokens.len(),
        want_tokens.len(),
        "{what}: the port wrote {} reals, the pin {}",
        got_tokens.len(),
        want_tokens.len()
    );
    let mut ties = 0;
    for (got, want) in got_tokens.iter().zip(&want_tokens) {
        if got == want {
            continue;
        }
        let got_value: f64 = got[1..]
            .parse()
            .unwrap_or_else(|error| panic!("{what}: the port's {got} is not a real: {error}"));
        let want_value: f64 = want[1..]
            .parse()
            .unwrap_or_else(|error| panic!("{what}: the pin's {want} is not a real: {error}"));
        assert_eq!(
            got_value.to_bits(),
            want_value.to_bits(),
            "{what}: the pin's {want} and the port's {got} are not the same real"
        );
        assert_eq!(
            got_value.to_bits(),
            TIE_BITS,
            "{what}: the pin's {want} and the port's {got} are the same real, but not the one \
             value this comparator tolerates a last-digit difference on"
        );
        assert!(
            one_digit_apart(got, want),
            "{what}: the pin's {want} and the port's {got} differ by more than the last digit"
        );
        ties += 1;
    }
    assert!(ties > 0, "{what} differs\n  pin:  {want}\n  port: {got}");
}

fn assert_text(got: String, want: &Value, what: &str) {
    let want = text(want, what);
    assert_notation(&got, &want, what);
}

fn assert_gathered(gathered: &BTreeMap<Uuid, i8>, want: &Value, what: &str) {
    // The recording sorts on the id's text, which for canonical dashed ids is
    // the same order as the bytes.
    let mut pairs: Vec<(&Uuid, &i8)> = gathered.iter().collect();
    pairs.sort_by_key(|pair| pair.0.to_string());
    let got = json!(
        pairs
            .iter()
            .map(|(id, kind)| json!([id.to_string(), *kind]))
            .collect::<Vec<_>>()
    );
    assert!(
        same(&got, want),
        "{what} differs\n  pin:  {want}\n  port: {got}"
    );
}

fn coef_out(coef: &AbsCoefData) -> Value {
    json!({
        "constant_term": number(coef.constant_term),
        "exp_scale": number(coef.exp_scale),
        "exp_term": number(coef.exp_term),
        "linear_term": number(coef.linear_term),
        "width": number(coef.width),
    })
}

fn coef_in(value: &Value) -> AbsCoefData {
    AbsCoefData {
        constant_term: real(&value["constant_term"]),
        exp_scale: real(&value["exp_scale"]),
        exp_term: real(&value["exp_term"]),
        linear_term: real(&value["linear_term"]),
        width: real(&value["width"]),
    }
}

fn mie_out(coef: &MCoefData) -> Value {
    json!({
        "anisotropy": number(coef.anisotropy),
        "constant_term": number(coef.constant_term),
        "exp_scale": number(coef.exp_scale),
        "exp_term": number(coef.exp_term),
        "linear_term": number(coef.linear_term),
        "width": number(coef.width),
    })
}

fn mie_in(value: &Value) -> MCoefData {
    MCoefData {
        anisotropy: real(&value["anisotropy"]),
        constant_term: real(&value["constant_term"]),
        exp_scale: real(&value["exp_scale"]),
        exp_term: real(&value["exp_term"]),
        linear_term: real(&value["linear_term"]),
        width: real(&value["width"]),
    }
}

/// The 46 recorded sky fields, in the port's own order.
fn sky_out(sky: &SkyData) -> Value {
    json!({
        "abscoef_a": coef_out(&sky.abscoef_a),
        "abscoef_b": coef_out(&sky.abscoef_b),
        "rayleigh_config": coef_out(&sky.rayleigh_config),
        "mie_config": mie_out(&sky.mie_config),
        "bloom_id": id_out(sky.bloom_id),
        "cloud_id": id_out(sky.cloud_id),
        "halo_id": id_out(sky.halo_id),
        "moon_id": id_out(sky.moon_id),
        "rainbow_id": id_out(sky.rainbow_id),
        "sun_id": id_out(sky.sun_id),
        "ambient": out3(sky.ambient),
        "blue_density": out3(sky.blue_density),
        "blue_horizon": out3(sky.blue_horizon),
        "cloud_color": out3(sky.cloud_color),
        "cloud_pos_density1": out3(sky.cloud_pos_density1),
        "cloud_pos_density2": out3(sky.cloud_pos_density2),
        "cloud_scale": number(sky.cloud_scale),
        "cloud_scroll_rate": out2(sky.cloud_scroll_rate),
        "cloud_shadow": number(sky.cloud_shadow),
        "density_multiplier": number(sky.density_multiplier),
        "distance_multiplier": number(sky.distance_multiplier),
        "gamma": number(sky.gamma),
        "glow": out3(sky.glow),
        "haze_density": number(sky.haze_density),
        "haze_horizon": number(sky.haze_horizon),
        "max_y": number(sky.max_y),
        "star_brightness": number(sky.star_brightness),
        "sunlight_color": out4(sky.sunlight_color),
        "name": json!(sky.name),
        "cloud_variance": number(sky.cloud_variance),
        "dome_offset": number(sky.dome_offset),
        "dome_radius": number(sky.dome_radius),
        "droplet_radius": number(sky.droplet_radius),
        "ice_level": number(sky.ice_level),
        "has_ref_probe": json!(sky.has_ref_probe),
        "reflection_probe_ambiance": number(sky.reflection_probe_ambiance),
        "moisture_level": number(sky.moisture_level),
        "sky_bottom_radius": number(sky.sky_bottom_radius),
        "sky_top_radius": number(sky.sky_top_radius),
        "sun_arc_radians": number(sky.sun_arc_radians),
        "sun_rotation": out4(sky.sun_rotation),
        "sun_scale": number(sky.sun_scale),
        "moon_brightness": number(sky.moon_brightness),
        "moon_rotation": out4(sky.moon_rotation),
        "moon_scale": number(sky.moon_scale),
        "planet_radius": number(sky.planet_radius),
    })
}

/// The same 46 fields read back. Every field is named, so a key the recording
/// does not carry is a panic here rather than a field left at its default.
fn sky_in(value: &Value) -> SkyData {
    SkyData {
        abscoef_a: coef_in(&value["abscoef_a"]),
        abscoef_b: coef_in(&value["abscoef_b"]),
        rayleigh_config: coef_in(&value["rayleigh_config"]),
        mie_config: mie_in(&value["mie_config"]),
        bloom_id: uuid_at(&value["bloom_id"]),
        cloud_id: uuid_at(&value["cloud_id"]),
        halo_id: uuid_at(&value["halo_id"]),
        moon_id: uuid_at(&value["moon_id"]),
        rainbow_id: uuid_at(&value["rainbow_id"]),
        sun_id: uuid_at(&value["sun_id"]),
        ambient: real3(&value["ambient"]),
        blue_density: real3(&value["blue_density"]),
        blue_horizon: real3(&value["blue_horizon"]),
        cloud_color: real3(&value["cloud_color"]),
        cloud_pos_density1: real3(&value["cloud_pos_density1"]),
        cloud_pos_density2: real3(&value["cloud_pos_density2"]),
        cloud_scale: real(&value["cloud_scale"]),
        cloud_scroll_rate: real2(&value["cloud_scroll_rate"]),
        cloud_shadow: real(&value["cloud_shadow"]),
        density_multiplier: real(&value["density_multiplier"]),
        distance_multiplier: real(&value["distance_multiplier"]),
        gamma: real(&value["gamma"]),
        glow: real3(&value["glow"]),
        haze_density: real(&value["haze_density"]),
        haze_horizon: real(&value["haze_horizon"]),
        max_y: real(&value["max_y"]),
        star_brightness: real(&value["star_brightness"]),
        sunlight_color: real4(&value["sunlight_color"]),
        name: text(&value["name"], "name"),
        cloud_variance: real(&value["cloud_variance"]),
        dome_offset: real(&value["dome_offset"]),
        dome_radius: real(&value["dome_radius"]),
        droplet_radius: real(&value["droplet_radius"]),
        ice_level: real(&value["ice_level"]),
        has_ref_probe: boolean(&value["has_ref_probe"], "has_ref_probe"),
        reflection_probe_ambiance: real(&value["reflection_probe_ambiance"]),
        moisture_level: real(&value["moisture_level"]),
        sky_bottom_radius: real(&value["sky_bottom_radius"]),
        sky_top_radius: real(&value["sky_top_radius"]),
        sun_arc_radians: real(&value["sun_arc_radians"]),
        sun_rotation: real4(&value["sun_rotation"]),
        sun_scale: real(&value["sun_scale"]),
        moon_brightness: real(&value["moon_brightness"]),
        moon_rotation: real4(&value["moon_rotation"]),
        moon_scale: real(&value["moon_scale"]),
        planet_radius: real(&value["planet_radius"]),
    }
}

/// The 14 recorded water fields, in the port's own order. `name` is the pin's
/// `public string Name;` with no initialiser, so a frame the pin has not read
/// into records `null`.
fn water_out(water: &WaterData) -> Value {
    json!({
        "normal_map": id_out(water.normal_map),
        "transp_texture": id_out(water.transp_texture),
        "blur_multiplier": number(water.blur_multiplier),
        "fresnel_offset": number(water.fresnel_offset),
        "fresnel_scale": number(water.fresnel_scale),
        "norm_scale": out3(water.norm_scale),
        "scale_above": number(water.scale_above),
        "scale_below": number(water.scale_below),
        "under_water_fog_mod": number(water.under_water_fog_mod),
        "water_fog_color": out3(water.water_fog_color),
        "water_fog_density": number(water.water_fog_density),
        "wave1_dir": out2(water.wave1_dir),
        "wave2_dir": out2(water.wave2_dir),
        "name": water.name.as_ref().map_or(Value::Null, |name| json!(name)),
    })
}

fn water_in(value: &Value) -> WaterData {
    WaterData {
        normal_map: uuid_at(&value["normal_map"]),
        transp_texture: uuid_at(&value["transp_texture"]),
        blur_multiplier: real(&value["blur_multiplier"]),
        fresnel_offset: real(&value["fresnel_offset"]),
        fresnel_scale: real(&value["fresnel_scale"]),
        norm_scale: real3(&value["norm_scale"]),
        scale_above: real(&value["scale_above"]),
        scale_below: real(&value["scale_below"]),
        under_water_fog_mod: real(&value["under_water_fog_mod"]),
        water_fog_color: real3(&value["water_fog_color"]),
        water_fog_density: real(&value["water_fog_density"]),
        wave1_dir: real2(&value["wave1_dir"]),
        wave2_dir: real2(&value["wave2_dir"]),
        name: value["name"].as_str().map(str::to_owned),
    }
}

fn body_of(case: &Value, what: &str) -> Llsd {
    let input = text(&case["input"], "input");
    from_notation(input.as_bytes())
        .unwrap_or_else(|error| panic!("{what}: the recorded body is not notation: {error}"))
}

/// The pin's own exception is the observation. A `NullReferenceException` is the
/// pin dereferencing a body or an element that is not a map, which the port
/// answers as [`FrameError::NotAMap`]; a `FormatException` names the cast it
/// performed, and the port has to name the same one.
fn assert_refused(got: &FrameError, recorded: &str, what: &str) {
    let (kind, detail) = recorded.split_once(':').unwrap_or_else(|| {
        panic!(
            "{what}: the recording holds an error of the form \"Type: message\", found {recorded}"
        )
    });
    match kind {
        "NullReferenceException" => assert!(
            matches!(got, FrameError::NotAMap),
            "{what}: the pin threw {kind}, the port answered {got:?}"
        ),
        "FormatException" => {
            let cast = detail.trim().strip_prefix("Invalid ").unwrap_or_else(|| {
                panic!("{what}: the pin threw {recorded}, which this test does not read")
            });
            match got {
                FrameError::InvalidVector {
                    field,
                    kind: port_cast,
                } => assert_eq!(
                    *port_cast, cast,
                    "{what}: the pin cast to {cast}, the port named {field} a {port_cast}"
                ),
                other => panic!("{what}: the pin threw {recorded}, the port answered {other:?}"),
            }
        }
        other => panic!("{what}: the pin threw {other}, which the port has no answer for"),
    }
}

/// One recorded read. `dump` and `written` are only called when the pin
/// answered, so a refused read compares nothing it does not have.
fn assert_read(
    case: &Value,
    what: &str,
    result: Result<(), FrameError>,
    dump: impl FnOnce() -> Value,
    written: impl FnOnce() -> String,
) {
    let form = text(&case["form"], "form");
    assert!(
        matches!(form.as_str(), "asset" | "windlight"),
        "{what}: an unknown form {form}"
    );
    match case["error"].as_str() {
        Some(error) => {
            let got = result
                .err()
                .unwrap_or_else(|| panic!("{what}: the pin threw {error}, the port answered ok"));
            assert_refused(&got, error, what);
            assert!(
                case["fields"].is_null(),
                "{what}: a refused read records no fields"
            );
        }
        None => {
            result.unwrap_or_else(|error| {
                panic!("{what}: the pin answered ok, the port refused with {error}")
            });
            let picked = case["fields"]
                .as_object()
                .unwrap_or_else(|| panic!("{what}: the recording picked no fields"));
            assert!(!picked.is_empty(), "{what}: the recording picked no fields");
            let dump = dump();
            for (key, expected) in picked {
                let found = dump
                    .get(key)
                    .unwrap_or_else(|| panic!("{what}: the port has no {key}"));
                assert_same(found, expected, &format!("{what}, {key}"));
            }
            assert_notation(
                &written(),
                &text(&case["again"], "again"),
                &format!("{what}: the frame written back"),
            );
        }
    }
}

#[test]
fn the_two_default_frames_are_the_pins_field_initialisers() {
    let fixture = fixture();
    assert_eq!(
        fixture["asset_type_texture"].as_i64(),
        Some(i64::from(ASSET_TYPE_TEXTURE)),
        "the recording's AssetType.Texture is not the port's constant"
    );
    let frames = fixture["frames"].as_object().expect("the frames object");
    assert_eq!(frames.len(), 7, "the recording holds seven frames");

    let sky = sky_out(&SkyData::default());
    assert_eq!(
        sky.as_object().expect("an object").len(),
        SKY_FIELDS,
        "the sky dump is not the pin's 36 public fields beside its four coefficient sets and six ids"
    );
    assert_same(&sky, &frames["sky_default"]["fields"], "the sky defaults");

    let water = water_out(&WaterData::default());
    assert_eq!(
        water.as_object().expect("an object").len(),
        WATER_FIELDS,
        "the water dump is not ViewerWater.cs's fourteen fields"
    );
    assert_same(
        &water,
        &frames["water_default"]["fields"],
        "the water defaults",
    );
}

#[test]
fn every_recorded_frame_writes_back_what_the_pin_wrote() {
    let fixture = fixture();
    let frames = fixture["frames"].as_object().expect("the frames object");
    assert_eq!(frames.len(), 7, "the recording holds seven frames");
    for (name, frame) in frames {
        let fields = &frame["fields"];
        let (written_asset, written_windlight, gathered) = if name.starts_with("sky_") {
            let sky = sky_in(fields);
            let mut gathered = BTreeMap::new();
            sky.gather_assets(&mut gathered);
            (
                to_notation(&sky.to_osd()),
                to_notation(&sky.to_wlosd()),
                gathered,
            )
        } else if name.starts_with("water_") {
            let water = water_in(fields);
            let mut gathered = BTreeMap::new();
            water.gather_assets(&mut gathered);
            (
                to_notation(&water.to_osd()),
                to_notation(&water.to_wlosd()),
                gathered,
            )
        } else {
            panic!("{name} is not a recorded frame");
        };
        assert_text(written_asset, &frame["to_osd"], &format!("{name} ToOSD"));
        assert_text(
            written_windlight,
            &frame["to_wlosd"],
            &format!("{name} ToWLOSD"),
        );
        assert_gathered(
            &gathered,
            &frame["gathered"],
            &format!("{name} GatherAssets"),
        );
    }
}

#[test]
fn every_recorded_sky_read_answers_what_the_pin_answered() {
    let fixture = fixture();
    let cases = fixture["sky"].as_array().expect("the sky reads");
    assert!(!cases.is_empty(), "the recording holds no sky read");
    for (index, case) in cases.iter().enumerate() {
        let what = format!("the sky read {index} ({})", text(&case["name"], "name"));
        let frame_name = text(&case["frame_name"], "frame_name");
        let windlight = text(&case["form"], "form") == "windlight";
        let body = body_of(case, &what);
        let mut sky = SkyData::default();
        let result = if windlight {
            sky.from_wlosd(&frame_name, &body)
        } else {
            sky.from_osd(&frame_name, &body)
        };
        let written = if windlight {
            to_notation(&sky.to_wlosd())
        } else {
            to_notation(&sky.to_osd())
        };
        assert_read(case, &what, result, || sky_out(&sky), || written);
    }
}

#[test]
fn every_recorded_water_read_answers_what_the_pin_answered() {
    let fixture = fixture();
    let cases = fixture["water"].as_array().expect("the water reads");
    assert!(!cases.is_empty(), "the recording holds no water read");
    for (index, case) in cases.iter().enumerate() {
        let what = format!("the water read {index} ({})", text(&case["name"], "name"));
        let frame_name = text(&case["frame_name"], "frame_name");
        let windlight = text(&case["form"], "form") == "windlight";
        let body = body_of(case, &what);
        let mut water = WaterData::default();
        let result = if windlight {
            water.from_wlosd(&frame_name, &body)
        } else {
            water.from_osd(&frame_name, &body)
        };
        let written = if windlight {
            to_notation(&water.to_wlosd())
        } else {
            to_notation(&water.to_osd())
        };
        assert_read(case, &what, result, || water_out(&water), || written);
    }
}
