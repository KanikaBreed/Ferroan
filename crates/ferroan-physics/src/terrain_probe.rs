// Copyright (c) 2026 Legion Builds
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.
//
// Ported to Rust for Ferroan from
//   Source/OpenSim.Region.PhysicsModules.Jolt/JoltScene.cs
//   Source/OpenSim.Region.PhysicsModules.Jolt.Backend/IPhysicsBackend.cs
//   KanikaBreed/OpenSim-Tranquillity @ 41f18f983bb2bfc82e033fed410d361ba57d5aa4.
// This port remains available under MPL-2.0 and forms part of Ferroan's
// MIT-licensed work.
// Ferroan changes: Copyright (c) 2026 Ferroan contributors.
// SPDX-License-Identifier: MPL-2.0

//! The terrain ray probes `jolt terraintest`, `jolt probe <x> <y>` and
//! `jolt heights <x> <y>` print (`JoltScene.cs` 697-725 and 780-801, the
//! queries P3.27's command text does not cover).
//!
//! [`terrain_command_lines`] answers one of the three commands and returns
//! the lines the console prints, in the order `HandleJoltConsole` checks
//! them. It returns `None` when `cmd` is not one of the three or a
//! coordinate token does not parse, and the caller answers the usage line,
//! as the pinned handler falls through to it. The region scoping, the
//! missing-backend answer and the root-prompt stamp stay with the caller,
//! as they are in `HandleJoltConsole` before the command branches.
//!
//! Every probe casts straight down from 5000 m (`terraintest` and `probe`
//! with `QueryFilter.All`, `heights` with `QueryFilter.Terrain`) up to
//! 10000 m. [`TerrainProbeBackend`] is that ray surface; the pinned C#
//! reaches it through `IPhysicsBackend.RayCast`.
//!
//! The printed numbers use the pinned runtime's custom `"0.0"`, `"0.00"` and
//! `"0.000"` specifiers, which [`fmt_fixed`] reproduces. The coordinate
//! tokens parse as `float.TryParse` does under the invariant culture
//! ([`parse_probe_token`]). No wall-clock field appears in any of the three
//! outputs, and no probe keeps diagnostic state between commands, so there
//! is no window to bound here; the one Ferroan bound is the coordinate token
//! length, which `physics.probe-token-bytes` reports.

use ferroan_diag::{Kind, PHYSICS_PROBE_TOKEN_BYTES, refuse};

const SCENE: &str = "[JOLT SCENE]";

/// The probe ray starts 5000 m above the region (`JoltScene.cs` 706, 718, 786).
const PROBE_ORIGIN_Z: f32 = 5000.0;
/// Every probe ray points straight down (`JoltScene.cs` 706, 718, 786).
const PROBE_DIRECTION: [f32; 3] = [0.0, 0.0, -1.0];
/// Every probe ray reaches 10000 m (`JoltScene.cs` 706, 718, 786).
const PROBE_MAX_DISTANCE: f32 = 10000.0;

/// A coordinate token longer than this is refused before it is parsed
/// (`physics.probe-token-bytes`). Pin9's `float.TryParse` accepts any
/// length; no real coordinate needs more than a few dozen characters.
pub const MAX_PROBE_TOKEN_BYTES: usize = 64;

/// The query filter a terrain probe casts with (`QueryFilter`,
/// `IPhysicsBackend.cs` 217-229). `terraintest` and `probe` cast `All`;
/// `heights` casts `Terrain`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TerrainProbeFilter {
    /// `QueryFilter.Terrain`: the heightfield only.
    Terrain,
    /// `QueryFilter.All`: terrain, static, dynamic, avatar and sensor.
    All,
}

impl TerrainProbeFilter {
    /// The C# enum's name, as the fixture log prints it.
    #[must_use]
    pub fn name(self) -> &'static str {
        match self {
            Self::Terrain => "Terrain",
            Self::All => "All",
        }
    }

    /// The C# enum's value (`IPhysicsBackend.cs` 220, 228).
    #[must_use]
    pub fn mask(self) -> u32 {
        match self {
            Self::Terrain => 1 << 0,
            Self::All => (1 << 0) | (1 << 1) | (1 << 2) | (1 << 3) | (1 << 4),
        }
    }
}

/// One ray hit, the fields the pinned `RayHit` carries
/// (`IPhysicsBackend.cs` 627-636). The three commands print the hit point's
/// Z and the normal; the fixture log keeps every field.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TerrainProbeHit {
    /// `RayHit.Body`.
    pub body: u32,
    /// `RayHit.UserData`.
    pub user_data: u32,
    /// `RayHit.ChildUserData`.
    pub child_user_data: u32,
    /// `RayHit.Point`, X Y Z.
    pub point: [f32; 3],
    /// `RayHit.Normal`, X Y Z.
    pub normal: [f32; 3],
    /// `RayHit.Distance`.
    pub distance: f32,
}

/// The ray surface the terrain probes cast against. The pinned handler
/// reaches one `RayCast` per probe point through `IPhysicsBackend`; a
/// caller wires this to the physics thread's scene rays.
pub trait TerrainProbeBackend {
    /// Casts one ray and answers its hit, or `None` for a miss.
    fn ray_cast(
        &mut self,
        origin: [f32; 3],
        direction: [f32; 3],
        max_distance: f32,
        filter: TerrainProbeFilter,
    ) -> Option<TerrainProbeHit>;
}

/// The scene heightmap the `heights` line (b) reads
/// (`JoltScene.cs` 788-792, `SceneBase.Heightmap`). The dispatch calls
/// [`TerrainProbeHeightmap::height_at`] only after the region-size range
/// check, with the grid cell `(int)Math.Round` chose.
pub trait TerrainProbeHeightmap {
    /// The height of one grid cell, X then Y.
    fn height_at(&self, x: usize, y: usize) -> f32;
}

