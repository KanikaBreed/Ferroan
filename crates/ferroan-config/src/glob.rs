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
// Copyright (c) .NET Foundation and Contributors
//
// Licensed to the .NET Foundation under one or more agreements.
// The .NET Foundation licenses this file to you under the MIT license.
//
// Ported to Rust for Ferroan from
//   Source/OpenSim.Framework/Util.cs (Util.Glob)
//   KanikaBreed/OpenSim-Tranquillity @ 41f18f983bb2bfc82e033fed410d361ba57d5aa4
//   (the same method at OpenSim-NGC/OpenSim-Tranquillity @ 7dbaf74dd6d4c520d31875b7e37a31fade29323a)
// and from
//   src/libraries/System.Private.CoreLib/src/System/IO/Enumeration/FileSystemName.cs
//   src/libraries/System.Private.CoreLib/src/System/IO/Enumeration/FileSystemEnumerableFactory.cs
//   src/libraries/System.Private.CoreLib/src/System/Globalization/OrdinalCasing.Icu.cs
//   (CompareStringIgnoreCase)
//   src/libraries/System.Private.CoreLib/src/System/String.Manipulation.cs
//   (Split with RemoveEmptyEntries)
//   dotnet/runtime v10.0.14
// Ferroan changes: Copyright (c) 2026 Ferroan contributors,
// SPDX-License-Identifier: GPL-3.0-or-later

//! `OpenSim.Framework.Util.Glob` (Tranquillity Pin9 `41f18f983b`
//! `Source/OpenSim.Framework/Util.cs:2733`, unchanged at Pin10 `7dbaf74d`),
//! with the .NET 10.0.14 `Directory.GetDirectories` / `GetFiles` steps it
//! relies on.
//!
//! The walk starts at the filesystem root. On Windows a pattern with a `:`
//! starts at that volume's root, split as `Split(':', 2, RemoveEmptyEntries)`
//! does; Ferroan's own `\\?\UNC\server\share\` form starts at that share.
//! Components are split on `/`, and on Windows also on `\`. On Unix a `\` is
//! part of the component and matches a literal backslash. Each component is a
//! pattern for one directory level, normalized as
//! `FileSystemEnumerableFactory.NormalizeInputs` does: `*`, `.` and `*.*` are
//! `*`; on Unix `EscapeExpression` keeps `\`, `"`, `<` and `>` literal; then
//! `FileSystemName.TranslateWin32Expression`. A NUL in a component, or on
//! Windows a component such as `c:x`, is the `ArgumentException` .NET throws,
//! returned when a directory is listed with it.
//!
//! [`match_expression`] is `FileSystemName.MatchPattern` with the DOS
//! wildcards, on UTF-16 units: `?` consumes one unit, so a letter outside the
//! BMP takes two. Case is ignored where .NET ignores it, on Windows and macOS
//! (`PathInternal.IsCaseSensitive`): one unit at a time with
//! `char.ToUpperInvariant`, except a leading `*` with a literal tail, which is
//! `EndsWith` with ordinal ignore-case and folds surrogate pairs. A Unix name
//! is decoded from UTF-8 with U+FFFD for invalid bytes, as .NET decodes it,
//! and that decoded text is the path returned and the directory listed at
//! the next level: a directory whose name had invalid bytes is looked up
//! under its U+FFFD form, which .NET reports as `DirectoryNotFoundException`
//! and Ferroan as [`ConfigError::Io`]. A directory is an entry .NET reports
//! as one: on Unix the entry or the target of its symbolic link (followed
//! through the decoded path), on Windows the entry's directory attribute.
//! Every other entry, including a broken link, is a file.
//!
//! The match takes time proportional to the expression length times the name
//! length. A pattern longer than [`MAX_GLOB_PATTERN`] is refused before any
//! directory is read (`config.glob-pattern`). The files kept, and the
//! directories kept at one level, stop at [`MAX_MATCHES`] before the path is
//! stored (`config.glob-matches`). The returned paths are sorted, so two
//! includes that set the same key do not depend on directory enumeration
//! order; `Util.Glob` returns them in that order.

use std::ffi::{OsStr, OsString};
use std::fs::DirEntry;
use std::path::{Path, PathBuf};

use crate::error::ConfigError;
use crate::win32_case::{ordinal_upper, upper_invariant, upper_scalar};

const MAX_MATCHES: usize = 10_000;

/// Bytes in the whole pattern string passed to [`glob`].
pub(crate) const MAX_GLOB_PATTERN: usize = 4_096;

/// How `Directory.GetFiles` treats a pattern on one kind of host.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Rules {
    /// `Path.DirectorySeparatorChar` is `\`: drive split, `\` separates
    /// components, no `EscapeExpression`, rooted-component check.
    windows: bool,
    /// `!PathInternal.IsCaseSensitive`: Windows, macOS, iOS and tvOS.
    ignore_case: bool,
}

impl Rules {
    const HOST: Self = Self {
        windows: cfg!(windows),
        ignore_case: cfg!(any(
            windows,
            target_os = "macos",
            target_os = "ios",
            target_os = "tvos"
        )),
    };
}

pub(crate) fn glob(pattern: &str) -> Result<Vec<PathBuf>, ConfigError> {
    if pattern.len() > MAX_GLOB_PATTERN {
        ferroan_diag::refuse(
            ferroan_diag::CONFIG_GLOB_PATTERN,
            ferroan_diag::Kind::Hard,
            MAX_GLOB_PATTERN as u64,
            pattern.len() as u64,
            "config.glob",
        );
        return Err(ConfigError::Limit {
            what: "glob pattern",
        });
    }
    glob_with(Rules::HOST, pattern, MAX_MATCHES)
}

fn glob_with(rules: Rules, pattern: &str, limit: usize) -> Result<Vec<PathBuf>, ConfigError> {
    let (root, rest) = split_root(rules, pattern);
    let components: Vec<&str> = if rules.windows {
        rest.split(['/', '\\'])
            .filter(|part| !part.is_empty())
            .collect()
    } else {
        rest.split('/').filter(|part| !part.is_empty()).collect()
    };
    walk(rules, &root, &components, limit)
}

