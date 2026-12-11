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
//   Source/OpenSim.Region.CoreModules/Avatar/Inventory/Archiver/InventoryArchiverModule.cs
//     (HandleLoadInvConsoleCommand 390-427, DEFAULT_INV_BACKUP_FILENAME 59)
//   OpenSim-NGC/OpenSim-Tranquillity @ 7dbaf74dd6d4c520d31875b7e37a31fade29323a
// Ferroan changes: Copyright (c) 2026 Ferroan contributors,
// SPDX-License-Identifier: MIT

//! `load iar` as `HandleLoadInvConsoleCommand` parses it.
//!
//! The line is already split, and `mainParams` still carries `load` and `iar`
//! at positions 0 and 1. Fewer than six positions log the usage line and the
//! load does not start. The one option is the `m|merge` flag: `--merge=1` and
//! even `--merge=` set it, because the delegate tests the value for null, and
//! a trailing `-` clears it as `NDesk.Options` does for every registered
//! option. An unregistered character in a short bundle is an `OptionException`
//! that leaves the handler; an unknown long option stays positional. This
//! does not open the archive.

/// `DEFAULT_INV_BACKUP_FILENAME`, used when the line names no archive.
pub const DEFAULT_LOAD_PATH: &str = "user-inventory.iar";

/// The usage line the handler logs when the line is too short.
pub const USAGE: &str = "[INVENTORY ARCHIVER]: usage is load iar [-m|--merge] <first name> <last name> <inventory path> <user password> [<load file path>]";

/// The command the handler runs once the line parses.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LoadIarCommand {
    pub first: String,
    pub last: String,
    pub inv_path: String,
    pub password: String,
    pub load_path: String,
    pub merge: bool,
}

/// What the console command does with one already-split line.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LoadIarParse {
    /// `DearchiveInventory` runs.
    Ready(LoadIarCommand),
    /// Fewer than six positions: the usage line logs and the load does not
    /// start.
    Usage,
    /// `NDesk.Options.OptionException`. The pin lets it leave the handler.
    Option { message: String },
}

/// Parse one `load iar` line.
pub fn parse_load_iar(args: &[&str]) -> LoadIarParse {
    let mut merge = false;
    let mut positionals: Vec<String> = Vec::new();
    let mut options_open = true;
    for argument in args {
        // NDesk tests `argument == "--"` on every argument and drops it, so
        // every `--` ends option parsing for what follows.
        if *argument == "--" {
            options_open = false;
            continue;
        }
        if !options_open {
            positionals.push((*argument).to_owned());
            continue;
        }
        let Some(parts) = option_parts(argument) else {
            positionals.push((*argument).to_owned());
            continue;
        };
        if parts.name == "m" || parts.name == "merge" {
            // A flag ignores any inline value: the delegate sets the key for
            // every non-null value it receives.
            merge = true;
            continue;
        }
        if let Some(stem) = parts.name.strip_suffix('-')
            && (stem == "m" || stem == "merge")
        {
            merge = false;
            continue;
        }
        if let Some(stem) = parts.name.strip_suffix('+')
            && (stem == "m" || stem == "merge")
        {
            merge = true;
            continue;
        }
        if parts.flag == "-" {
            match bundle(&parts.name, &mut merge) {
                Ok(true) => continue,
                Ok(false) => {}
                Err(message) => return LoadIarParse::Option { message },
            }
        }
        positionals.push((*argument).to_owned());
    }
    if positionals.len() < 6 {
        return LoadIarParse::Usage;
    }
    LoadIarParse::Ready(LoadIarCommand {
        first: positionals[2].clone(),
        last: positionals[3].clone(),
        inv_path: positionals[4].clone(),
        password: positionals[5].clone(),
        load_path: if positionals.len() > 6 {
            positionals[6].clone()
        } else {
            DEFAULT_LOAD_PATH.to_owned()
        },
        merge,
    })
}

struct Parts {
    flag: &'static str,
    name: String,
}

fn option_parts(argument: &str) -> Option<Parts> {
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
    let name = rest.split(['=', ':']).next().unwrap_or(rest);
    if name.is_empty() {
        return None;
    }
    Some(Parts {
        flag,
        name: name.to_owned(),
    })
}