/// What `heights` reads beside the ray: the region size the range check
/// bounds the heightmap cell with, the heightmap itself (`None` answers
/// NaN, as a scene without one does), and the water plane (`None` answers
/// 0.0, as the pinned `?? 0.0` does).
#[derive(Clone, Copy)]
pub struct TerrainProbeScene<'a> {
    /// `_regionSizeX` (`JoltScene.cs` 145).
    pub size_x: u32,
    /// `_regionSizeY` (`JoltScene.cs` 146).
    pub size_y: u32,
    /// `_scene?.Heightmap`, or `None` when the scene has none.
    pub heightmap: Option<&'a dyn TerrainProbeHeightmap>,
    /// `_scene?.RegionInfo?.RegionSettings?.WaterHeight`, or `None`.
    pub water: Option<f32>,
}

impl std::fmt::Debug for TerrainProbeScene<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("TerrainProbeScene")
            .field("size_x", &self.size_x)
            .field("size_y", &self.size_y)
            .field("heightmap", &self.heightmap.is_some())
            .field("water", &self.water)
            .finish()
    }
}

/// Answers one `jolt` terrain command: `terraintest`, `probe <x> <y>` or
/// `heights <x> <y>`, in the order `HandleJoltConsole` checks them
/// (`JoltScene.cs` 697-725 and 780-801). `cmd` carries the command word at
/// index 0, as the console splits it. The result is the lines the command
/// prints, without the root-prompt stamp; `None` means the command is not
/// one of the three, or a coordinate token did not parse, and the caller
/// answers the usage line.
///
/// `terraintest` needs no token and casts six fixed points; `probe` and
/// `heights` need at least four entries and two parsing tokens. Extra
/// entries after the tokens are ignored, as the pinned conditions are.
#[must_use]
pub fn terrain_command_lines(
    cmd: &[String],
    scene: &TerrainProbeScene<'_>,
    backend: &mut dyn TerrainProbeBackend,
) -> Option<Vec<String>> {
    if cmd.len() >= 2 && cmd[1] == "terraintest" {
        return Some(terraintest_lines(scene.size_x, scene.size_y, backend));
    }
    if cmd.len() >= 4 && cmd[1] == "probe" {
        // The pinned condition parses x first and reaches y only when x
        // parsed, so a bad x never reads the y token.
        let x = parse_probe_token(&cmd[2])?;
        let y = parse_probe_token(&cmd[3])?;
        return Some(probe_lines(x, y, backend));
    }
    if cmd.len() >= 4 && cmd[1] == "heights" {
        let x = parse_probe_token(&cmd[2])?;
        let y = parse_probe_token(&cmd[3])?;
        return Some(heights_lines(x, y, scene, backend));
    }
    None
}

/// `jolt terraintest`: six fixed points down from 5000 m, the interior, the
/// far metre the (N+1) field must cover, the exact outer vertex and the
/// half-metre beyond the region (`JoltScene.cs` 697-714).
fn terraintest_lines(
    size_x: u32,
    size_y: u32,
    backend: &mut dyn TerrainProbeBackend,
) -> Vec<String> {
    let n = size_x as f32;
    let points = [
        (1.0f32, 1.0f32),
        (n / 2.0, n / 2.0),
        (n - 1.0, n - 1.0),
        (n - 0.5, n - 0.5),
        (n, n),
        (n + 0.5, n + 0.5),
    ];
    let mut lines = vec![format!(
        "{SCENE} terrain raycast probes (region {size_x}x{size_y}; (N+1) field spans [0,{size_x}] m):"
    )];
    for (px, py) in points {
        let hit = backend.ray_cast(
            [px, py, PROBE_ORIGIN_Z],
            PROBE_DIRECTION,
            PROBE_MAX_DISTANCE,
            TerrainProbeFilter::All,
        );
        match hit {
            Some(ray) => lines.push(format!(
                "  ({:>7},{:>7}) -> HIT  z={}  n.z={}",
                fmt_fixed(px, 1),
                fmt_fixed(py, 1),
                fmt_fixed(ray.point[2], 3),
                fmt_fixed(ray.normal[2], 2)
            )),
            None => lines.push(format!(
                "  ({:>7},{:>7}) -> miss",
                fmt_fixed(px, 1),
                fmt_fixed(py, 1)
            )),
        }
    }
    lines.push(
        "  interior + (n-0.5) must HIT at the flat Z; (n) exact vertex may graze; (n+0.5) beyond region misses."
            .to_string(),
    );
    lines
}

/// `jolt probe <x> <y>`: one ad hoc point down from 5000 m with the `All`
/// filter (`JoltScene.cs` 717-725).
fn probe_lines(x: f32, y: f32, backend: &mut dyn TerrainProbeBackend) -> Vec<String> {
    let hit = backend.ray_cast(
        [x, y, PROBE_ORIGIN_Z],
        PROBE_DIRECTION,
        PROBE_MAX_DISTANCE,
        TerrainProbeFilter::All,
    );
    match hit {
        Some(ray) => vec![format!(
            "{SCENE} ({},{}) -> HIT z={} normal=({},{},{})",
            fmt_fixed(x, 1),
            fmt_fixed(y, 1),
            fmt_fixed(ray.point[2], 3),
            fmt_fixed(ray.normal[0], 2),
            fmt_fixed(ray.normal[1], 2),
            fmt_fixed(ray.normal[2], 2)
        )],
        None => vec![format!(
            "{SCENE} ({},{}) -> miss",
            fmt_fixed(x, 1),
            fmt_fixed(y, 1)
        )],
    }
}

