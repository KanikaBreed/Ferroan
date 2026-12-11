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
//     (HandleSaveOarConsoleCommand, DEFAULT_OAR_BACKUP_FILENAME)
//   OpenSim-NGC/OpenSim-Tranquillity @ 7dbaf74dd6d4c520d31875b7e37a31fade29323a
// Ferroan changes: Copyright (c) 2026 Ferroan contributors,
// SPDX-License-Identifier: MIT

//! `save oar` as `HandleSaveOarConsoleCommand` parses it.
//!
//! The line is already split, command words included, as [`super::console`]
//! takes it for `load oar`, and the two share that module's `NDesk.Options`
//! tokenizer. An option the table does not register stays positional. A required
//! value that never arrives is an `OptionException` and the save does not start.
//! Every `--` is dropped and the first one closes the options; a trailing `+`
//! enables the option its stem names, a value option receiving the whole
//! argument, and a trailing `-` disables it with no value; and a single-dash
//! token whose full name the table does not register bundles into its first
//! character when that character is a registered short option. Both of the
//! handler's short options, `p` and `h`, take a value, so the bundle consumes
//! the rest of the token as that value: the recording's `-ph x` warns and writes
//! `x`, and `-pisle` warns and writes `region.oar`. None of this grammar is
//! inferred — the fixture's `grammar` group records every form through the
//! pin's own parse and the handler both.
//!
//! `-profile` takes a value, writes its warning and does nothing else. The three
//! options P5.63a and P5.64 read — `home`, `publish` and `perm` — are parsed into
//! the dictionary as the handler builds it; this row's writer reads only
//! `--noassets` and `--all`. The overwrite check the handler comments out is not
//! here, so an existing file is truncated.

use super::console::{DEFAULT_PATH, option_parts};

/// `Console.WriteLine`'s text for `-profile`, leading and trailing line feeds
/// included.
const PROFILE_WARN: &str =
    "\n WARNING: -profile option is obsolete and it will not work. Use -home instead.\n";

#[derive(Clone, Copy)]
enum SaveValue {
    Profile,
    Home,
    Permission,
}

#[derive(Clone, Copy)]
enum SaveSpec {
    Flag,
    Value(SaveValue),
}

struct Pending {
    display: String,
    value: SaveValue,
}

/// The dictionary `HandleSaveOarConsoleCommand` builds when the save starts.
///
/// `home` and `check_permissions` are `None` when the option was not given and
/// `Some` of the value when it was, including an empty one. `notices` are the
/// `[ARCHIVER]`-free console lines the command wrote, in order: one per
/// `-profile` it saw. Each is the text the command hands to `Console.WriteLine`,
/// not the bytes the console then emits: `WriteLine` appends the platform's line
/// terminator, so on Linux the recorded `-profile` output carries one line feed
/// more than `PROFILE_WARN` does and a Windows console carries `\r\n`.
#[derive(Clone, Debug)]
pub struct SaveOarOptions {
    /// `mainParams[2]`, or `DEFAULT_OAR_BACKUP_FILENAME`.
    pub path: String,
    /// `options["home"]`, from `-h` or `--home`.
    pub home: Option<String>,
    /// `options["noassets"]`.
    pub no_assets: bool,
    /// `options["wipe-owners"]`, from `--publish`. P5.63a reads it.
    pub wipe_owners: bool,
    /// `options["checkPermissions"]`, from `--perm`. P5.64 reads it.
    pub check_permissions: Option<String>,
    /// `options["all"]`.
    pub all: bool,
    /// The console lines the command wrote, in order.
    pub notices: Vec<String>,
}

/// What the console command does with one already-split line.
#[derive(Clone, Debug)]
pub enum SaveOarParse {
    /// `ArchiveRegion` runs.
    Ready(SaveOarOptions),
    /// `NDesk.Options.OptionException`. `ArchiveRegion` does not run.
    Option {
        message: String,
        notices: Vec<String>,
    },
}