/// `Ok(false)` means the token is not a bundle. The first unregistered
/// character after a registered short flag is the bundle error.
fn bundle(body: &str, merge: &mut bool) -> Result<bool, String> {
    let Some(first) = body.chars().next() else {
        return Ok(false);
    };
    if first != 'm' {
        return Ok(false);
    }
    let mut rest = body;
    let mut index = 0usize;
    while let Some(ch) = rest.chars().next() {
        if ch == 'm' {
            *merge = true;
        } else {
            if index == 0 {
                return Ok(false);
            }
            return Err(format!("Cannot bundle unregistered option '-{ch}'."));
        }
        rest = &rest[ch.len_utf8()..];
        index += 1;
    }
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(args: &[&str]) -> LoadIarParse {
        parse_load_iar(args)
    }

    #[test]
    fn a_full_line_reads_every_position() {
        let line = ["load", "iar", "First", "Last", "inv/path", "pw", "file.iar"];
        match parse(&line) {
            LoadIarParse::Ready(command) => {
                assert_eq!(command.first, "First");
                assert_eq!(command.last, "Last");
                assert_eq!(command.inv_path, "inv/path");
                assert_eq!(command.password, "pw");
                assert_eq!(command.load_path, "file.iar");
                assert!(!command.merge);
            }
            other => panic!("expected ready, got {other:?}"),
        }
    }

    #[test]
    fn a_short_line_is_usage_and_the_default_path_applies() {
        let line = ["load", "iar", "First", "Last", "inv", "pw"];
        assert_eq!(
            parse(&line),
            LoadIarParse::Ready(LoadIarCommand {
                first: "First".to_owned(),
                last: "Last".to_owned(),
                inv_path: "inv".to_owned(),
                password: "pw".to_owned(),
                load_path: "user-inventory.iar".to_owned(),
                merge: false,
            })
        );
        let short = ["load", "iar", "First", "Last", "inv"];
        assert_eq!(parse(&short), LoadIarParse::Usage);
        assert_eq!(parse(&[]), LoadIarParse::Usage);
    }

    #[test]
    fn the_merge_flag_takes_its_registered_forms() {
        // Every form the runtime probe of the pin's `OptionSet` answered with
        // a set flag, each on a full line so the parse reaches Ready.
        for flag in [
            ["load", "iar", "-m", "First", "Last", "inv", "pw"],
            ["load", "iar", "--merge", "First", "Last", "inv", "pw"],
            ["load", "iar", "/merge", "First", "Last", "inv", "pw"],
            ["load", "iar", "-merge", "First", "Last", "inv", "pw"],
            ["load", "iar", "--merge=1", "First", "Last", "inv", "pw"],
            ["load", "iar", "--merge=", "First", "Last", "inv", "pw"],
            ["load", "iar", "-m=1", "First", "Last", "inv", "pw"],
            ["load", "iar", "--merge+", "First", "Last", "inv", "pw"],
            ["load", "iar", "-m+", "First", "Last", "inv", "pw"],
            ["load", "iar", "-mm", "First", "Last", "inv", "pw"],
        ] {
            match parse(&flag) {
                LoadIarParse::Ready(command) => assert!(command.merge, "{flag:?}"),
                other => panic!("expected ready for {flag:?}, got {other:?}"),
            }
        }
    }

    #[test]
    fn a_trailing_dash_clears_the_merge_flag() {
        match parse(&[
            "load", "iar", "--merge", "--merge-", "First", "Last", "inv", "pw",
        ]) {
            LoadIarParse::Ready(command) => assert!(!command.merge),
            other => panic!("{other:?}"),
        }
        match parse(&["load", "iar", "-m", "-m-", "First", "Last", "inv", "pw"]) {
            LoadIarParse::Ready(command) => assert!(!command.merge),
            other => panic!("{other:?}"),
        }
        // The probe: a bundle whose second character is unregistered is the
        // option exception, whatever comes after it.
        match parse(&["load", "iar", "-m-1", "First", "Last", "inv", "pw"]) {
            LoadIarParse::Option { message } => {
                assert_eq!(message, "Cannot bundle unregistered option '--'.");
            }
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn an_unregistered_bundle_character_is_the_option_exception() {
        match parse(&["load", "iar", "-mq"]) {
            LoadIarParse::Option { message } => {
                assert_eq!(message, "Cannot bundle unregistered option '-q'.");
            }
            other => panic!("{other:?}"),
        }
        match parse(&["load", "iar", "-m1"]) {
            LoadIarParse::Option { message } => {
                assert_eq!(message, "Cannot bundle unregistered option '-1'.");
            }
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn unknown_options_stay_positional() {
        // `-qm` starts with an unregistered character: not a bundle, so the
        // whole token is positional. `--Merge` is a different option name.
        let line = ["load", "iar", "-qm", "First", "Last", "inv", "pw"];
        match parse(&line) {
            LoadIarParse::Ready(command) => {
                assert!(!command.merge);
                assert_eq!(command.first, "-qm");
            }
            other => panic!("{other:?}"),
        }
        let line = ["load", "iar", "--Merge", "First", "Last", "inv", "pw"];
        match parse(&line) {
            LoadIarParse::Ready(command) => {
                assert!(!command.merge);
                assert_eq!(command.first, "--Merge");
            }
            other => panic!("{other:?}"),
        }
        // A long-form unknown name after `--` is positional too, and `--`
        // itself never is.
        let line = ["load", "iar", "--", "--merge", "First", "Last", "inv", "pw"];
        match parse(&line) {
            LoadIarParse::Ready(command) => {
                assert!(!command.merge);
                assert_eq!(command.first, "--merge");
            }
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn a_bare_dash_and_an_empty_option_are_positional() {
        let line = ["load", "iar", "-", "First", "Last", "inv", "pw"];
        match parse(&line) {
            LoadIarParse::Ready(command) => {
                assert_eq!(command.first, "-");
            }
            other => panic!("{other:?}"),
        }
    }
}