/// `jolt heights <x> <y>`: the Terrain-filter ray, the scene heightmap cell
/// `(int)Math.Round` chooses, and the water plane (`JoltScene.cs`
/// 780-801). The pinned handler prints the diagnostics assembly's drop
/// lines between (d) and the read line; production regions never load that
/// assembly, so no drop line appears here.
fn heights_lines(
    x: f32,
    y: f32,
    scene: &TerrainProbeScene<'_>,
    backend: &mut dyn TerrainProbeBackend,
) -> Vec<String> {
    let hit = backend.ray_cast(
        [x, y, PROBE_ORIGIN_Z],
        PROBE_DIRECTION,
        PROBE_MAX_DISTANCE,
        TerrainProbeFilter::Terrain,
    );
    let gx = grid_index(x);
    let gy = grid_index(y);
    let scene_h = match scene.heightmap {
        Some(map)
            if gx >= 0
                && i64::from(gx) < i64::from(scene.size_x)
                && gy >= 0
                && i64::from(gy) < i64::from(scene.size_y) =>
        {
            map.height_at(gx as usize, gy as usize)
        }
        _ => f32::NAN,
    };
    let water = scene.water.unwrap_or(0.0);
    vec![
        format!(
            "{SCENE} heights at ({},{}):",
            fmt_fixed(x, 1),
            fmt_fixed(y, 1)
        ),
        format!(
            "  (a) Jolt heightfield raycast : {}",
            match hit {
                Some(ray) => format!(
                    "HIT z={} (n.z={})",
                    fmt_fixed(ray.point[2], 3),
                    fmt_fixed(ray.normal[2], 2)
                ),
                None => "MISS - NO terrain collision here".to_string(),
            }
        ),
        format!("  (b) OpenSim scene heightmap  : {}", fmt_fixed(scene_h, 3)),
        format!("  (d) region water height      : {}", fmt_fixed(water, 3)),
        "  read: (a)==(b) => cook matches OpenSim; box rest (c) should ~= (a)+halfHeight. (c)~water while (a)!=water => box not on terrain."
            .to_string(),
    ]
}

/// `(int)Math.Round(value)` (`JoltScene.cs` 790): `Math.Round` is ties to
/// even, and the cast saturates as the pinned runtime's does — Pin9
/// targets net10.0, where NaN converts to 0 and an infinity or an
/// out-of-range value converts to an `i32` limit. The caller's range check
/// then refuses every cell outside the region, so NaN reads cell 0, the
/// cell the pinned cast gives it, and the saturating values stay outside
/// every region, as the pinned `int` does.
fn grid_index(value: f32) -> i32 {
    f64::from(value).round_ties_even() as i32
}

/// One coordinate token of `probe` or `heights`, parsed as the pinned
/// runtime parses it: `float.TryParse` under the invariant culture
/// (`JoltScene.cs` 718-719 and 781-782).
///
/// The runtime tries the number grammar first and the two special words
/// only when it fails, and the two paths trim differently. The number
/// grammar drops trailing NUL bytes, then numeric whitespace (tab, line
/// feed, vertical tab, form feed, carriage return and space) from both
/// ends; a leading NUL, U+00A0 or any other whitespace does not parse.
/// Thousands separators sit between integer digits at any group size:
/// "1,024" and "1,02" both parse, ",024" and "1.2,3" do not. The special
/// words match against the untouched token trimmed of Unicode whitespace
/// only — `char.IsWhiteSpace`, the Unicode White_Space set, with no NUL
/// handling — so "NaN\0" and "Infinity \0" fall through to the usage
/// line, while "\u{00A0}NaN" and "NaN\u{3000}" parse. `NaN` and
/// `Infinity` parse case-insensitively with an optional sign; `NaN` keeps
/// the pinned runtime's own sign bit (0xFFC00000) whatever the token's
/// sign, and `inf` does not parse.
///
/// A token longer than [`MAX_PROBE_TOKEN_BYTES`] is refused before it is
/// read further (`physics.probe-token-bytes`); Pin9 parses any length.
fn parse_probe_token(token: &str) -> Option<f32> {
    if token.len() > MAX_PROBE_TOKEN_BYTES {
        refuse(
            PHYSICS_PROBE_TOKEN_BYTES,
            Kind::Hard,
            MAX_PROBE_TOKEN_BYTES as u64,
            token.len() as u64,
            "physics.terrain-probe",
        );
        return None;
    }
    // The number grammar runs first, as `float.TryParse` tries it: it
    // drops trailing NULs and numeric whitespace from both ends and
    // nothing else.
    let bytes = token.as_bytes();
    let mut end = bytes.len();
    while end > 0 && bytes[end - 1] == 0 {
        end -= 1;
    }
    let bytes = &bytes[..end];
    let mut start = 0;
    while start < end && is_numeric_white(bytes[start]) {
        start += 1;
    }
    while end > start && is_numeric_white(bytes[end - 1]) {
        end -= 1;
    }
    let (negative, rest) = split_sign(&bytes[start..end]);
    if let Some(value) = parse_signed_decimal(negative, rest) {
        return Some(value);
    }
    // The special words answer only when the number grammar failed, and
    // against the untouched token trimmed of Unicode whitespace: a NUL is
    // not whitespace to `char.IsWhiteSpace`, so "NaN\0" and "Infinity \0"
    // fall through to the usage line, while Rust's `str::trim` — the same
    // White_Space set — lets "\u{00A0}NaN" and "NaN\u{3000}" parse.
    special_word(token.trim())
}

/// The optional leading sign, split off a token.
fn split_sign(token: &[u8]) -> (bool, &[u8]) {
    match token.first() {
        Some(b'+') => (false, &token[1..]),
        Some(b'-') => (true, &token[1..]),
        _ => (false, token),
    }
}

/// The two special words, matched case-insensitively with an optional
/// sign. The pinned runtime answers every NaN spelling with its own sign
/// bit and Infinity with the token's sign.
fn special_word(token: &str) -> Option<f32> {
    let (negative, rest) = split_sign(token.as_bytes());
    if rest.eq_ignore_ascii_case(b"nan") {
        return Some(f32::from_bits(0xFFC0_0000));
    }
    if rest.eq_ignore_ascii_case(b"infinity") {
        return Some(if negative {
            f32::NEG_INFINITY
        } else {
            f32::INFINITY
        });
    }
    None
}

fn is_numeric_white(byte: u8) -> bool {
    matches!(byte, b'\t' | b'\n' | 0x0B | 0x0C | b'\r' | b' ')
}