/// Parse one `save oar` line. `args` carries the command words, so the path is
/// `args[2]` when there are three pieces and the default otherwise.
pub fn parse_save_oar(args: &[&str]) -> SaveOarParse {
    let mut options = SaveOarOptions {
        path: DEFAULT_PATH.to_owned(),
        home: None,
        no_assets: false,
        wipe_owners: false,
        check_permissions: None,
        all: false,
        notices: Vec::new(),
    };
    let mut pending: Option<Pending> = None;
    let mut positionals: Vec<String> = Vec::new();
    let mut options_open = true;
    for argument in args {
        // Every `--` is dropped, so `save oar -- -- region.oar` writes
        // `region.oar`, and the first one closes the options, so
        // `save oar -- --noassets` writes a file called `--noassets`. The
        // fixture's `grammar` group records both, and records that a `--` does
        // not feed a value that is still waiting: `save oar --home -- x.oar`
        // ends in the missing-value exception. A required value that never
        // arrives is reported at the end of the line.
        if *argument == "--" {
            options_open = false;
            continue;
        }
        if !options_open {
            positionals.push((*argument).to_owned());
            continue;
        }
        if let Some(waiting) = pending.take() {
            apply(&mut options, waiting.value, Some(argument));
            continue;
        }
        let Some(parts) = option_parts(argument) else {
            positionals.push((*argument).to_owned());
            continue;
        };
        if let Some(spec) = spec(&parts.name) {
            match spec {
                SaveSpec::Flag => set_flag(&mut options, &parts.name, true),
                SaveSpec::Value(value) => {
                    if let Some(inline) = parts.value {
                        apply(&mut options, value, Some(&inline));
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
                SaveSpec::Flag => set_flag(&mut options, stem, false),
                SaveSpec::Value(value) => apply(&mut options, value, None),
            }
            continue;
        }
        if let Some(stem) = parts.name.strip_suffix('+')
            && let Some(spec) = spec(stem)
        {
            match spec {
                SaveSpec::Flag => set_flag(&mut options, stem, true),
                SaveSpec::Value(value) => apply(&mut options, value, Some(argument)),
            }
            continue;
        }
        // A single-dash token whose full name the table does not register is
        // walked from its first character, and both of the save table's short
        // options take a value: the walk stops at the first one and the rest of
        // the token becomes its value, so the recording's `-ph x` warns and
        // writes `x` and `-pisle` warns and writes `region.oar`. The walk runs
        // over the whole token after the dash, separator and value re-joined as
        // `console.rs` re-joins them for the load table: the load recording's
        // `-md=x` walked the `=` and refused it, so the separator is part of
        // the token the walk sees. A token whose first character is
        // unregistered stays positional, `-q` being the recording's. The walk
        // never continues past its first character here, because the save table
        // registers no short flag, so the `Cannot bundle unregistered option`
        // refusal the load table's walk can reach is not reachable on this one.
        if parts.flag == "-" {
            let bundled = match (parts.separator, parts.value.as_deref()) {
                (Some(separator), Some(value)) => format!("{}{separator}{value}", parts.name),
                _ => parts.name.clone(),
            };
            let mut buf = [0u8; 4];
            if let Some(first) = bundled.chars().next()
                && let Some(SaveSpec::Value(value)) = spec(first.encode_utf8(&mut buf))
            {
                let rest = &bundled[first.len_utf8()..];
                apply(
                    &mut options,
                    value,
                    if rest.is_empty() { None } else { Some(rest) },
                );
                continue;
            }
        }
        positionals.push((*argument).to_owned());
    }
    if let Some(waiting) = pending {
        return SaveOarParse::Option {
            message: format!("Missing required value for option '{}'.", waiting.display),
            notices: options.notices,
        };
    }
    options.path = if positionals.len() > 2 {
        positionals[2].clone()
    } else {
        DEFAULT_PATH.to_owned()
    };
    SaveOarParse::Ready(options)
}

/// `HandleSaveOarConsoleCommand`'s six registrations.
fn spec(name: &str) -> Option<SaveSpec> {
    Some(match name {
        "p" | "profile" => SaveSpec::Value(SaveValue::Profile),
        "h" | "home" => SaveSpec::Value(SaveValue::Home),
        "noassets" => SaveSpec::Flag,
        "publish" => SaveSpec::Flag,
        "perm" => SaveSpec::Value(SaveValue::Permission),
        "all" => SaveSpec::Flag,
        _ => return None,
    })
}

fn set_flag(options: &mut SaveOarOptions, name: &str, enabled: bool) {
    match name {
        "noassets" => options.no_assets = enabled,
        "publish" => options.wipe_owners = enabled,
        "all" => options.all = enabled,
        _ => {}
    }
}

fn apply(options: &mut SaveOarOptions, value: SaveValue, raw: Option<&str>) {
    match value {
        SaveValue::Profile => options.notices.push(PROFILE_WARN.to_owned()),
        SaveValue::Home => options.home = raw.map(str::to_owned),
        SaveValue::Permission => options.check_permissions = raw.map(str::to_owned),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ready(args: &[&str]) -> SaveOarOptions {
        match parse_save_oar(args) {
            SaveOarParse::Ready(options) => options,
            SaveOarParse::Option { message, notices } => {
                panic!("option exception {message:?} with {notices:?}")
            }
        }
    }

    #[test]
    fn a_bare_line_writes_the_default_path_and_nothing_else() {
        let options = ready(&["save", "oar"]);
        assert_eq!(options.path, "region.oar");
        assert_eq!(options.home, None);
        assert!(!options.no_assets);
        assert!(!options.wipe_owners);
        assert_eq!(options.check_permissions, None);
        assert!(!options.all);
        assert!(options.notices.is_empty());
    }

    #[test]
    fn the_third_piece_is_the_path() {
        assert_eq!(
            ready(&["save", "oar", "maps/isle.oar"]).path,
            "maps/isle.oar"
        );
        assert_eq!(ready(&["save", "oar", "--all", "a.oar"]).path, "a.oar");
        // A fourth piece is ignored, as `mainParams[2]` is.
        assert_eq!(ready(&["save", "oar", "a.oar", "b.oar"]).path, "a.oar");
        // A piece before the options is still positional at its own index.
        assert_eq!(ready(&["save", "oar", "--noassets"]).path, "region.oar");
    }

    #[test]
    fn noassets_and_all_set_the_flags_the_writer_reads() {
        assert!(ready(&["save", "oar", "--noassets"]).no_assets);
        assert!(ready(&["save", "oar", "--all"]).all);
        assert!(ready(&["save", "oar", "--all", "--noassets"]).all);
        assert!(!ready(&["save", "oar"]).all);
    }

    #[test]
    fn profile_warns_and_is_ignored() {
        let options = ready(&["save", "oar", "-profile", "isle"]);
        assert_eq!(options.notices, vec![PROFILE_WARN.to_owned()]);
        assert_eq!(options.path, "region.oar");
        // Twice on the line is two warnings, in order.
        let options = ready(&["save", "oar", "-p", "a", "-p", "b"]);
        assert_eq!(options.notices.len(), 2);
        assert_eq!(options.notices[0], PROFILE_WARN);
        // The inline value warns the same way.
        let options = ready(&["save", "oar", "--profile=isle"]);
        assert_eq!(options.notices, vec![PROFILE_WARN.to_owned()]);
    }

    #[test]
    fn home_and_perm_reach_the_dictionary() {
        let options = ready(&["save", "oar", "-h", "Some Resident"]);
        assert_eq!(options.home.as_deref(), Some("Some Resident"));
        let options = ready(&["save", "oar", "--home="]);
        assert_eq!(options.home.as_deref(), Some(""));
        let options = ready(&["save", "oar", "--perm=full"]);
        assert_eq!(options.check_permissions.as_deref(), Some("full"));
        let options = ready(&["save", "oar", "--publish"]);
        assert!(options.wipe_owners);
    }

    #[test]
    fn a_missing_required_value_is_an_option_exception() {
        match parse_save_oar(&["save", "oar", "--home"]) {
            SaveOarParse::Option { message, notices } => {
                assert_eq!(message, "Missing required value for option '--home'.");
                assert!(notices.is_empty());
            }
            SaveOarParse::Ready(options) => panic!("expected an exception, got {options:?}"),
        }
        // A warning written before the exception is still reported with it.
        match parse_save_oar(&["save", "oar", "-p", "a", "--home"]) {
            SaveOarParse::Option { notices, .. } => assert_eq!(notices.len(), 1),
            SaveOarParse::Ready(options) => panic!("expected an exception, got {options:?}"),
        }
    }

    #[test]
    fn an_unregistered_option_stays_positional() {
        // `--wat` is not registered, so it is a positional at index 2.
        assert_eq!(ready(&["save", "oar", "--wat"]).path, "--wat");
        // `-q` is not a registered short option either, and a `+` on a stem the
        // table does not know leaves the whole argument positional.
        assert_eq!(ready(&["save", "oar", "-q"]).path, "-q");
        assert_eq!(ready(&["save", "oar", "--wat+"]).path, "--wat+");
        // `-p` on its own is the registered short option and takes a value.
        let options = ready(&["save", "oar", "-p", "isle"]);
        assert_eq!(options.notices, vec![PROFILE_WARN.to_owned()]);
        assert_eq!(options.path, "region.oar");
    }

    #[test]
    fn a_bundle_of_a_short_option_takes_the_rest_as_its_value() {
        // Both short options the handler registers take a value, and the
        // recording walks a single-dash token into its first character: `-ph x`
        // consumes `h` as the profile option's value, writes the warning, and
        // leaves `x` the positional at index 2.
        let options = ready(&["save", "oar", "-ph", "x"]);
        assert_eq!(options.path, "x");
        assert_eq!(options.notices, vec![PROFILE_WARN.to_owned()]);
        assert!(options.home.is_none());
        // `-pisle` bundles the same way with the value inline.
        let options = ready(&["save", "oar", "-pisle"]);
        assert_eq!(options.path, "region.oar");
        assert_eq!(options.notices, vec![PROFILE_WARN.to_owned()]);
    }

    #[test]
    fn a_double_dash_closes_the_options_and_every_one_is_dropped() {
        let options = ready(&["save", "oar", "--", "--", "region.oar"]);
        assert_eq!(options.path, "region.oar");
        let options = ready(&["save", "oar", "--", "--noassets"]);
        assert!(!options.no_assets);
        assert_eq!(options.path, "--noassets");
    }

    #[test]
    fn a_trailing_minus_disables_and_a_trailing_plus_enables() {
        assert!(!ready(&["save", "oar", "--all-"]).all);
        assert!(ready(&["save", "oar", "--all+"]).all);
        // A disabled option that was never set stays unset.
        assert!(!ready(&["save", "oar", "--noassets-"]).no_assets);
        // The recording's value options: `+` passes the whole argument as the
        // value, and `-` passes none, which the pin's dictionary holds as null
        // and this parser as `None`.
        assert_eq!(
            ready(&["save", "oar", "--home+"]).home.as_deref(),
            Some("--home+")
        );
        assert_eq!(ready(&["save", "oar", "--home-", "region.oar"]).home, None);
    }

    #[test]
    fn a_colon_separates_a_value_as_the_equals_sign_does() {
        let options = ready(&["save", "oar", "--home:Isle"]);
        assert_eq!(options.home.as_deref(), Some("Isle"));
    }
}
