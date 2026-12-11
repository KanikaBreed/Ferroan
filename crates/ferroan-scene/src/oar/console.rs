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
//   Source/OpenSim.Region.CoreModules/World/Archiver/ArchiverModule.cs
//     (HandleLoadOarConsoleCommand)
//   Source/OpenSim.Region.CoreModules/Framework/UserManagement/UserManagementModule.cs
//     (GetUserIdByName)
//   KanikaBreed/OpenSim-Tranquillity @ 41f18f983bb2bfc82e033fed410d361ba57d5aa4
// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT

//! `load oar` as `HandleLoadOarConsoleCommand` parses it.
//!
//! The line is already split. A vector that does not parse is logged and that
//! option stays at its default; the load still starts (TB209). An unresolved
//! `--default-user` is logged and the load does not start. A missing required
//! value, or a bundle of an unregistered short option, is `OptionException`
//! and the load does not start. Unknown options stay positional on this
//! `NDesk.Options`. This does not open the archive.

use uuid::Uuid;

use crate::parcels::vector_text::{parse_f32, vector3};

const MIN_SIMULATION_HEIGHT: f32 = -100.0;
const MAX_SIMULATION_HEIGHT: f32 = 50_000.0;
/// `ArchiverModule.DEFAULT_OAR_BACKUP_FILENAME`, which both archiver console
/// commands fall back to. `save_console` shares it.
pub(super) const DEFAULT_PATH: &str = "region.oar";
/// `float.Parse("NaN")` in the en-US culture. Rust's `f32::NAN` is the other sign.
const PARSE_NAN: u32 = 0xFFC0_0000;

const DISPLACEMENT_ERR: &str = "[ARCHIVER MODULE] failure parsing displacement";
const DISPLACEMENT_HINT: &str =
    "[ARCHIVER MODULE]    Must be represented as vector3: --displacement \"<128,128,0>\"";
const ROTATION_ERR: &str = "[ARCHIVER MODULE] failure parsing rotation";
const ROTATION_HINT: &str =
    "[ARCHIVER MODULE]    Must be an angle in degrees between -360 and +360: --rotation 45";
const CENTER_WARN: &str = "[ARCHIVER MODULE] Warning: --rotation-center no longer does anything and will be removed soon!";
const CENTER_ERR: &str = "[ARCHIVER MODULE] failure parsing rotation displacement";
const CENTER_HINT: &str =
    "[ARCHIVER MODULE]    Must be represented as vector3: --rotation-center \"<128,128,0>\"";
const ORIGIN_ERR: &str = "[ARCHIVER MODULE] failure parsing bounding cube origin";
const ORIGIN_HINT: &str =
    "[ARCHIVER MODULE]    Must be represented as vector3: --bounding-origin \"<128,128,0>\"";
const SIZE_ERR: &str = "[ARCHIVER MODULE] failure parsing bounding cube size";
const SIZE_HINT: &str = "[ARCHIVER MODULE]    Must be represented as a positive vector3: --bounding-size \"<256,256,4096>\"";

/// Region edge lengths. The console reads `RegionSizeX` and `RegionSizeY`.
#[derive(Clone, Copy, Debug)]
pub struct LoadOarRegion {
    pub size_x: f32,
    pub size_y: f32,
}

/// The dictionary `HandleLoadOarConsoleCommand` builds when the load starts.
///
/// Flag keys are present only when the flag is set. `default_user` is present
/// only when the name resolved. The four vectors and the rotation are always
/// inserted. `notices` are the `[ARCHIVER MODULE]` lines, in order.
#[derive(Clone, Debug)]
pub struct LoadOarOptions {
    pub path: String,
    pub merge: bool,
    pub merge_replace_objects: bool,
    pub skip_assets: bool,
    pub force_assets: bool,
    pub merge_terrain: bool,
    pub merge_parcels: bool,
    pub no_objects: bool,
    pub no_default_user: bool,
    pub lookup_aliases: bool,
    pub debug: bool,
    pub default_user: Option<Uuid>,
    pub displacement: [f32; 3],
    pub rotation: f32,
    pub rotation_center: [f32; 3],
    pub bounding_origin: [f32; 3],
    pub bounding_size: [f32; 3],
    pub notices: Vec<String>,
}