/// The number grammar `float.TryParse` accepts once the sign is split off:
/// integer digits with thousands separators, at most one dot, and an
/// optional exponent. At least one mantissa digit is required, and an
/// exponent marker requires an exponent digit. The cleaned string drops the
/// separators, normalises a bare dot to `.0`, and is parsed by Rust, which
/// rounds to nearest like the pinned runtime and sends overflow to infinity
/// and underflow to zero, so "1e40" answers infinity and "1e-50" answers
/// zero on both sides.
fn parse_signed_decimal(negative: bool, rest: &[u8]) -> Option<f32> {
    let mut mantissa_digits = 0;
    let mut seen_dot = false;
    let mut seen_exp = false;
    let mut int_digits: Vec<u8> = Vec::new();
    let mut frac_digits: Vec<u8> = Vec::new();
    let mut exp_part: Vec<u8> = Vec::new();
    for &c in rest {
        if c.is_ascii_digit() {
            if seen_exp {
                exp_part.push(c);
            } else {
                mantissa_digits += 1;
                if seen_dot {
                    frac_digits.push(c);
                } else {
                    int_digits.push(c);
                }
            }
        } else if c == b',' {
            // A separator sits between mantissa digits, before any dot or
            // exponent. A leading separator has no digit before it.
            if seen_dot || seen_exp || mantissa_digits == 0 {
                return None;
            }
        } else if c == b'.' {
            if seen_dot || seen_exp {
                return None;
            }
            seen_dot = true;
        } else if c == b'e' || c == b'E' {
            if seen_exp || mantissa_digits == 0 {
                return None;
            }
            seen_exp = true;
        } else if seen_exp && (c == b'+' || c == b'-') && exp_part.is_empty() {
            exp_part.push(c);
        } else {
            return None;
        }
    }
    if mantissa_digits == 0 || (seen_exp && !exp_part.iter().any(u8::is_ascii_digit)) {
        return None;
    }
    let mut cleaned: Vec<u8> = Vec::with_capacity(rest.len() + 2);
    if negative {
        cleaned.push(b'-');
    }
    cleaned.extend_from_slice(&int_digits);
    if seen_dot {
        cleaned.push(b'.');
        if frac_digits.is_empty() {
            // "5." and "5.e1" parse in the pinned runtime; the normalised
            // "5.0" and "5.0e1" answer the same value in Rust.
            cleaned.push(b'0');
        } else {
            cleaned.extend_from_slice(&frac_digits);
        }
    }
    if seen_exp {
        cleaned.push(b'e');
        cleaned.extend_from_slice(&exp_part);
    }
    let text = std::str::from_utf8(&cleaned).ok()?;
    text.parse::<f32>().ok()
}

/// .NET's custom `"0.N"` format on a single, as the pinned handler prints
/// it (`JoltScene.cs` 706-712, 720-723 and 792-796 use `0.0`, `0.00` and
/// `0.000`; the avatar diagnostic at 839-842 uses `0.00` and `0.000`, and
/// [`crate::avatar_status`] prints every one of its numbers through here).
/// Two stages, measured against the pinned runtime: the exact
/// value is first rounded to seven significant digits with ties to even, as
/// `G7` does, and the digits are then placed positionally and rounded to
/// `decimals` decimal places with ties away from zero, at least one integer
/// digit and exactly `decimals` fractional digits. 1e38 prints as
/// `100000000000000000000000000000000000000.0`, not as its exact 39 digits;
/// 25.0625 at three decimals prints `25.063`; NaN and the infinities print
/// as .NET spells them; negative zero keeps its sign.
pub(crate) fn fmt_fixed(value: f32, decimals: usize) -> String {
    if value.is_nan() {
        return "NaN".to_string();
    }
    if value.is_infinite() {
        return if value > 0.0 { "Infinity" } else { "-Infinity" }.to_string();
    }
    let negative = value.is_sign_negative();
    // The seven significant digits, ties to even. Rust's scientific format
    // rounds the exact value the same way `G7` does.
    let sci = format!("{:.6e}", value);
    // `{:.6e}` emits "d.ddddddeX" for every finite value, so the split and
    // the exponent parse cannot fail; the else arm is a Rust formatting
    // bug, not outside input.
    let Some((mantissa, exponent)) = sci.split_once('e').and_then(|(mantissa, exponent)| {
        exponent
            .parse::<i32>()
            .ok()
            .map(|exponent| (mantissa, exponent))
    }) else {
        unreachable!("scientific format always carries a parsed exponent");
    };
    let digits: String = mantissa.chars().filter(|c| c.is_ascii_digit()).collect();
    // digits carries the seven significant digits; `digits[0]` sits at
    // 10^exponent. A finite f32's exponent stays in [-45, 38], so the
    // branch bounds hold and `cut` never passes the digit count.
    let mut int_part = String::new();
    let mut frac_part = String::new();
    if exponent >= 6 {
        int_part = digits;
        for _ in 0..(exponent - 6) {
            int_part.push('0');
        }
    } else if exponent >= 0 {
        let cut = (exponent + 1) as usize;
        int_part = digits[..cut].to_string();
        frac_part = digits[cut..].to_string();
    } else {
        int_part.push('0');
        for _ in 0..(-(exponent + 1)) {
            frac_part.push('0');
        }
        frac_part.push_str(&digits);
    }
    // Round the fraction to `decimals` places, ties away from zero: the
    // first dropped digit decides, and an exact tie rounds the magnitude
    // up, as the pinned custom format does. The resize keeps one digit past
    // the cut so `frac[decimals]` is the first dropped digit. The digits are
    // values 0 to 9, not ASCII bytes.
    let mut frac: Vec<u8> = frac_part.bytes().map(|b| b - b'0').collect();
    frac.resize(decimals + 1, 0);
    let round_up = frac[decimals] >= 5;
    frac.truncate(decimals);
    if round_up {
        let mut carry = true;
        let mut index = frac.len();
        while carry && index > 0 {
            index -= 1;
            frac[index] += 1;
            if frac[index] > 9 {
                frac[index] = 0;
            } else {
                carry = false;
            }
        }
        if carry {
            // The carry left every fractional digit at 9, so the integer
            // part grows by one: "0" becomes "1", "1" becomes "2", and an
            // all-9s part gains a digit.
            let mut int_digits: Vec<u8> = int_part.bytes().map(|b| b - b'0').collect();
            let mut int_carry = true;
            let mut index = int_digits.len();
            while int_carry && index > 0 {
                index -= 1;
                int_digits[index] += 1;
                if int_digits[index] > 9 {
                    int_digits[index] = 0;
                } else {
                    int_carry = false;
                }
            }
            if int_carry {
                int_digits.insert(0, 1);
            }
            int_part = int_digits.iter().map(|d| char::from(b'0' + d)).collect();
        }
    }
    let mut text = String::new();
    if negative {
        text.push('-');
    }
    if int_part.is_empty() {
        int_part.push('0');
    }
    text.push_str(&int_part);
    if decimals > 0 {
        text.push('.');
        for &digit in &frac {
            text.push(char::from(b'0' + digit));
        }
    }
    text
}
#[cfg(test)]
mod tests {
    use std::cell::RefCell;