/// `Util.Glob`'s loop. Every directory kept at one level is listed with the
/// next component; the last component lists files.
fn walk(
    rules: Rules,
    root: &str,
    components: &[&str],
    limit: usize,
) -> Result<Vec<PathBuf>, ConfigError> {
    let mut directories = vec![PathBuf::from(root)];
    let mut found = Vec::new();
    for (index, component) in components.iter().enumerate() {
        if directories.is_empty() {
            break;
        }
        let expression = normalize_expression(rules, component)?;
        let want_dirs = index + 1 < components.len();
        let mut next = Vec::new();
        for directory in &directories {
            let kept = if want_dirs { &mut next } else { &mut found };
            list_matching(rules, directory, &expression, want_dirs, limit, kept)?;
        }
        directories = next;
    }
    found.sort();
    Ok(found)
}

/// The start of the walk and the rest of the pattern.
fn split_root(rules: Rules, pattern: &str) -> (String, &str) {
    if !rules.windows {
        return ("/".to_owned(), pattern);
    }
    // `canonicalize` on Windows returns `\\?\UNC\server\share\...` for a
    // share. `Util.Glob` never sees that form; start at the share.
    if let Some(found) = strip_verbatim_unc(pattern) {
        return found;
    }
    match split_volume(pattern) {
        Some((volume, rest)) => (format!("{volume}:\\"), rest),
        None => ("\\".to_owned(), pattern),
    }
}

/// `path.Split(new[] { ':' }, 2, StringSplitOptions.RemoveEmptyEntries)`
/// when it returns two parts: the first non-empty piece before a `:`, and
/// the rest after it and any `:` that directly follow.
fn split_volume(pattern: &str) -> Option<(&str, &str)> {
    let mut colons = pattern
        .match_indices(':')
        .map(|(index, _)| index)
        .peekable();
    let mut start = 0;
    while let Some(colon) = colons.next() {
        if colon > start {
            let mut rest = colon + 1;
            while colons.peek() == Some(&rest) {
                rest += 1;
                colons.next();
            }
            let tail = pattern.get(rest..).unwrap_or("");
            return (!tail.is_empty()).then(|| (&pattern[start..colon], tail));
        }
        start = colon + 1;
    }
    None
}