/// What the console command does with one already-split line.
#[derive(Clone, Debug)]
pub enum LoadOarParse {
    /// `DearchiveRegion` runs. A missing archive is this variant: the command
    /// reached the load.
    Ready(LoadOarOptions),
    /// `--default-user` did not resolve. `DearchiveRegion` does not run.
    Aborted(LoadOarOptions),
    /// `NDesk.Options.OptionException`. `DearchiveRegion` does not run.
    Option {
        message: String,
        notices: Vec<String>,
    },
}

#[derive(Clone, Copy)]
enum Value {
    DefaultUser,
    Displacement,
    Rotation,
    RotationCenter,
    BoundingOrigin,
    BoundingSize,
}

enum Spec {
    Flag(&'static str),
    Value(Value),
}

struct Pending {
    display: String,
    value: Value,
}

struct Built {
    options: LoadOarOptions,
    /// The raw `--default-user` text. Empty means the key is absent.
    user_text: String,
    size_x: f32,
    size_y: f32,
}

/// Parse one `load oar` line.
///
/// `lookup` is `GetUserIdByName(first, last)`. The split on a single space,
/// dropping empty pieces, is done here, and only the first two pieces are
/// passed. `None` and a nil id are both "not found". Fewer than two pieces
/// logs the format line and does not call `lookup`.
pub fn parse_load_oar(
    args: &[&str],
    region: LoadOarRegion,
    mut lookup: impl FnMut(&str, &str) -> Option<Uuid>,
) -> LoadOarParse {
    let mut built = Built::new(region);
    let mut pending: Option<Pending> = None;
    let mut positionals: Vec<String> = Vec::new();
    let mut options_open = true;
    for argument in args {
        // NDesk tests `argument == "--"` on every argument, before it feeds a
        // value that is still waiting and before it keeps a positional. Every
        // `--` is dropped, so `load oar -- -- f.oar` loads `f.oar`. A required
        // value that never arrives is reported at the end of the line.
        if *argument == "--" {
            options_open = false;
            continue;
        }
        if !options_open {
            positionals.push((*argument).to_owned());
            continue;
        }
        if let Some(waiting) = pending.take() {
            built.apply(waiting.value, Some(argument));
            continue;
        }
        let Some(parts) = option_parts(argument) else {
            positionals.push((*argument).to_owned());
            continue;
        };
        if let Some(spec) = spec(&parts.name) {
            match spec {
                Spec::Flag(name) => built.set_flag(name, true),
                Spec::Value(value) => {
                    if let Some(inline) = parts.value {
                        built.apply(value, Some(&inline));
                    } else {
                        pending = Some(Pending {
                            display: format!("{}{}", parts.flag, parts.name),
                            value,
                        });
                    }
                }
            }
            continue;
        }
        if let Some(stem) = parts.name.strip_suffix('-')
            && let Some(spec) = spec(stem)
        {
            match spec {
                Spec::Flag(name) => built.set_flag(name, false),
                Spec::Value(value) => built.apply(value, None),
            }
            continue;
        }
        // `ParseBool` also accepts a trailing `+`. A flag is set. A value
        // option receives the whole argument, which then fails the vector or
        // angle parse and the load continues.
        if let Some(stem) = parts.name.strip_suffix('+')
            && let Some(spec) = spec(stem)
        {
            match spec {
                Spec::Flag(name) => built.set_flag(name, true),
                Spec::Value(value) => built.apply(value, Some(argument)),
            }
            continue;
        }
        if parts.flag == "-" {
            let bundled = match (parts.separator, parts.value.as_deref()) {
                (Some(separator), Some(value)) => format!("{}{separator}{value}", parts.name),
                _ => parts.name.clone(),
            };
            match bundle(&bundled, &mut built) {
                Ok(true) => continue,
                Ok(false) => {}
                Err(message) => {
                    return LoadOarParse::Option {
                        message,
                        notices: built.options.notices,
                    };
                }
            }
        }
        positionals.push((*argument).to_owned());
    }
    if let Some(waiting) = pending {
        return LoadOarParse::Option {
            message: format!("Missing required value for option '{}'.", waiting.display),
            notices: built.options.notices,
        };
    }
    built.options.path = if positionals.len() > 2 {
        positionals[2].clone()
    } else {
        DEFAULT_PATH.to_owned()
    };
    if built.user_text.is_empty() {
        return LoadOarParse::Ready(built.options);
    }
    if resolve_user(&mut built, &mut lookup) {
        LoadOarParse::Ready(built.options)
    } else {
        LoadOarParse::Aborted(built.options)
    }
}

fn resolve_user(built: &mut Built, lookup: &mut impl FnMut(&str, &str) -> Option<Uuid>) -> bool {
    let parts: Vec<&str> = built
        .user_text
        .split(' ')
        .filter(|part| !part.is_empty())
        .collect();
    let found = if parts.len() < 2 {
        built.options.notices.push(format!(
            "[ARCHIVER MODULE] default user \"{}\" must be in format \"First Last\"",
            built.user_text
        ));
        None
    } else {
        lookup(parts[0], parts[1]).filter(|id| !id.is_nil())
    };
    if let Some(id) = found {
        built.options.default_user = Some(id);
        true
    } else {
        built.options.notices.push(format!(
            "[ARCHIVER MODULE] cannot find specified default user {}",
            built.user_text
        ));
        false
    }
}

/// One argument split into its prefix, name, separator and value.
///
/// `save_console` parses `save oar` with the same `NDesk.Options` rules, so this
/// is shared rather than written twice.
pub(super) struct Parts {
    pub(super) flag: &'static str,
    pub(super) name: String,
    /// `=` or `:` when the argument had one. A short bundle keeps it.
    pub(super) separator: Option<char>,
    /// `None` when the argument has no `=` or `:`. `Some("")` is an empty value.
    pub(super) value: Option<String>,
}

pub(super) fn option_parts(argument: &str) -> Option<Parts> {
    let (flag, rest) = if let Some(rest) = argument.strip_prefix("--") {
        ("--", rest)
    } else if let Some(rest) = argument.strip_prefix('-') {
        ("-", rest)
    } else {
        let rest = argument.strip_prefix('/')?;
        ("/", rest)
    };
    if rest.is_empty() {
        return None;
    }
    if let Some(index) = rest.find(['=', ':']) {
        let separator = rest[index..].chars().next();
        Some(Parts {
            flag,
            name: rest[..index].to_owned(),
            separator,
            value: Some(rest[index + 1..].to_owned()),
        })
    } else {
        Some(Parts {
            flag,
            name: rest.to_owned(),
            separator: None,
            value: None,
        })
    }
}

fn spec(name: &str) -> Option<Spec> {
    Some(match name {
        "m" | "merge" => Spec::Flag("merge"),
        "mergeReplaceObjects" => Spec::Flag("mergeReplaceObjects"),
        "s" | "skip-assets" => Spec::Flag("skip-assets"),
        "force-assets" => Spec::Flag("force-assets"),
        "merge-terrain" | "force-terrain" | "forceterrain" => Spec::Flag("merge-terrain"),
        "merge-parcels" | "force-parcels" | "forceparcels" => Spec::Flag("merge-parcels"),
        "no-objects" => Spec::Flag("no-objects"),
        "no-defaultuser" => Spec::Flag("no-defaultuser"),
        "lookup-aliases" => Spec::Flag("lookup-aliases"),
        "d" | "debug" => Spec::Flag("debug"),
        "default-user" => Spec::Value(Value::DefaultUser),
        "displacement" => Spec::Value(Value::Displacement),
        "rotation" => Spec::Value(Value::Rotation),
        "rotation-center" => Spec::Value(Value::RotationCenter),
        "bounding-origin" => Spec::Value(Value::BoundingOrigin),
        "bounding-size" => Spec::Value(Value::BoundingSize),
        _ => return None,
    })
}

/// `Ok(false)` means the token is not a bundle. The first unregistered
/// character after a registered short flag is the bundle error.
fn bundle(body: &str, built: &mut Built) -> Result<bool, String> {
    let Some(first) = body.chars().next() else {
        return Ok(false);
    };
    if !is_short_flag(first) {
        return Ok(false);
    }
    let mut rest = body;
    let mut index = 0usize;
    while let Some(ch) = rest.chars().next() {
        let mut buf = [0u8; 4];
        let name = ch.encode_utf8(&mut buf);
        match spec(name) {
            Some(Spec::Flag(flag)) => {
                built.set_flag(flag, true);
                rest = &rest[ch.len_utf8()..];
                index += 1;
            }
            Some(Spec::Value(value)) => {
                let after = &rest[ch.len_utf8()..];
                let inline = if after.is_empty() { None } else { Some(after) };
                built.apply(value, inline);
                return Ok(true);
            }
            None => {
                if index == 0 {
                    return Ok(false);
                }
                return Err(format!("Cannot bundle unregistered option '-{ch}'."));
            }
        }
    }
    Ok(true)
}

fn is_short_flag(ch: char) -> bool {
    let mut buf = [0u8; 4];
    matches!(spec(ch.encode_utf8(&mut buf)), Some(Spec::Flag(_)))
}

impl Built {
    fn new(region: LoadOarRegion) -> Self {
        let span = MAX_SIMULATION_HEIGHT - MIN_SIMULATION_HEIGHT;
        Self {
            size_x: region.size_x,
            size_y: region.size_y,
            options: LoadOarOptions {
                path: DEFAULT_PATH.to_owned(),
                merge: false,
                merge_replace_objects: false,
                skip_assets: false,
                force_assets: false,
                merge_terrain: false,
                merge_parcels: false,
                no_objects: false,
                no_default_user: false,
                lookup_aliases: false,
                debug: false,
                default_user: None,
                displacement: [0.0, 0.0, 0.0],
                rotation: 0.0,
                rotation_center: [region.size_x / 2.0, region.size_y / 2.0, 0.0],
                bounding_origin: [0.0, 0.0, MIN_SIMULATION_HEIGHT],
                bounding_size: [region.size_x, region.size_y, span],
                notices: Vec::new(),
            },
            user_text: String::new(),
        }
    }