    use super::*;

    fn parse(token: &str) -> Option<f32> {
        parse_probe_token(token)
    }

    fn bits(value: f32) -> u32 {
        value.to_bits()
    }

    /// The tokens the fixture cases carry, each at the value the pinned
    /// runtime answers (measured against `float.TryParse` under the
    /// invariant culture at the pin's toolchain).
    #[test]
    fn coordinate_tokens_parse_as_the_pinned_runtime_parses_them() {
        assert_eq!(bits(parse("30").unwrap()), 0x41F0_0000);
        assert_eq!(bits(parse(" 30 ").unwrap()), 0x41F0_0000);
        assert_eq!(bits(parse("30\0").unwrap()), 0x41F0_0000);
        assert_eq!(bits(parse("30 \0").unwrap()), 0x41F0_0000);
        assert_eq!(bits(parse("\t30").unwrap()), 0x41F0_0000);
        assert_eq!(bits(parse("30\r").unwrap()), 0x41F0_0000);
        assert_eq!(bits(parse("30\x0B").unwrap()), 0x41F0_0000);
        assert_eq!(bits(parse("30\x0C").unwrap()), 0x41F0_0000);
        assert_eq!(bits(parse("30\n").unwrap()), 0x41F0_0000);
        assert_eq!(bits(parse("3\0\0").unwrap()), 0x4040_0000);
        // A NUL with anything after it, a leading NUL and every whitespace
        // the number grammar does not trim do not parse.
        assert_eq!(parse("30\0 "), None);
        assert_eq!(parse("3\0 4"), None);
        assert_eq!(parse("\0 30"), None);
        assert_eq!(parse("  \u{0}30"), None);
        assert_eq!(parse("\u{00A0}30"), None);
        assert_eq!(parse("\u{2000}30"), None);
        assert_eq!(parse("\u{3000}30"), None);
        // Thousands separators sit between mantissa digits at any group
        // size, and a leading separator does not parse.
        assert_eq!(bits(parse("1,024").unwrap()), 0x4480_0000);
        assert_eq!(bits(parse("1,02").unwrap()), 0x42CC_0000);
        assert_eq!(bits(parse("12,345").unwrap()), 0x4640_E400);
        assert_eq!(bits(parse("1,,2").unwrap()), 0x4140_0000);
        assert_eq!(bits(parse("1,2,3.4").unwrap()), 0x42F6_CCCD);
        assert_eq!(bits(parse("1,2e1").unwrap()), 0x42F0_0000);
        assert_eq!(bits(parse("1,.5").unwrap()), 0x3FC0_0000);
        assert_eq!(bits(parse("1,").unwrap()), 0x3F80_0000);
        assert_eq!(parse(",024"), None);
        assert_eq!(parse(",1"), None);
        assert_eq!(parse("-,1"), None);
        assert_eq!(parse("1.2,3"), None);
        assert_eq!(parse("1e1,2"), None);
        // Exponents, dots and signs.
        assert_eq!(bits(parse("2.5e1").unwrap()), 0x41C8_0000);
        assert_eq!(bits(parse("1e40").unwrap()), 0x7F80_0000);
        assert_eq!(bits(parse("3.5e38").unwrap()), 0x7F80_0000);
        assert_eq!(bits(parse("-1e999").unwrap()), 0xFF80_0000);
        assert_eq!(bits(parse("1e-50").unwrap()), 0x0000_0000);
        assert_eq!(bits(parse("1e-46").unwrap()), 0x0000_0000);
        assert_eq!(bits(parse(".5").unwrap()), 0x3F00_0000);
        assert_eq!(bits(parse("5.").unwrap()), 0x40A0_0000);
        assert_eq!(bits(parse("5.e1").unwrap()), 0x4248_0000);
        assert_eq!(bits(parse(".5e1").unwrap()), 0x40A0_0000);
        assert_eq!(bits(parse("-.5").unwrap()), 0xBF00_0000);
        assert_eq!(bits(parse("+.5").unwrap()), 0x3F00_0000);
        assert_eq!(bits(parse("+3.5").unwrap()), 0x4060_0000);
        assert_eq!(bits(parse("-0").unwrap()), 0x8000_0000);
        assert_eq!(bits(parse("-0.0").unwrap()), 0x8000_0000);
        assert_eq!(bits(parse("+0").unwrap()), 0x0000_0000);
        assert_eq!(bits(parse("007").unwrap()), 0x40E0_0000);
        assert_eq!(parse("1e"), None);
        assert_eq!(parse("1e+"), None);
        assert_eq!(parse("e5"), None);
        assert_eq!(parse(".e5"), None);
        assert_eq!(parse("."), None);
        assert_eq!(parse("-."), None);
        assert_eq!(parse("+"), None);
        assert_eq!(parse("-"), None);
        assert_eq!(parse(""), None);
        assert_eq!(parse(" "), None);
        assert_eq!(parse("a"), None);
        assert_eq!(parse("1 2"), None);
        assert_eq!(parse("- 1"), None);
        assert_eq!(parse("+ 1"), None);
        assert_eq!(parse("1.2.3"), None);
        assert_eq!(parse("--1"), None);
        assert_eq!(parse("0x10"), None);
        assert_eq!(parse("1_000"), None);
        // The two special words, case-insensitive. NaN keeps the pinned
        // runtime's own sign bit whatever the token's sign; `inf` does not
        // parse at all.
        assert_eq!(bits(parse("NaN").unwrap()), 0xFFC0_0000);
        assert_eq!(bits(parse("nan").unwrap()), 0xFFC0_0000);
        assert_eq!(bits(parse("NAN").unwrap()), 0xFFC0_0000);
        assert_eq!(bits(parse("+NaN").unwrap()), 0xFFC0_0000);
        assert_eq!(bits(parse("-NaN").unwrap()), 0xFFC0_0000);
        assert_eq!(parse("NaNa"), None);
        assert_eq!(bits(parse("Infinity").unwrap()), 0x7F80_0000);
        assert_eq!(bits(parse("infinity").unwrap()), 0x7F80_0000);
        assert_eq!(bits(parse("INFINITY").unwrap()), 0x7F80_0000);
        assert_eq!(bits(parse("+Infinity").unwrap()), 0x7F80_0000);
        assert_eq!(bits(parse("-Infinity").unwrap()), 0xFF80_0000);
        assert_eq!(parse("inf"), None);
        assert_eq!(parse("INF"), None);
        // The special words match against the untouched token trimmed of
        // Unicode whitespace only, with no NUL handling, as the measured
        // runtime answers: a trailing NUL keeps the token off the special
        // word, and Unicode whitespace around it does not.
        assert_eq!(parse("NaN\0"), None);
        assert_eq!(parse("Infinity \0"), None);
        assert_eq!(bits(parse("\u{00A0}NaN").unwrap()), 0xFFC0_0000);
        assert_eq!(bits(parse("NaN\u{3000}").unwrap()), 0xFFC0_0000);
        assert_eq!(bits(parse("\u{0085}NaN").unwrap()), 0xFFC0_0000);
        // Arbitrary digit counts round to nearest like the pinned runtime.
        assert_eq!(
            bits(parse("1234567890123456789012345").unwrap()),
            0x6782_B708
        );
        assert_eq!(bits(parse("0.000000000000000000001").unwrap()), 0x1C97_1DA0);
        assert_eq!(bits(parse("1.000000000000000000002").unwrap()), 0x3F80_0000);
        assert_eq!(bits(parse("0.1").unwrap()), 0x3DCC_CCCD);
        assert_eq!(bits(parse("1e38").unwrap()), 0x7E96_7699);
    }