/// Splits `\\?\UNC\server\share\rest` into the share root and the rest.
fn strip_verbatim_unc(pattern: &str) -> Option<(String, &str)> {
    let unc = pattern.strip_prefix(r"\\?\UNC\")?;
    let mut pieces = unc.split(['/', '\\']);
    let server = pieces.next().filter(|part| !part.is_empty())?;
    let share = pieces.next().filter(|part| !part.is_empty())?;
    let prefix_len = r"\\?\UNC\".len() + server.len() + 1 + share.len();
    let root = format!(r"\\?\UNC\{server}\{share}\");
    Some((root, pattern.get(prefix_len..).unwrap_or("")))
}

/// `FileSystemEnumerableFactory.NormalizeInputs` for `MatchType.Win32`, on
/// one component (it never holds a separator, so `GetDirectoryName` is
/// empty).
fn normalize_expression(rules: Rules, component: &str) -> Result<Vec<u16>, ConfigError> {
    let units: Vec<u16> = component.encode_utf16().collect();
    normalize_units(rules, &units).ok_or_else(|| ConfigError::IncludePath {
        value: component.to_owned(),
    })
}

/// `None` is the `ArgumentException` .NET throws: a NUL, or on Windows a
/// rooted component (`Path.IsPathRooted`, a drive letter and `:`).
fn normalize_units(rules: Rules, component: &[u16]) -> Option<Vec<u16>> {
    if component.contains(&0) {
        return None;
    }
    if rules.windows
        && component.len() >= 2
        && component[1] == u16::from(b':')
        && u8::try_from(component[0]).is_ok_and(|byte| byte.is_ascii_alphabetic())
    {
        return None;
    }
    let star = [STAR];
    if component.is_empty()
        || component == star
        || component == [DOT]
        || component == [STAR, DOT, STAR]
    {
        return Some(star.to_vec());
    }
    if rules.windows {
        Some(translate_win32(component))
    } else {
        Some(translate_win32(&escape_expression(component)))
    }
}

/// `FileSystemName.EscapeExpression`: `\`, `"`, `<` and `>` get a `\`.
fn escape_expression(component: &[u16]) -> Vec<u16> {
    let mut out = Vec::with_capacity(component.len().saturating_add(8));
    for unit in component {
        if matches!(*unit, ESCAPE | DOS_DOT | DOS_STAR | DOS_QM) {
            out.push(ESCAPE);
        }
        out.push(*unit);
    }
    out
}

/// `FileSystemName.TranslateWin32Expression`. `?` becomes DOS question mark,
/// a `.` before `?` or `*` becomes DOS dot, and a final `*.` becomes DOS star.
fn translate_win32(expression: &[u16]) -> Vec<u16> {
    if expression.is_empty() || expression == [STAR] || expression == [STAR, DOT, STAR] {
        return vec![STAR];
    }
    let mut out: Vec<u16> = Vec::with_capacity(expression.len());
    for (index, unit) in expression.iter().copied().enumerate() {
        match unit {
            DOT => {
                let last = index + 1 == expression.len();
                if index >= 1 && last && expression[index - 1] == STAR {
                    if let Some(previous) = out.last_mut() {
                        *previous = DOS_STAR;
                    }
                } else if !last && matches!(expression[index + 1], QUESTION | STAR) {
                    out.push(DOS_DOT);
                } else {
                    out.push(DOT);
                }
            }
            QUESTION => out.push(DOS_QM),
            other => out.push(other),
        }
    }
    out
}

fn list_matching(
    rules: Rules,
    directory: &Path,
    expression: &[u16],
    want_dirs: bool,
    limit: usize,
    kept: &mut Vec<PathBuf>,
) -> Result<(), ConfigError> {
    let entries = std::fs::read_dir(directory).map_err(|error| ConfigError::Io {
        path: directory.display().to_string(),
        message: error.to_string(),
    })?;
    for entry in entries {
        let entry = entry.map_err(|error| ConfigError::Io {
            path: directory.display().to_string(),
            message: error.to_string(),
        })?;
        let name = entry_name(&entry);
        if !match_expression(expression, &name_units(&name), rules.ignore_case) {
            continue;
        }
        // .NET builds the entry's path from the decoded name, returns it, and
        // lists that path at the next level. Keep the same text here, so a
        // Unix directory with invalid UTF-8 in its name is looked up under
        // its U+FFFD form and is not found.
        let path = directory.join(&name);
        if is_directory(&entry, &path) != want_dirs {
            continue;
        }
        // The cap is the number of paths this list will keep. Check it before
        // the push so a wide directory never sits in memory past the budget.
        if kept.len() >= limit {
            let observed = u64::try_from(kept.len().saturating_add(1)).unwrap_or(u64::MAX);
            let configured = u64::try_from(limit).unwrap_or(u64::MAX);
            ferroan_diag::refuse(
                ferroan_diag::CONFIG_GLOB_MATCHES,
                ferroan_diag::Kind::Hard,
                configured,
                observed,
                "config.glob",
            );
            return Err(ConfigError::Limit {
                what: "glob matches",
            });
        }
        kept.push(path);
    }
    Ok(())
}

/// The entry's name as .NET holds it. On Windows that is the UTF-16 name
/// itself.
#[cfg(windows)]
fn entry_name(entry: &DirEntry) -> OsString {
    entry.file_name()
}

/// The entry's name as .NET holds it: UTF-8 decoded with U+FFFD for each
/// invalid sequence. `FileSystemEntry.FileName` and `FullPath` are that
/// string, so it is the name matched, returned and listed next.
#[cfg(not(windows))]
fn entry_name(entry: &DirEntry) -> OsString {
    OsString::from(entry.file_name().to_string_lossy().into_owned())
}

/// The name as the UTF-16 string .NET matches.
#[cfg(windows)]
fn name_units(name: &OsStr) -> Vec<u16> {
    use std::os::windows::ffi::OsStrExt;
    name.encode_wide().collect()
}

/// The name as the UTF-16 string .NET matches. [`entry_name`] has already
/// replaced invalid UTF-8.
#[cfg(not(windows))]
fn name_units(name: &OsStr) -> Vec<u16> {
    name.to_string_lossy().encode_utf16().collect()
}

/// `FileSystemEntry.IsDirectory` on Windows: `FILE_ATTRIBUTE_DIRECTORY` of
/// the entry itself, so a directory link or junction counts even when its
/// target is gone. The decoded path is not needed: Windows names are kept
/// as UTF-16.
#[cfg(windows)]
fn is_directory(entry: &DirEntry, _path: &Path) -> bool {
    use std::os::windows::fs::MetadataExt;
    const FILE_ATTRIBUTE_DIRECTORY: u32 = 0x10;
    entry
        .metadata()
        .is_ok_and(|metadata| metadata.file_attributes() & FILE_ATTRIBUTE_DIRECTORY != 0)
}

/// `FileSystemEntry.IsDirectory` on Unix: a directory entry, or a symbolic
/// link whose target is one. .NET follows the link through `FullPath`, the
/// decoded path, so a link whose name had invalid UTF-8 is not found there
/// and is a file. A failed `stat` is not a directory.
#[cfg(not(windows))]
fn is_directory(entry: &DirEntry, path: &Path) -> bool {
    match entry.file_type() {
        Ok(kind) if kind.is_dir() => true,
        Ok(kind) if kind.is_symlink() => {
            std::fs::metadata(path).is_ok_and(|metadata| metadata.is_dir())
        }
        _ => false,
    }
}

const STAR: u16 = b'*' as u16;
const QUESTION: u16 = b'?' as u16;
const DOS_STAR: u16 = b'<' as u16;
const DOS_QM: u16 = b'>' as u16;
const DOS_DOT: u16 = b'"' as u16;
const DOT: u16 = b'.' as u16;
const ESCAPE: u16 = b'\\' as u16;

/// Where `MatchPattern` goes after looking at one expression character.
enum Step {
    /// `MatchZeroOrMore`: stay on this state, or move past it.
    ZeroOrMore,
    /// `MatchZero`: move past it without consuming.
    Zero,
    /// `NextExpressionCharacter`.
    Next,
    /// `ExpressionFinished`.
    Finished,
}

/// `FileSystemName.MatchPattern` with `useExtendedWildcards`. A `*` or DOS
/// star has states `2n` and `2n + 1`; every other character has `2n + 2`.
/// An empty name or expression does not match.
fn match_expression(expression: &[u16], name: &[u16], ignore_case: bool) -> bool {
    if expression.is_empty() || name.is_empty() {
        return false;
    }
    if expression[0] == STAR {
        if expression.len() == 1 {
            return true;
        }
        let end = &expression[1..];
        if !end
            .iter()
            .any(|unit| matches!(*unit, DOS_DOT | DOS_STAR | DOS_QM | STAR | QUESTION))
        {
            if name.len() < end.len() {
                return false;
            }
            let tail = &name[name.len() - end.len()..];
            return if ignore_case {
                equals_ordinal_ignore_case(tail, end)
            } else {
                tail == end
            };
        }
    }
    let max_state = expression.len() * 2;
    let mut prior = vec![0usize; 16];
    let mut current = vec![0usize; 16];
    let mut match_count = 1;
    let mut name_offset = 0;
    let mut name_char = 0u16;
    let mut name_finished = false;
    while !name_finished {
        if name_offset < name.len() {
            name_char = name[name_offset];
            name_offset += 1;
        } else {
            if prior[match_count - 1] == max_state {
                break;
            }
            name_finished = true;
        }
        let mut prior_match = 0;
        let mut current_match = 0;
        let mut prior_match_count = 0;
        while prior_match < match_count {
            let mut expression_offset = prior[prior_match].div_ceil(2);
            prior_match += 1;
            while expression_offset < expression.len() {
                let mut current_state = expression_offset * 2;
                let mut expression_char = expression[expression_offset];
                if current_match + 2 >= current.len() {
                    let size = current.len() * 2;
                    current.resize(size, 0);
                    prior.resize(size, 0);
                }
                let step = if expression_char == STAR {
                    Step::ZeroOrMore
                } else if expression_char == DOS_STAR {
                    // A `.` may be consumed only if it is not the last one.
                    let not_last_period =
                        !name_finished && name_char == DOT && name[name_offset..].contains(&DOT);
                    if name_finished || name_char != DOT || not_last_period {
                        Step::ZeroOrMore
                    } else {
                        Step::Zero
                    }
                } else {
                    current_state += 2;
                    if expression_char == DOS_QM {
                        if name_finished || name_char == DOT {
                            Step::Next
                        } else {
                            current[current_match] = current_state;
                            current_match += 1;
                            Step::Finished
                        }
                    } else if expression_char == DOS_DOT {
                        if name_finished {
                            Step::Next
                        } else {
                            if name_char == DOT {
                                current[current_match] = current_state;
                                current_match += 1;
                            }
                            Step::Finished
                        }
                    } else {
                        let mut escaped_at_end = false;
                        if expression_char == ESCAPE {
                            expression_offset += 1;
                            if expression_offset == expression.len() {
                                current[current_match] = max_state;
                                current_match += 1;
                                escaped_at_end = true;
                            } else {
                                current_state = expression_offset * 2 + 2;
                                expression_char = expression[expression_offset];
                            }
                        }
                        if !escaped_at_end
                            && !name_finished
                            && (expression_char == QUESTION
                                || units_equal(expression_char, name_char, ignore_case))
                        {
                            current[current_match] = current_state;
                            current_match += 1;
                        }
                        Step::Finished
                    }
                };
                match step {
                    Step::ZeroOrMore => {
                        current[current_match] = current_state;
                        current[current_match + 1] = current_state + 1;
                        current_match += 2;
                    }
                    Step::Zero => {
                        current[current_match] = current_state + 1;
                        current_match += 1;
                    }
                    Step::Next => {}
                    Step::Finished => break,
                }
                expression_offset += 1;
                if expression_offset == expression.len() {
                    current[current_match] = max_state;
                    current_match += 1;
                }
            }
            // Skip prior states the states just added already cover, so the
            // list stays increasing and without duplicates.
            if prior_match < match_count && prior_match_count < current_match {
                while prior_match_count < current_match {
                    let previous_length = prior.len();
                    while prior_match < previous_length
                        && prior[prior_match] < current[prior_match_count]
                    {
                        prior_match += 1;
                    }
                    prior_match_count += 1;
                }
            }
        }
        if current_match == 0 {
            return false;
        }
        std::mem::swap(&mut prior, &mut current);
        match_count = current_match;
    }
    prior[match_count - 1] == max_state
}

/// The slow path's comparison: `char.ToUpperInvariant` on each unit.
fn units_equal(expression_unit: u16, name_unit: u16, ignore_case: bool) -> bool {
    if ignore_case {
        upper_invariant(expression_unit) == upper_invariant(name_unit)
    } else {
        expression_unit == name_unit
    }
}

fn is_high_surrogate(unit: u16) -> bool {
    (0xD800..=0xDBFF).contains(&unit)
}

fn is_low_surrogate(unit: u16) -> bool {
    (0xDC00..=0xDFFF).contains(&unit)
}

/// `OrdinalCasing.CompareStringIgnoreCase(...) == 0` on two slices of the
/// same length. A high and low surrogate inside the slice are one scalar,
/// compared through `CharUnicodeInfo.ToUpper`; a pair on one side only is
/// unequal; any other unit goes through `OrdinalCasing.ToUpper`.
fn equals_ordinal_ignore_case(left: &[u16], right: &[u16]) -> bool {
    if left.len() != right.len() {
        return false;
    }
    let length = left.len();
    let pair_at = |units: &[u16], index: usize| {
        is_high_surrogate(units[index]) && index + 1 < length && is_low_surrogate(units[index + 1])
    };
    let mut index = 0;
    while index < length {
        let (a, b) = (left[index], right[index]);
        match (pair_at(left, index), pair_at(right, index)) {
            (false, false) => {
                if a != b && ordinal_upper(a) != ordinal_upper(b) {
                    return false;
                }
                index += 1;
            }
            (true, true) => {
                let (low_a, low_b) = (left[index + 1], right[index + 1]);
                if (a, low_a) != (b, low_b)
                    && upper_scalar(scalar(a, low_a)) != upper_scalar(scalar(b, low_b))
                {
                    return false;
                }
                index += 2;
            }
            _ => return false,
        }
    }
    true
}

fn scalar(high: u16, low: u16) -> u32 {
    0x1_0000 + ((u32::from(high) - 0xD800) << 10) + (u32::from(low) - 0xDC00)
}

#[cfg(test)]
mod tests {
    use super::*;

    const LINUX: Rules = Rules {
        windows: false,
        ignore_case: false,
    };
    const MACOS: Rules = Rules {
        windows: false,
        ignore_case: true,
    };
    const WINDOWS: Rules = Rules {
        windows: true,
        ignore_case: true,
    };

    fn rules_named(name: &str) -> Rules {
        match name {
            "linux" => LINUX,
            "macos" => MACOS,
            "windows" => WINDOWS,
            other => panic!("unknown rule {other}"),
        }
    }

    fn hit(rules: Rules, pattern: &[u16], name: &[u16]) -> bool {
        normalize_units(rules, pattern)
            .is_some_and(|expression| match_expression(&expression, name, rules.ignore_case))
    }

    fn hit_str(rules: Rules, pattern: &str, name: &str) -> bool {
        let pattern: Vec<u16> = pattern.encode_utf16().collect();
        let name: Vec<u16> = name.encode_utf16().collect();
        hit(rules, &pattern, &name)
    }

    fn fixture(name: &str) -> String {
        let path = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../fixtures/config/glob")
            .join(name);
        std::fs::read_to_string(&path).unwrap_or_else(|error| panic!("{}: {error}", path.display()))
    }

    /// Inverse of the oracle's `Encode`: `\\`, and `\u{XXXX}` for a lone
    /// surrogate or a control unit.
    fn decode(text: &str) -> Vec<u16> {
        let mut out = Vec::new();
        let mut chars = text.chars();
        while let Some(ch) = chars.next() {
            if ch != '\\' {
                let mut buffer = [0u16; 2];
                out.extend_from_slice(ch.encode_utf16(&mut buffer));
                continue;
            }
            match chars.next() {
                Some('\\') => out.push(ESCAPE),
                Some('u') => {
                    let hex: String = chars.by_ref().skip(1).take_while(|ch| *ch != '}').collect();
                    out.push(u16::from_str_radix(&hex, 16).expect("hex unit"));
                }
                other => panic!("bad escape {other:?} in {text}"),
            }
        }
        out
    }

    #[cfg(target_os = "linux")]
    fn to_text(units: &[u16]) -> String {
        String::from_utf16(units).expect("valid UTF-16")
    }

    fn expand(alphabet: &[Vec<u16>], max_len: usize) -> Vec<Vec<u16>> {
        let mut all = vec![Vec::new()];
        let mut frontier = vec![Vec::new()];
        for _ in 0..max_len {
            let mut next = Vec::new();
            for item in &frontier {
                for unit in alphabet {
                    let mut grown = item.clone();
                    grown.extend_from_slice(unit);
                    next.push(grown);
                }
            }
            all.extend(next.iter().cloned());
            frontier = next;
        }
        all
    }

    /// FNV-1a 64 of one `0` or `1` per pair, patterns outer, as the oracle.
    fn digest(rules: Rules, patterns: &[Vec<u16>], names: &[Vec<u16>]) -> (usize, usize, String) {
        let mut hash = 14_695_981_039_346_656_037_u64;
        let mut hits = 0;
        for pattern in patterns {
            let expression = normalize_units(rules, pattern);
            for name in names {
                let matched = expression.as_deref().is_some_and(|expression| {
                    match_expression(expression, name, rules.ignore_case)
                });
                hits += usize::from(matched);
                hash ^= u64::from(if matched { b'1' } else { b'0' });
                hash = hash.wrapping_mul(1_099_511_628_211);
            }
        }
        (patterns.len() * names.len(), hits, format!("{hash:016x}"))
    }

    fn alphabet(line: &str, label: &str) -> (usize, Vec<Vec<u16>>) {
        let rest = line.strip_prefix(label).expect(label).trim_start();
        let mut fields = rest.split('\t');
        let length = fields.next().expect("length").parse().expect("length");
        (length, fields.map(decode).collect())
    }

    /// Every pattern up to three of `a A . * ? < " \ ſ 𐐨` against every name
    /// up to three of `a A . S ſ 𐐀 𐐨` and a lone high surrogate, under the
    /// Linux, macOS and Windows rules: .NET 10.0.14 `NormalizeInputs` (or its
    /// Windows branch) and `MatchesWin32Expression`, hashed by the oracle.
    #[test]
    fn matrix_matches_dotnet_for_every_host_rule() {
        let text = fixture("matrix.txt");
        let mut lines = text.lines();
        let (pattern_len, pattern_alphabet) = alphabet(lines.next().expect("patterns"), "patterns");
        let (name_len, name_alphabet) = alphabet(lines.next().expect("names"), "names");
        let patterns = expand(&pattern_alphabet, pattern_len);
        let names = expand(&name_alphabet, name_len);
        let mut checked = 0;
        for line in lines {
            let fields: Vec<&str> = line.split(' ').collect();
            let rules = rules_named(fields[0]);
            let expected = (
                fields[1].parse().expect("rows"),
                fields[2].parse().expect("hits"),
                fields[3].to_string(),
            );
            assert_eq!(digest(rules, &patterns, &names), expected, "{}", fields[0]);
            checked += 1;
        }
        assert_eq!(checked, 3);
    }

    /// Real include names and patterns, hashed, and the literal pairs the
    /// reviews raised (`🦊`, `x<z`, `Étage`, Deseret `𐐀`/`𐐨`, `ſ`, `ı`).
    #[test]
    fn curated_names_match_dotnet_for_every_host_rule() {
        let text = fixture("names.txt");
        let mut names = Vec::new();
        let mut patterns = Vec::new();
        let (mut digests, mut cases) = (0, 0);
        for line in text.lines() {
            let fields: Vec<&str> = line.split('\t').collect();
            match fields[0] {
                "names" => names = fields[1..].iter().map(|item| decode(item)).collect(),
                "patterns" => patterns = fields[1..].iter().map(|item| decode(item)).collect(),
                "digest" => {
                    let expected = (
                        fields[2].parse().expect("rows"),
                        fields[3].parse().expect("hits"),
                        fields[4].to_string(),
                    );
                    let rules = rules_named(fields[1]);
                    assert_eq!(digest(rules, &patterns, &names), expected, "{}", fields[1]);
                    digests += 1;
                }
                "case" => {
                    let rules = rules_named(fields[1]);
                    let (pattern, name) = (decode(fields[2]), decode(fields[3]));
                    assert_eq!(
                        hit(rules, &pattern, &name),
                        fields[4] == "1",
                        "{} {} {}",
                        fields[1],
                        fields[2],
                        fields[3]
                    );
                    cases += 1;
                }
                other => panic!("unknown row {other}"),
            }
        }
        assert_eq!(digests, 3);
        assert!(cases >= 90, "{cases}");
    }

    /// The reviews' cases, spelled out. Each is also a row in `names.txt`.
    #[test]
    fn review_cases() {
        assert!(hit_str(LINUX, "*.*", "noext"));
        assert!(hit_str(LINUX, "??.ini", "a.ini"));
        assert!(!hit_str(LINUX, "?.ini", "🦊.ini"));
        assert!(hit_str(LINUX, "??.ini", "🦊.ini"));
        assert!(!hit_str(LINUX, "x<z.ini", "xyz.ini"));
        assert!(hit_str(WINDOWS, "x<z.ini", "xyz.ini"));
        assert!(!hit_str(LINUX, "*.ini", "One.INI"));
        assert!(hit_str(MACOS, "*.ini", "One.INI"));
        assert!(hit_str(WINDOWS, "é*.ini", "Étage.ini"));
        // The leading-star tail folds the Deseret pair; the unit-by-unit
        // path does not.
        assert!(hit_str(WINDOWS, "*𐐨.ini", "abc𐐀.ini"));
        assert!(hit_str(MACOS, "*𐐨.ini", "abc𐐀.ini"));
        assert!(!hit_str(WINDOWS, "abc𐐨.ini", "abc𐐀.ini"));
        assert!(!hit_str(WINDOWS, "*ſ.ini", "s.ini"));
        assert!(hit_str(WINDOWS, "ſ*", "s.ini"));
        assert!(hit_str(LINUX, ".", "noext"));
    }

    /// Pin9 `Util.Glob` on a real tree under Linux rules: a literal `\` in a
    /// name, `.` as `*`, links to a directory and to a file, a broken link
    /// (a file to .NET), `x<y` as a directory name, and the shipped
    /// `addon-modules/*/config/*.ini` form.
    #[cfg(target_os = "linux")]
    #[test]
    fn walk_matches_util_glob_on_linux() {
        let dir = RemoveOnDrop(scratch_dir("walk"));
        let root = dir.0.to_str().expect("utf8 temp path").to_owned();
        let text = fixture("walk.txt");
        let mut walks = 0;
        for line in text.lines() {
            let fields: Vec<String> = line
                .split('\t')
                .map(|item| to_text(&decode(item)))
                .collect();
            let path = || dir.0.join(&fields[2]);
            match (fields[0].as_str(), fields[1].as_str()) {
                ("tree", "d") => std::fs::create_dir_all(path()).expect("dir"),
                ("tree", "f") => std::fs::write(path(), b"[Startup]\n").expect("file"),
                ("tree", "l") => std::os::unix::fs::symlink(&fields[3], path()).expect("link"),
                ("walk", _) => {
                    let pattern = format!("{root}/{}", fields[1]);
                    let mut got: Vec<Vec<u16>> = glob_with(LINUX, &pattern, MAX_MATCHES)
                        .expect("glob")
                        .iter()
                        .map(|path| {
                            let text = path.to_str().expect("utf8 path");
                            let relative = text.strip_prefix(&format!("{root}/")).expect("in tree");
                            relative.encode_utf16().collect()
                        })
                        .collect();
                    got.sort();
                    let want: Vec<Vec<u16>> = fields[2..]
                        .iter()
                        .map(|item| item.encode_utf16().collect())
                        .collect();
                    assert_eq!(got, want, "{}", fields[1]);
                    walks += 1;
                }
                other => panic!("unknown row {other:?}"),
            }
        }
        assert!(walks >= 30, "{walks}");
    }

    /// Pin9 `Util.Glob` over names with invalid UTF-8 (`raw-names.txt`).
    /// .NET decodes a Unix name with U+FFFD for each invalid sequence,
    /// matches and returns that text, and lists the decoded directory path at
    /// the next level. So `bad\xff.ini` is `bad\u{FFFD}.ini`, an empty
    /// `empty\xff` directory is `DirectoryNotFoundException` (here
    /// `ConfigError::Io`), `twin\xff` is read as the real `twin\u{FFFD}`, and
    /// a link named `link\xff` is a file.
    #[cfg(target_os = "linux")]
    #[test]
    fn raw_names_match_util_glob_on_linux() {
        use std::os::unix::ffi::OsStrExt;
        let dir = RemoveOnDrop(scratch_dir("raw"));
        let root = dir.0.to_str().expect("utf8 temp path").to_owned();
        let text = fixture("raw-names.txt");
        let mut walks = 0;
        let mut errors = 0;
        for line in text.lines() {
            let fields: Vec<&str> = line.split('\t').collect();
            let raw = |spec: &str| dir.0.join(OsStr::from_bytes(&raw_bytes(spec)));
            match (fields[0], fields[1]) {
                ("tree", "d") => std::fs::create_dir(raw(fields[2])).expect("dir"),
                ("tree", "f") => std::fs::write(raw(fields[2]), b"").expect("file"),
                ("tree", "l") => {
                    std::os::unix::fs::symlink(fields[3], raw(fields[2])).expect("link")
                }
                ("walk", _) => {
                    let pattern = format!("{root}/{}", to_text(&decode(fields[1])));
                    let result = glob_with(LINUX, &pattern, MAX_MATCHES);
                    if let Some(exception) = fields.get(2).and_then(|item| item.strip_prefix('!')) {
                        assert_eq!(exception, "DirectoryNotFoundException");
                        let error = result.expect_err(fields[1]);
                        assert_eq!(error.code(), "io", "{}", fields[1]);
                        errors += 1;
                    } else {
                        let mut got: Vec<String> = result
                            .expect("glob")
                            .iter()
                            .map(|path| {
                                let text = path.to_str().expect("decoded path");
                                text.strip_prefix(&format!("{root}/"))
                                    .expect("in tree")
                                    .to_owned()
                            })
                            .collect();
                        got.sort();
                        let want: Vec<String> = fields[2..]
                            .iter()
                            .map(|item| to_text(&decode(item)))
                            .collect();
                        assert_eq!(got, want, "{}", fields[1]);
                    }
                    walks += 1;
                }
                other => panic!("unknown row {other:?}"),
            }
        }
        assert!(walks >= 10 && errors >= 1, "{walks} {errors}");
    }

    /// A `raw-names.txt` path: `\xHH` is one byte, every other character is
    /// UTF-8.
    #[cfg(target_os = "linux")]
    fn raw_bytes(spec: &str) -> Vec<u8> {
        let mut out = Vec::new();
        let mut rest = spec;
        while let Some(index) = rest.find("\\x") {
            out.extend_from_slice(&rest.as_bytes()[..index]);
            let hex = &rest[index + 2..index + 4];
            out.push(u8::from_str_radix(hex, 16).expect("hex byte"));
            rest = &rest[index + 4..];
        }
        out.extend_from_slice(rest.as_bytes());
        out
    }

    #[test]
    fn components_split_by_host() {
        let unix = r"/conf/a\b.ini";
        let (root, rest) = split_root(LINUX, unix);
        assert_eq!((root.as_str(), rest), ("/", unix));
        let (root, rest) = split_root(WINDOWS, r"C:\conf\x.ini");
        assert_eq!((root.as_str(), rest), (r"C:\", r"\conf\x.ini"));
        let (root, rest) = split_root(WINDOWS, r"\\?\C:\conf\x.ini");
        assert_eq!((root.as_str(), rest), (r"\\?\C:\", r"\conf\x.ini"));
        let (root, rest) = split_root(WINDOWS, r"\\?\UNC\server\share\dir\*.ini");
        assert_eq!(
            (root.as_str(), rest),
            (r"\\?\UNC\server\share\", r"\dir\*.ini")
        );
        let (root, rest) = split_root(WINDOWS, r"\conf\x.ini");
        assert_eq!((root.as_str(), rest), (r"\", r"\conf\x.ini"));
    }

    /// `"…".Split(new[] { ':' }, 2, StringSplitOptions.RemoveEmptyEntries)`
    /// on .NET 10.0.14 for each input, where it returned two parts.
    #[test]
    fn volume_split_follows_string_split() {
        assert_eq!(split_volume(r"C:\x"), Some(("C", r"\x")));
        assert_eq!(split_volume(r"C::\x"), Some(("C", r"\x")));
        assert_eq!(split_volume(r"::C:\x"), Some(("C", r"\x")));
        assert_eq!(split_volume(r"C:x:\y"), Some(("C", r"x:\y")));
        assert_eq!(split_volume("C:"), None);
        assert_eq!(split_volume("C::"), None);
        assert_eq!(split_volume(":x"), None);
        assert_eq!(split_volume("x"), None);
    }

    /// `ArgumentException` cases: a NUL anywhere, and on Windows a component
    /// `Path.IsPathRooted` accepts.
    #[test]
    fn invalid_components_are_refused() {
        let nul: Vec<u16> = "a\0b".encode_utf16().collect();
        assert_eq!(normalize_units(LINUX, &nul), None);
        let rooted: Vec<u16> = "c:x".encode_utf16().collect();
        assert_eq!(normalize_units(WINDOWS, &rooted), None);
        assert!(normalize_units(LINUX, &rooted).is_some());
        let dir = RemoveOnDrop(scratch_dir("nul"));
        let root = dir.0.to_str().expect("utf8 temp path");
        let error = walk(Rules::HOST, root, &["a\0b"], MAX_MATCHES).expect_err("nul");
        assert_eq!(error.code(), "include-path");
        // A component past a level with no directory is never listed.
        assert!(
            walk(Rules::HOST, root, &["missing", "a\0b"], MAX_MATCHES)
                .expect("not reached")
                .is_empty()
        );
    }

    #[test]
    fn star_literal_run_matches_in_linear_time() {
        let started = std::time::Instant::now();
        assert!(!hit_str(
            LINUX,
            &format!("{}X", "*a".repeat(15)),
            &"a".repeat(30)
        ));
        // The longest pattern against a long name, both casings.
        let pattern = format!("{}X", "*a".repeat(MAX_GLOB_PATTERN / 2 - 1));
        let name = "a".repeat(255);
        assert!(!hit_str(LINUX, &pattern, &name));
        assert!(!hit_str(WINDOWS, &pattern, &name));
        assert!(started.elapsed() < std::time::Duration::from_secs(5));
        assert!(hit_str(LINUX, &"*a".repeat(15), &"a".repeat(15)));
        assert!(!hit_str(LINUX, &"*a".repeat(15), &"a".repeat(14)));
        // `*` does not match an empty name.
        assert!(!hit_str(LINUX, "*", ""));
        assert!(!hit_str(LINUX, "?", ""));
    }

    #[test]
    fn host_rules() {
        assert_eq!(Rules::HOST.windows, cfg!(windows));
        assert_eq!(
            Rules::HOST.ignore_case,
            cfg!(any(
                windows,
                target_os = "macos",
                target_os = "ios",
                target_os = "tvos"
            ))
        );
    }

    #[test]
    fn file_budget_refuses_before_the_next_path() {
        assert_eq!(MAX_MATCHES, 10_000);
        let dir = RemoveOnDrop(scratch_dir("files"));
        let root = dir.0.to_str().expect("utf8 temp path");
        for index in 0..2 {
            std::fs::write(dir.0.join(format!("{index}.ini")), b"x").expect("write");
        }
        let kept = walk(Rules::HOST, root, &["*.ini"], 2).expect("two files");
        assert_eq!(kept.len(), 2);
        std::fs::write(dir.0.join("extra.ini"), b"x").expect("write");
        let error = walk(Rules::HOST, root, &["*.ini"], 2).expect_err("third file");
        assert_eq!(
            error,
            ConfigError::Limit {
                what: "glob matches"
            }
        );
        assert!(
            ferroan_diag::metrics().contains(
                "ferroan_limit_hits_total{limit=\"config.glob-matches\",action=\"refuse\"}"
            )
        );
    }

    #[test]
    fn directory_budget_refuses_before_the_next_path() {
        let dir = RemoveOnDrop(scratch_dir("dirs"));
        let root = dir.0.to_str().expect("utf8 temp path");
        for index in 0..2 {
            let sub = dir.0.join(format!("d{index}"));
            std::fs::create_dir(&sub).expect("dir");
            std::fs::write(sub.join("a.ini"), b"x").expect("write");
        }
        let kept = walk(Rules::HOST, root, &["*", "a.ini"], 2).expect("two directories");
        assert_eq!(kept.len(), 2);
        let extra = dir.0.join("d-extra");
        std::fs::create_dir(&extra).expect("dir");
        std::fs::write(extra.join("a.ini"), b"x").expect("write");
        let error = walk(Rules::HOST, root, &["*", "a.ini"], 2).expect_err("third directory");
        assert_eq!(
            error,
            ConfigError::Limit {
                what: "glob matches"
            }
        );
    }

    fn scratch_dir(label: &str) -> std::path::PathBuf {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|elapsed| elapsed.as_nanos())
            .unwrap_or(0);
        let path = std::env::temp_dir().join(format!(
            "ferroan-glob-{label}-{}-{nanos}",
            std::process::id()
        ));
        // `create_dir` fails on an existing path, so `RemoveOnDrop` only ever
        // removes a directory this test made.
        std::fs::create_dir(&path).expect("fresh temp dir");
        path
    }

    struct RemoveOnDrop(std::path::PathBuf);

    impl Drop for RemoveOnDrop {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn glob_pattern_over_the_cap_is_refused() {
        let pattern = "a".repeat(MAX_GLOB_PATTERN + 1);
        let error = glob(&pattern).expect_err("limit");
        assert_eq!(
            error,
            ConfigError::Limit {
                what: "glob pattern"
            }
        );
        assert!(
            ferroan_diag::metrics().contains(
                "ferroan_limit_hits_total{limit=\"config.glob-pattern\",action=\"refuse\"}"
            )
        );
    }

    #[test]
    fn glob_pattern_at_the_cap_is_not_the_pattern_limit() {
        let pattern = "a".repeat(MAX_GLOB_PATTERN);
        let error = glob(&pattern).err();
        assert!(!matches!(
            error,
            Some(ConfigError::Limit {
                what: "glob pattern"
            })
        ));
    }

    fn decode_hex(text: &str) -> Vec<u8> {
        let hex: String = text.chars().filter(|item| !item.is_whitespace()).collect();
        assert_eq!(hex.len() % 2, 0);
        (0..hex.len())
            .step_by(2)
            .map(|index| u8::from_str_radix(&hex[index..index + 2], 16).expect("hex"))
            .collect()
    }

    static GLOB_WALK: std::sync::Mutex<()> = std::sync::Mutex::new(());

    macro_rules! glob_finding {
        ($name:ident, $file:literal) => {
            #[test]
            fn $name() {
                let _walk = GLOB_WALK.lock().unwrap_or_else(|error| error.into_inner());
                let bytes = decode_hex(include_str!($file));
                let pattern = String::from_utf8_lossy(&bytes);
                let started = std::time::Instant::now();
                let result = glob(&pattern);
                assert!(
                    started.elapsed() < std::time::Duration::from_secs(5),
                    "{} took {:?}",
                    stringify!($name),
                    started.elapsed()
                );
                match result {
                    Ok(_) | Err(ConfigError::Io { .. }) => {}
                    Err(ConfigError::Limit {
                        what: "glob matches",
                    }) => {}
                    Err(ConfigError::Limit {
                        what: "glob pattern",
                    }) => {
                        assert!(pattern.len() > MAX_GLOB_PATTERN);
                    }
                    Err(ConfigError::IncludePath { .. }) => {
                        // `Directory.GetDirectories` throws on a NUL.
                        assert!(pattern.contains('\0'));
                    }
                    Err(other) => panic!("{other}"),
                }
            }
        };
    }

    glob_finding!(f036_glob_hang, "../tests/findings/F036.hex");
    glob_finding!(f037_glob_hang, "../tests/findings/F037.hex");
    glob_finding!(f039_glob_hang, "../tests/findings/F039.hex");
    glob_finding!(f040_glob_hang, "../tests/findings/F040.hex");
    glob_finding!(f043_glob_hang, "../tests/findings/F043.hex");
    glob_finding!(f045_glob_hang, "../tests/findings/F045.hex");
    glob_finding!(f046_glob_hang, "../tests/findings/F046.hex");
    glob_finding!(f047_glob_hang, "../tests/findings/F047.hex");
    glob_finding!(f048_glob_hang, "../tests/findings/F048.hex");
    glob_finding!(f050_glob_hang, "../tests/findings/F050.hex");
    glob_finding!(f051_glob_hang, "../tests/findings/F051.hex");
    glob_finding!(f053_glob_hang, "../tests/findings/F053.hex");
    glob_finding!(f054_glob_hang, "../tests/findings/F054.hex");
    glob_finding!(f057_glob_hang, "../tests/findings/F057.hex");
    glob_finding!(f065_glob_hang, "../tests/findings/F065.hex");
    glob_finding!(f072_glob_hang, "../tests/findings/F072.hex");
    glob_finding!(f073_glob_hang, "../tests/findings/F073.hex");
    glob_finding!(f074_glob_hang, "../tests/findings/F074.hex");
    glob_finding!(f075_glob_hang, "../tests/findings/F075.hex");
    glob_finding!(f081_glob_hang, "../tests/findings/F081.hex");
    glob_finding!(f089_glob_hang, "../tests/findings/F089.hex");
    glob_finding!(f094_glob_hang, "../tests/findings/F094.hex");
    glob_finding!(f099_glob_hang, "../tests/findings/F099.hex");
    glob_finding!(f100_glob_hang, "../tests/findings/F100.hex");
    glob_finding!(f101_glob_hang, "../tests/findings/F101.hex");
    glob_finding!(f104_glob_hang, "../tests/findings/F104.hex");
    glob_finding!(f106_glob_hang, "../tests/findings/F106.hex");
}