    fn set_flag(&mut self, name: &str, enabled: bool) {
        let slot = match name {
            "merge" => &mut self.options.merge,
            "mergeReplaceObjects" => &mut self.options.merge_replace_objects,
            "skip-assets" => &mut self.options.skip_assets,
            "force-assets" => &mut self.options.force_assets,
            "merge-terrain" => &mut self.options.merge_terrain,
            "merge-parcels" => &mut self.options.merge_parcels,
            "no-objects" => &mut self.options.no_objects,
            "no-defaultuser" => &mut self.options.no_default_user,
            "lookup-aliases" => &mut self.options.lookup_aliases,
            "debug" => &mut self.options.debug,
            _ => return,
        };
        *slot = enabled;
    }

    fn apply(&mut self, value: Value, raw: Option<&str>) {
        match value {
            Value::DefaultUser => self.user_text = raw.unwrap_or("").to_owned(),
            Value::Displacement => self.vector(
                raw,
                |built, parsed| built.options.displacement = parsed,
                [0.0, 0.0, 0.0],
                DISPLACEMENT_ERR,
                DISPLACEMENT_HINT,
            ),
            Value::Rotation => self.rotation(raw),
            Value::RotationCenter => {
                self.options.notices.push(CENTER_WARN.to_owned());
                self.vector(
                    raw,
                    |built, parsed| built.options.rotation_center = parsed,
                    [0.0, 0.0, 0.0],
                    CENTER_ERR,
                    CENTER_HINT,
                );
            }
            Value::BoundingOrigin => self.vector(
                raw,
                |built, parsed| built.options.bounding_origin = parsed,
                [0.0, 0.0, 0.0],
                ORIGIN_ERR,
                ORIGIN_HINT,
            ),
            Value::BoundingSize => {
                // A null value is the region edge and `float.MaxValue`, not the
                // span stored as the initial default.
                let fallback = [self.size_x, self.size_y, f32::MAX];
                self.vector(
                    raw,
                    |built, parsed| built.options.bounding_size = parsed,
                    fallback,
                    SIZE_ERR,
                    SIZE_HINT,
                );
            }
        }
    }