    /// The one Ferroan bound: a token past 64 bytes is refused before it is
    /// trimmed or parsed, and the refusal leaves a readout. Pin9 parses any
    /// length. This is the only test that trips the id, so the full first
    /// report is the one asserted.
    #[test]
    fn an_over_long_token_is_refused_before_it_is_read() {
        let short = format!("0.{}1", "0".repeat(61));
        assert_eq!(short.len(), MAX_PROBE_TOKEN_BYTES);
        assert!(parse(&short).is_some());
        let long = format!("0.{}1", "0".repeat(62));
        assert_eq!(long.len(), 65);
        assert_eq!(parse(&long), None);
        let report = ferroan_diag::render();
        assert!(
            report.contains(
                "limit physics.probe-token-bytes hard refuse configured=64 observed=65 route=physics.terrain-probe"
            ),
            "{report}"
        );
        let metrics = ferroan_diag::metrics();
        assert!(
            metrics.contains(
                "ferroan_limit_hits_total{limit=\"physics.probe-token-bytes\",action=\"refuse\"}"
            ),
            "{metrics}"
        );
    }

    /// The custom `"0.N"` format, measured against the pinned runtime's own
    /// `ToString("0.0")`, `ToString("0.00")` and `ToString("0.000")`.
    #[test]
    fn the_custom_format_matches_the_pinned_runtime() {
        // Ties round away from zero at the decimal place, on the seven
        // significant digits `G7` keeps.
        assert_eq!(fmt_fixed(0.25, 1), "0.3");
        assert_eq!(fmt_fixed(-0.25, 1), "-0.3");
        assert_eq!(fmt_fixed(0.125, 2), "0.13");
        assert_eq!(fmt_fixed(-0.125, 2), "-0.13");
        assert_eq!(fmt_fixed(0.375, 2), "0.38");
        assert_eq!(fmt_fixed(25.0625, 3), "25.063");
        assert_eq!(fmt_fixed(-25.0625, 3), "-25.063");
        assert_eq!(fmt_fixed(2.675, 2), "2.68");
        assert_eq!(fmt_fixed(1.005, 2), "1.01");
        assert_eq!(fmt_fixed(0.145, 2), "0.15");
        assert_eq!(fmt_fixed(0.155, 2), "0.16");
        assert_eq!(fmt_fixed(2.665, 2), "2.67");
        assert_eq!(fmt_fixed(4974.9375, 3), "4974.938");
        assert_eq!(fmt_fixed(0.921875, 2), "0.92");
        assert_eq!(fmt_fixed(0.921875, 3), "0.922");
        // The G7 stage itself is ties to even, so 11250.125 keeps .12.
        assert_eq!(fmt_fixed(11250.125, 2), "11250.12");
        assert_eq!(fmt_fixed(11250.625, 2), "11250.62");
        assert_eq!(fmt_fixed(11250.375, 2), "11250.38");
        assert_eq!(fmt_fixed(-11250.125, 2), "-11250.12");
        // A carry leaves the integer part: "0" grows to "1", a plain digit
        // to the next digit, and an all-9s part gains one.
        assert_eq!(fmt_fixed(9.999, 1), "10.0");
        assert_eq!(fmt_fixed(0.999, 2), "1.00");
        assert_eq!(fmt_fixed(1.999, 1), "2.0");
        assert_eq!(fmt_fixed(19.999, 2), "20.00");
        assert_eq!(fmt_fixed(99.99999, 1), "100.0");
        // Huge values place the seven G7 digits, not the exact expansion.
        assert_eq!(
            fmt_fixed(1e38, 1),
            "100000000000000000000000000000000000000.0"
        );
        assert_eq!(
            fmt_fixed(f32::MAX, 3),
            "340282300000000000000000000000000000000.000"
        );
        assert_eq!(
            fmt_fixed(f32::MIN, 1),
            "-340282300000000000000000000000000000000.0"
        );
        assert_eq!(fmt_fixed(1e-40, 3), "0.000");
        // The decimal carries more digits than an f32 keeps; the parse
        // rounds it to the value the pinned probe used.
        let decimal: f32 = "123456.789".parse().unwrap();
        assert_eq!(fmt_fixed(decimal, 3), "123456.800");
        assert_eq!(fmt_fixed(1234567.0, 3), "1234567.000");
        // The specials and the signed zero print as .NET spells them.
        assert_eq!(fmt_fixed(f32::NAN, 1), "NaN");
        assert_eq!(fmt_fixed(f32::NAN, 3), "NaN");
        assert_eq!(fmt_fixed(f32::INFINITY, 1), "Infinity");
        assert_eq!(fmt_fixed(f32::NEG_INFINITY, 3), "-Infinity");
        assert_eq!(fmt_fixed(-0.0, 1), "-0.0");
        assert_eq!(fmt_fixed(-0.0, 3), "-0.000");
        assert_eq!(fmt_fixed(0.0, 3), "0.000");
        // The fixture's own values.
        assert_eq!(fmt_fixed(255.5, 1), "255.5");
        assert_eq!(fmt_fixed(128.5, 1), "128.5");
        assert_eq!(fmt_fixed(256.0, 1), "256.0");
        assert_eq!(fmt_fixed(256.5, 1), "256.5");
        assert_eq!(fmt_fixed(257.0, 1), "257.0");
        assert_eq!(fmt_fixed(257.5, 1), "257.5");
        assert_eq!(fmt_fixed(1024.0, 1), "1024.0");
        assert_eq!(fmt_fixed(102.0, 1), "102.0");
        assert_eq!(fmt_fixed(25.0, 1), "25.0");
        assert_eq!(fmt_fixed(-12.5, 1), "-12.5");
        assert_eq!(fmt_fixed(20.5, 3), "20.500");
        assert_eq!(fmt_fixed(12.5, 3), "12.500");
        assert_eq!(fmt_fixed(7720.0, 3), "7720.000");
        assert_eq!(fmt_fixed(552.0, 3), "552.000");
        assert_eq!(fmt_fixed(1.0, 1), "1.0");
        assert_eq!(fmt_fixed(-1.0, 1), "-1.0");
        assert_eq!(fmt_fixed(0.5, 1), "0.5");
        assert_eq!(fmt_fixed(5.0, 1), "5.0");
        assert_eq!(fmt_fixed(0.05, 2), "0.05");
        // The width-7 alignment the pinned point lines use.
        assert_eq!(format!("{:>7}", fmt_fixed(1.0, 1)), "    1.0");
        assert_eq!(format!("{:>7}", fmt_fixed(255.5, 1)), "  255.5");
        assert_eq!(format!("{:>7}", fmt_fixed(-1.0, 1)), "   -1.0");
        assert_eq!(format!("{:>7}", fmt_fixed(4974.9375, 1)), " 4974.9");
    }