    fn vector(
        &mut self,
        raw: Option<&str>,
        assign: fn(&mut Built, [f32; 3]),
        fallback: [f32; 3],
        error: &str,
        hint: &str,
    ) {
        match raw {
            None => assign(self, fallback),
            Some(text) => match vector3(text) {
                Some(parsed) => assign(self, parsed),
                None => {
                    self.options.notices.push(error.to_owned());
                    self.options.notices.push(hint.to_owned());
                }
            },
        }
    }

    fn rotation(&mut self, raw: Option<&str>) {
        match raw {
            None => self.options.rotation = 0.0,
            Some(text) => match parse_rotation(text) {
                Some(parsed) => self.options.rotation = clamp_rotation(parsed),
                None => {
                    self.options.notices.push(ROTATION_ERR.to_owned());
                    self.options.notices.push(ROTATION_HINT.to_owned());
                }
            },
        }
    }
}

/// `float.Parse` with `NumberStyles.Float | AllowThousands` in en-US.
/// A leading comma fails. Every other comma is removed, which is what that
/// overload did to `1,23`, `1,,234` and `12,34`.
fn parse_rotation(text: &str) -> Option<f32> {
    let trimmed = text.trim_matches(|c| matches!(c, ' ' | '\t'..='\r'));
    if trimmed.starts_with(',') {
        return None;
    }
    let stripped: String = trimmed.chars().filter(|c| *c != ',').collect();
    let parsed = parse_f32(&stripped)?;
    if parsed.is_nan() {
        Some(f32::from_bits(PARSE_NAN))
    } else {
        Some(parsed)
    }
}

/// `Math.Clamp(rotation, -359f, 359f)`. NaN stays NaN.
fn clamp_rotation(value: f32) -> f32 {
    value.clamp(-359.0, 359.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn load_oar_options_match_the_pin9_console() {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../fixtures/load-oar-options/cases.txt");
        let text = std::fs::read_to_string(&path).unwrap_or_else(|error| {
            panic!("read {}: {error}", path.display());
        });
        let cases = parse_cases(&text);
        assert!(cases.len() > 20, "the fixture has {} cases", cases.len());
        let known = Uuid::parse_str("11111111-2222-3333-4444-555555555555").unwrap();
        for case in &cases {
            let args: Vec<&str> = case.args.iter().map(String::as_str).collect();
            let parsed = parse_load_oar(
                &args,
                LoadOarRegion {
                    size_x: case.size_x,
                    size_y: case.size_y,
                },
                |first, last| {
                    if first.eq_ignore_ascii_case("Known") && last.eq_ignore_ascii_case("Resident")
                    {
                        Some(known)
                    } else {
                        None
                    }
                },
            );
            match (&case.result, parsed) {
                (
                    CaseResult::Option { message, notices },
                    LoadOarParse::Option {
                        message: got,
                        notices: got_notes,
                    },
                ) => {
                    assert_eq!(&got, message, "{}", case.name);
                    assert_eq!(&got_notes, notices, "{}", case.name);
                }
                (CaseResult::Ready(expected), LoadOarParse::Ready(got)) => {
                    assert_options(&case.name, expected, &got);
                }
                (CaseResult::Aborted(expected), LoadOarParse::Aborted(got)) => {
                    assert_options(&case.name, expected, &got);
                }
                (expected, got) => panic!("{}: expected {expected:?} got {got:?}", case.name),
            }
        }
    }

    fn assert_options(name: &str, expected: &LoadOarOptions, got: &LoadOarOptions) {
        assert_eq!(got.path, expected.path, "{name} path");
        assert_eq!(got.merge, expected.merge, "{name} merge");
        assert_eq!(
            got.merge_replace_objects, expected.merge_replace_objects,
            "{name} mergeReplaceObjects"
        );
        assert_eq!(got.skip_assets, expected.skip_assets, "{name} skip-assets");
        assert_eq!(
            got.force_assets, expected.force_assets,
            "{name} force-assets"
        );
        assert_eq!(
            got.merge_terrain, expected.merge_terrain,
            "{name} merge-terrain"
        );
        assert_eq!(
            got.merge_parcels, expected.merge_parcels,
            "{name} merge-parcels"
        );
        assert_eq!(got.no_objects, expected.no_objects, "{name} no-objects");
        assert_eq!(
            got.no_default_user, expected.no_default_user,
            "{name} no-defaultuser"
        );
        assert_eq!(
            got.lookup_aliases, expected.lookup_aliases,
            "{name} lookup-aliases"
        );
        assert_eq!(got.debug, expected.debug, "{name} debug");
        assert_eq!(got.default_user, expected.default_user, "{name} user");
        assert_bits(
            name,
            "displacement",
            &got.displacement,
            &expected.displacement,
        );
        assert_eq!(
            got.rotation.to_bits(),
            expected.rotation.to_bits(),
            "{name} rotation"
        );
        assert_bits(
            name,
            "center",
            &got.rotation_center,
            &expected.rotation_center,
        );
        assert_bits(
            name,
            "origin",
            &got.bounding_origin,
            &expected.bounding_origin,
        );
        assert_bits(name, "size", &got.bounding_size, &expected.bounding_size);
        assert_eq!(got.notices, expected.notices, "{name} logs");
    }

    fn assert_bits(name: &str, label: &str, got: &[f32; 3], expected: &[f32; 3]) {
        assert_eq!(
            got.map(f32::to_bits),
            expected.map(f32::to_bits),
            "{name} {label}"
        );
    }

    #[derive(Debug)]
    enum CaseResult {
        Ready(LoadOarOptions),
        Aborted(LoadOarOptions),
        Option {
            message: String,
            notices: Vec<String>,
        },
    }

    struct Case {
        name: String,
        size_x: f32,
        size_y: f32,
        args: Vec<String>,
        result: CaseResult,
    }

    fn parse_cases(text: &str) -> Vec<Case> {
        let mut cases = Vec::new();
        let mut lines = text.lines().peekable();
        let pin = lines.next().unwrap_or("");
        assert!(
            pin.starts_with("pin 7dbaf74dd6d4c520d31875b7e37a31fade29323a"),
            "fixture pin: {pin}"
        );
        while let Some(line) = lines.next() {
            if line.is_empty() {
                continue;
            }
            let name = line
                .strip_prefix("case ")
                .unwrap_or_else(|| panic!("case line: {line}"))
                .to_owned();
            let region = lines.next().unwrap_or_else(|| panic!("{name}: region"));
            let mut region_parts = region.split(' ');
            assert_eq!(region_parts.next(), Some("region"), "{name}");
            let size_x: f32 = region_parts.next().unwrap().parse().unwrap();
            let size_y: f32 = region_parts.next().unwrap().parse().unwrap();
            let mut args = Vec::new();
            let mut result = String::new();
            let mut message = String::new();
            let mut path = String::new();
            let mut flags = [false; 10];
            let mut user = String::new();
            let mut displacement = [0.0; 3];
            let mut rotation = 0.0;
            let mut center = [0.0; 3];
            let mut origin = [0.0; 3];
            let mut size = [0.0; 3];
            let mut notices = Vec::new();
            for line in lines.by_ref() {
                if line == "end" {
                    break;
                } else if let Some(rest) = line.strip_prefix("arg ") {
                    args.push(rest.to_owned());
                } else if let Some(rest) = line.strip_prefix("result ") {
                    result = rest.to_owned();
                } else if let Some(rest) = line.strip_prefix("message ") {
                    message = rest.to_owned();
                } else if let Some(rest) = line.strip_prefix("path ") {
                    path = rest.to_owned();
                } else if let Some(rest) = line.strip_prefix("user ") {
                    user = rest.to_owned();
                } else if let Some(rest) = line.strip_prefix("log ") {
                    notices.push(rest.to_owned());
                } else if let Some(rest) = line.strip_prefix("displacement ") {
                    displacement = hex3(rest);
                } else if let Some(rest) = line.strip_prefix("rotation ") {
                    rotation = hex1(rest);
                } else if let Some(rest) = line.strip_prefix("center ") {
                    center = hex3(rest);
                } else if let Some(rest) = line.strip_prefix("origin ") {
                    origin = hex3(rest);
                } else if let Some(rest) = line.strip_prefix("size ") {
                    size = hex3(rest);
                } else if let Some((key, value)) = line.split_once(' ') {
                    let on = value == "1";
                    let slot = match key {
                        "merge" => 0,
                        "merge-replace-objects" => 1,
                        "skip-assets" => 2,
                        "force-assets" => 3,
                        "merge-terrain" => 4,
                        "merge-parcels" => 5,
                        "no-objects" => 6,
                        "no-default-user" => 7,
                        "lookup-aliases" => 8,
                        "debug" => 9,
                        _ => panic!("{name}: unknown line {line}"),
                    };
                    flags[slot] = on;
                } else {
                    panic!("{name}: unknown line {line}");
                }
            }
            let options = LoadOarOptions {
                path,
                merge: flags[0],
                merge_replace_objects: flags[1],
                skip_assets: flags[2],
                force_assets: flags[3],
                merge_terrain: flags[4],
                merge_parcels: flags[5],
                no_objects: flags[6],
                no_default_user: flags[7],
                lookup_aliases: flags[8],
                debug: flags[9],
                default_user: if user.is_empty() || user == "-" {
                    None
                } else {
                    Some(
                        Uuid::parse_str(&user)
                            .unwrap_or_else(|error| panic!("{name}: user {user:?}: {error}")),
                    )
                },
                displacement,
                rotation,
                rotation_center: center,
                bounding_origin: origin,
                bounding_size: size,
                notices: notices.clone(),
            };
            let result = match result.as_str() {
                "ready" => CaseResult::Ready(options),
                "aborted" => CaseResult::Aborted(options),
                "option" => CaseResult::Option { message, notices },
                other => panic!("{name}: result {other}"),
            };
            cases.push(Case {
                name,
                size_x,
                size_y,
                args,
                result,
            });
        }
        cases
    }

    fn hex3(text: &str) -> [f32; 3] {
        let mut parts = text.split(' ');
        [
            hex1(parts.next().unwrap()),
            hex1(parts.next().unwrap()),
            hex1(parts.next().unwrap()),
        ]
    }

    fn hex1(text: &str) -> f32 {
        f32::from_bits(u32::from_str_radix(text, 16).unwrap())
    }
}