    /// `(int)Math.Round(value)` (`JoltScene.cs` 790): ties to even, and the
    /// cast saturates as on .NET 10 — NaN becomes cell 0, and an infinity
    /// or a huge value becomes an `i32` limit the range check refuses.
    #[test]
    fn the_grid_index_is_ties_to_even_and_the_cast_saturates() {
        assert_eq!(grid_index(2.5), 2);
        assert_eq!(grid_index(3.5), 4);
        assert_eq!(grid_index(-0.5), 0);
        assert_eq!(grid_index(255.7), 256);
        assert_eq!(grid_index(300.0), 300);
        assert_eq!(grid_index(0.0), 0);
        // The pinned cast sends NaN to cell 0, not outside the region:
        // `heights NaN NaN` reads Heightmap[0,0] on the pinned C#.
        assert_eq!(grid_index(f32::NAN), 0);
        // The infinities and the huge values saturate to the limits, and
        // the range check refuses them exactly as the pinned int does.
        assert_eq!(grid_index(f32::INFINITY), i32::MAX);
        assert_eq!(grid_index(f32::NEG_INFINITY), i32::MIN);
        assert_eq!(grid_index(1e38), i32::MAX);
        assert_eq!(grid_index(-1e38), i32::MIN);
    }

    struct RecordingBackend {
        casts: Vec<([f32; 3], [f32; 3], f32, TerrainProbeFilter)>,
    }

    impl RecordingBackend {
        fn new() -> Self {
            Self { casts: Vec::new() }
        }
    }

    impl TerrainProbeBackend for RecordingBackend {
        fn ray_cast(
            &mut self,
            origin: [f32; 3],
            direction: [f32; 3],
            max_distance: f32,
            filter: TerrainProbeFilter,
        ) -> Option<TerrainProbeHit> {
            self.casts.push((origin, direction, max_distance, filter));
            None
        }
    }

    struct CountingHeightmap {
        reads: RefCell<Vec<(usize, usize)>>,
    }

    impl TerrainProbeHeightmap for CountingHeightmap {
        fn height_at(&self, x: usize, y: usize) -> f32 {
            self.reads.borrow_mut().push((x, y));
            7.5
        }
    }

    fn words(items: &[&str]) -> Vec<String> {
        items.iter().map(|word| (*word).to_string()).collect()
    }

    /// The dispatch answers the three terrain commands and nothing else, in
    /// the pinned order, and every probe casts the same ray shape.
    #[test]
    fn the_dispatch_answers_the_three_terrain_commands() {
        let scene = TerrainProbeScene {
            size_x: 256,
            size_y: 256,
            heightmap: None,
            water: None,
        };
        let mut backend = RecordingBackend::new();
        let lines = terrain_command_lines(&words(&["jolt", "terraintest"]), &scene, &mut backend)
            .expect("terraintest");
        assert_eq!(lines.len(), 8);
        assert_eq!(backend.casts.len(), 6);
        let n = 256.0f32;
        let expected = [
            [1.0, 1.0],
            [n / 2.0, n / 2.0],
            [n - 1.0, n - 1.0],
            [n - 0.5, n - 0.5],
            [n, n],
            [n + 0.5, n + 0.5],
        ];
        for (index, (origin, direction, max_distance, filter)) in backend.casts.iter().enumerate() {
            assert_eq!(origin[0], expected[index][0], "cast {index} x");
            assert_eq!(origin[1], expected[index][1], "cast {index} y");
            assert_eq!(origin[2], 5000.0, "cast {index} z");
            assert_eq!(*direction, [0.0, 0.0, -1.0], "cast {index} direction");
            assert_eq!(*max_distance, 10000.0, "cast {index} max");
            assert_eq!(*filter, TerrainProbeFilter::All, "cast {index} filter");
        }
        // The other two commands cast the Terrain or All filter on their own
        // token, and a short or unparsable command answers nothing.
        let mut backend = RecordingBackend::new();
        assert!(
            terrain_command_lines(&words(&["jolt", "probe", "30", "40"]), &scene, &mut backend)
                .is_some()
        );
        assert_eq!(backend.casts.len(), 1);
        assert_eq!(backend.casts[0].3, TerrainProbeFilter::All);
        let mut backend = RecordingBackend::new();
        assert!(
            terrain_command_lines(
                &words(&["jolt", "heights", "30", "40"]),
                &scene,
                &mut backend
            )
            .is_some()
        );
        assert_eq!(backend.casts[0].3, TerrainProbeFilter::Terrain);
        for cmd in [
            vec![],
            words(&["jolt"]),
            words(&["jolt", "nope"]),
            words(&["jolt", "capacity"]),
            words(&["jolt", "probe", "30"]),
            words(&["jolt", "probe", "a", "b"]),
            words(&["jolt", "heights", "x", "y"]),
            words(&["jolt", "probe", "", "40"]),
        ] {
            let mut backend = RecordingBackend::new();
            assert!(
                terrain_command_lines(&cmd, &scene, &mut backend).is_none(),
                "{cmd:?}"
            );
            assert!(backend.casts.is_empty());
        }
        // Extra entries after the tokens are ignored, as the pinned
        // conditions are.
        let mut backend = RecordingBackend::new();
        assert!(
            terrain_command_lines(
                &words(&["jolt", "terraintest", "extra"]),
                &scene,
                &mut backend
            )
            .is_some()
        );
        let mut backend = RecordingBackend::new();
        assert!(
            terrain_command_lines(
                &words(&["jolt", "heights", "30", "40", "extra"]),
                &scene,
                &mut backend
            )
            .is_some()
        );
    }

    /// The heightmap read stays inside the region size, `Math.Round` picks
    /// the cell (NaN picks cell 0, as the pinned saturating cast does), and
    /// a missing heightmap or water plane answers NaN and 0.
    #[test]
    fn heights_reads_the_cell_the_rounding_picks_and_nothing_outside() {
        let map = CountingHeightmap {
            reads: RefCell::new(Vec::new()),
        };
        let scene = TerrainProbeScene {
            size_x: 256,
            size_y: 256,
            heightmap: Some(&map),
            water: Some(12.5),
        };
        let mut backend = RecordingBackend::new();
        let lines = terrain_command_lines(
            &words(&["jolt", "heights", "2.5", "40"]),
            &scene,
            &mut backend,
        )
        .expect("heights");
        assert!(lines[0].contains("heights at (2.5,40.0):"));
        assert!(lines[2].contains("7.500"));
        assert_eq!(*map.reads.borrow(), vec![(2, 40)]);
        // NaN reads cell 0, the cell the pinned saturating cast gives it,
        // and the y token parses on its own.
        map.reads.borrow_mut().clear();
        let mut backend = RecordingBackend::new();
        let lines = terrain_command_lines(
            &words(&["jolt", "heights", "NaN", "NaN"]),
            &scene,
            &mut backend,
        )
        .expect("heights");
        assert!(lines[2].contains("7.500"));
        assert_eq!(*map.reads.borrow(), vec![(0, 0)]);
        map.reads.borrow_mut().clear();
        let mut backend = RecordingBackend::new();
        let lines = terrain_command_lines(
            &words(&["jolt", "heights", "NaN", "30"]),
            &scene,
            &mut backend,
        )
        .expect("heights");
        assert!(lines[2].contains("7.500"));
        assert_eq!(*map.reads.borrow(), vec![(0, 30)]);
        // The region edge: cell 256 is outside a 256-wide region.
        map.reads.borrow_mut().clear();
        let mut backend = RecordingBackend::new();
        let lines = terrain_command_lines(
            &words(&["jolt", "heights", "255.7", "10"]),
            &scene,
            &mut backend,
        )
        .expect("heights");
        assert!(lines[2].contains("NaN"));
        assert!(map.reads.borrow().is_empty());
        // The same guard on the Y edge and on both lower bounds: 255.7
        // rounds to cell 256, one past the Y edge; -5.5 rounds to -6, below
        // the lower bound of its own axis. Each token keeps the other axis
        // inside the region, so only that bound can refuse it; none reads a
        // cell and the (b) line prints NaN.
        for (x_token, y_token) in [("30", "255.7"), ("30", "-5.5"), ("-5.5", "40")] {
            map.reads.borrow_mut().clear();
            let mut backend = RecordingBackend::new();
            let lines = terrain_command_lines(
                &words(&["jolt", "heights", x_token, y_token]),
                &scene,
                &mut backend,
            )
            .expect("heights");
            assert!(lines[2].contains("NaN"), "heights {x_token} {y_token}");
            assert!(
                map.reads.borrow().is_empty(),
                "heights {x_token} {y_token} read a cell"
            );
        }
        // A missing heightmap reads nothing.
        let scene = TerrainProbeScene {
            size_x: 256,
            size_y: 256,
            heightmap: None,
            water: None,
        };
        let mut backend = RecordingBackend::new();
        let lines = terrain_command_lines(
            &words(&["jolt", "heights", "30", "40"]),
            &scene,
            &mut backend,
        )
        .expect("heights");
        assert!(lines[2].contains("NaN"));
        assert!(lines[3].contains("0.000"));
    }
}
