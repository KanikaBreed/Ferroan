// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! `OpenSim.Framework.Util.Glob` at Tranquillity `713857f`.
//!
//! The walk starts at the filesystem root (or the Windows drive root). Each
//! path component is a `Directory.GetDirectories` / `GetFiles` pattern: `*`
//! and `?` match inside that one component. `/` and `\` both separate
//! components, including on Linux, so a component never contains `\`. The
//! component match is .NET 10.0.14 `FileSystemName`. On Unix the pattern is
//! passed through `EscapeExpression` before `TranslateWin32Expression`, so
//! `<`, `>` and `"` stay literal. `?` then becomes a DOS question mark and
//! consumes one UTF-16 code unit, so `??.ini` matches `a.ini`, `ab.ini` and
//! a name whose first character is outside the BMP. On Windows the comparison
//! uses `char.ToUpperInvariant`, except a leading `*` with a literal tail,
//! which uses ordinal ignore-case. The match takes time proportional to the
//! pattern length times the name length.
//!
//! A pattern longer than [`MAX_GLOB_PATTERN`] is refused before any directory
//! is read (`config.glob-pattern`). Each retained file, and each retained
//! directory at one level, stops at [`MAX_MATCHES`] before the path is stored
//! (`config.glob-matches`). The returned paths are sorted by ordinal byte
//! order so two includes that set the same key do not depend on directory
//! enumeration. The shipped examples never make that matter: every include
//! matches one file or none.

use std::path::{Path, PathBuf};

use crate::error::ConfigError;

const MAX_MATCHES: usize = 10_000;

/// Bytes in the whole pattern string passed to [`glob`].
pub(crate) const MAX_GLOB_PATTERN: usize = 4_096;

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
    let (root, rest) = split_root(pattern);
    let components: Vec<&str> = rest
        .split(['/', '\\'])
        .filter(|part| !part.is_empty())
        .collect();
    walk(&root, &components, MAX_MATCHES)
}

fn walk(root: &str, components: &[&str], limit: usize) -> Result<Vec<PathBuf>, ConfigError> {
    let mut directories = vec![PathBuf::from(root)];
    let mut found = Vec::new();
    for (index, component) in components.iter().enumerate() {
        let last = index + 1 == components.len();
        let mut next = Vec::new();
        for directory in &directories {
            if last {
                list_matching(directory, component, false, limit, &mut found)?;
            }
            list_matching(directory, component, true, limit, &mut next)?;
        }
        directories = next;
    }
    found.sort();
    Ok(found)
}

fn split_root(pattern: &str) -> (String, &str) {
    // `canonicalize` on Windows returns `\\?\C:\...`. The walk has to start
    // at that root; a normal `C:` split rejects the `\\?\` prefix.
    if let Some(rest) = strip_verbatim(pattern) {
        return rest;
    }
    if cfg!(windows)
        && let Some((volume, rest)) = pattern.split_once(':')
        && !volume.is_empty()
        && !volume.contains(['/', '\\'])
    {
        return (format!("{volume}:\\"), rest);
    }
    (std::path::MAIN_SEPARATOR.to_string(), pattern)
}

/// Splits a `\\?\C:\` or `\\?\UNC\server\share\` path into the root and the rest.
fn strip_verbatim(pattern: &str) -> Option<(String, &str)> {
    let after = pattern.strip_prefix(r"\\?\")?;
    if let Some(unc) = after.strip_prefix(r"UNC\") {
        let mut pieces = unc.split(['/', '\\']);
        let server = pieces.next().filter(|part| !part.is_empty())?;
        let share = pieces.next().filter(|part| !part.is_empty())?;
        let prefix_len = r"\\?\UNC\".len() + server.len() + 1 + share.len();
        let root = format!(r"\\?\UNC\{server}\{share}\");
        return Some((root, pattern.get(prefix_len..).unwrap_or("")));
    }
    let mut chars = after.chars();
    let letter = chars.next()?;
    if !letter.is_ascii_alphabetic() || chars.next() != Some(':') {
        return None;
    }
    let root = format!(r"\\?\{letter}:\");
    Some((root, pattern.get(r"\\?\".len() + 2..).unwrap_or("")))
}

fn list_matching(
    directory: &Path,
    pattern: &str,
    want_dirs: bool,
    limit: usize,
    matched: &mut Vec<PathBuf>,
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
        let path = entry.path();
        // `is_dir` and `is_file` follow the link, as `GetDirectories` and
        // `GetFiles` do. `DirEntry::file_type` does not, so a symlink or a
        // Windows junction would otherwise hide the directory. A broken link
        // is neither, and is skipped.
        if want_dirs {
            if !path.is_dir() {
                continue;
            }
        } else if !path.is_file() {
            continue;
        }
        let Some(name) = path.file_name().and_then(|item| item.to_str()) else {
            continue;
        };
        if !name_matches(pattern, name) {
            continue;
        }
        // The cap is the number of paths this list will keep. Check it before
        // the push so a wide directory never sits in memory past the budget.
        // The same cap covers the files and each level of directories.
        if matched.len() >= limit {
            let observed = u64::try_from(matched.len().saturating_add(1)).unwrap_or(u64::MAX);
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
        matched.push(path);
    }
    Ok(())
}

fn name_matches(pattern: &str, name: &str) -> bool {
    name_matches_case(pattern, name, cfg!(windows))
}

fn name_matches_case(pattern: &str, name: &str, ignore_case: bool) -> bool {
    let expression: Vec<u16> = translate_win32(pattern).encode_utf16().collect();
    let name: Vec<u16> = name.encode_utf16().collect();
    match_win32(&expression, &name, ignore_case)
}

/// `FileSystemName.TranslateWin32Expression`. `*.*` and an empty pattern are
/// `*`. A `?` becomes `>` (DOS question mark). A `.` before `*` or `?` becomes
/// `"` (DOS dot). A final `*.` becomes `<` (DOS star). On Unix,
/// `EscapeExpression` runs first and keeps `\`, `"`, `<` and `>` literal.
fn translate_win32(pattern: &str) -> String {
    if pattern.is_empty() || pattern == "*" || pattern == "*.*" {
        return "*".to_owned();
    }
    #[cfg(windows)]
    {
        translate_body(pattern)
    }
    #[cfg(not(windows))]
    {
        match escape_unix_literals(pattern) {
            Some(escaped) => translate_body(&escaped),
            None => translate_body(pattern),
        }
    }
}

/// `FileSystemName.EscapeExpression`. Only `*`, `?` and the DOS forms produced
/// by translation stay wildcards. A component never contains `\` (it is a
/// separator above), and the other three are legal in a Unix file name.
#[cfg(not(windows))]
fn escape_unix_literals(pattern: &str) -> Option<String> {
    if !pattern
        .chars()
        .any(|ch| matches!(ch, '\\' | '"' | '<' | '>'))
    {
        return None;
    }
    let mut out = String::with_capacity(pattern.len().saturating_add(8));
    for ch in pattern.chars() {
        if matches!(ch, '\\' | '"' | '<' | '>') {
            out.push('\\');
        }
        out.push(ch);
    }
    Some(out)
}

fn translate_body(pattern: &str) -> String {
    let chars: Vec<char> = pattern.chars().collect();
    let mut out = String::new();
    let mut modified = false;
    for (index, ch) in chars.iter().copied().enumerate() {
        match ch {
            '.' => {
                modified = true;
                let last = index + 1 == chars.len();
                let prev_star = index > 0 && chars[index - 1] == '*';
                let next = chars.get(index + 1).copied();
                if last && prev_star {
                    out.pop();
                    out.push('<');
                } else if matches!(next, Some('?' | '*')) {
                    out.push('"');
                } else {
                    out.push('.');
                }
            }
            '?' => {
                modified = true;
                out.push('>');
            }
            other => out.push(other),
        }
    }
    if modified { out } else { pattern.to_owned() }
}

const STAR: u16 = b'*' as u16;
const QUESTION: u16 = b'?' as u16;
const DOS_STAR: u16 = b'<' as u16;
const DOS_QM: u16 = b'>' as u16;
const DOS_DOT: u16 = b'"' as u16;
const DOT: u16 = b'.' as u16;
const ESCAPE: u16 = b'\\' as u16;

/// Slow path of `MatchesWin32Expression`: `char.ToUpperInvariant` on each unit.
fn unit_eq(pattern_unit: u16, name_unit: u16, ignore_case: bool) -> bool {
    if ignore_case {
        crate::win32_case::upper_invariant(pattern_unit)
            == crate::win32_case::upper_invariant(name_unit)
    } else {
        pattern_unit == name_unit
    }
}

fn has_extended_wildcard(expression: &[u16]) -> bool {
    expression
        .iter()
        .any(|unit| matches!(*unit, DOS_DOT | DOS_STAR | DOS_QM | STAR | QUESTION))
}

/// `FileSystemName.MatchPattern` with extended wildcards. States are the same
/// numbering: a `*` or DOS star has two states, and every other character has
/// one. An empty name does not match, including `*`.
fn match_win32(expression: &[u16], name: &[u16], ignore_case: bool) -> bool {
    if expression.is_empty() || name.is_empty() {
        return false;
    }
    if expression[0] == STAR {
        if expression.len() == 1 {
            return true;
        }
        let rest = &expression[1..];
        if !has_extended_wildcard(rest) {
            if name.len() < rest.len() {
                return false;
            }
            let tail = &name[name.len() - rest.len()..];
            return tail.iter().zip(rest.iter()).all(|(name_unit, expr_unit)| {
                if ignore_case {
                    crate::win32_case::ordinal_ignore_eq(*expr_unit, *name_unit)
                } else {
                    expr_unit == name_unit
                }
            });
        }
    }
    let Ok(max_state) = i32::try_from(expression.len().saturating_mul(2)) else {
        return false;
    };
    let mut prior = vec![0i32; 16];
    let mut current = vec![0i32; 16];
    let mut match_count = 1usize;
    let mut name_offset = 0usize;
    let mut name_finished = false;
    let mut name_char = 0u16;
    while !name_finished {
        if name_offset < name.len() {
            name_char = name[name_offset];
            name_offset += 1;
        } else if prior[match_count - 1] == max_state {
            break;
        } else {
            name_finished = true;
        }
        let mut prior_match = 0usize;
        let mut current_match = 0usize;
        let mut prior_match_count = 0usize;
        while prior_match < match_count {
            let state = prior[prior_match];
            prior_match += 1;
            let mut expression_offset = usize::try_from((state + 1) / 2).unwrap_or(0);
            while expression_offset < expression.len() {
                if current_match + 2 >= current.len() {
                    let new_size = current.len().saturating_mul(2);
                    current.resize(new_size, 0);
                    prior.resize(new_size, 0);
                }
                let mut current_state =
                    i32::try_from(expression_offset.saturating_mul(2)).unwrap_or(max_state);
                let expression_char = expression[expression_offset];
                if expression_char == STAR
                    || (expression_char == DOS_STAR
                        && dos_star_consumes(name, name_offset, name_char, name_finished))
                {
                    current[current_match] = current_state;
                    current_match += 1;
                    current[current_match] = current_state + 1;
                    current_match += 1;
                    expression_offset += 1;
                    if expression_offset == expression.len() {
                        current[current_match] = max_state;
                        current_match += 1;
                    }
                    continue;
                }
                if expression_char == DOS_STAR {
                    current[current_match] = current_state + 1;
                    current_match += 1;
                    expression_offset += 1;
                    if expression_offset == expression.len() {
                        current[current_match] = max_state;
                        current_match += 1;
                    }
                    continue;
                }
                current_state += 2;
                if expression_char == DOS_QM {
                    if name_finished || name_char == DOT {
                        expression_offset += 1;
                        if expression_offset == expression.len() {
                            current[current_match] = max_state;
                            current_match += 1;
                        }
                        continue;
                    }
                    current[current_match] = current_state;
                    current_match += 1;
                    break;
                }
                if expression_char == DOS_DOT {
                    if name_finished {
                        expression_offset += 1;
                        if expression_offset == expression.len() {
                            current[current_match] = max_state;
                            current_match += 1;
                        }
                        continue;
                    }
                    if name_char == DOT {
                        current[current_match] = current_state;
                        current_match += 1;
                    }
                    break;
                }
                let mut literal = expression_char;
                let mut literal_state = current_state;
                if literal == ESCAPE {
                    expression_offset += 1;
                    if expression_offset == expression.len() {
                        current[current_match] = max_state;
                        current_match += 1;
                        break;
                    }
                    literal_state =
                        i32::try_from(expression_offset.saturating_mul(2)).unwrap_or(max_state) + 2;
                    literal = expression[expression_offset];
                }
                if name_finished {
                    break;
                }
                if literal == QUESTION || unit_eq(literal, name_char, ignore_case) {
                    current[current_match] = literal_state;
                    current_match += 1;
                }
                break;
            }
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

/// DOS star consumes the current character when it is not the final `.`.
fn dos_star_consumes(
    name: &[u16],
    name_offset: usize,
    name_char: u16,
    name_finished: bool,
) -> bool {
    if name_finished || name_char != DOT {
        return true;
    }
    name[name_offset..].contains(&DOT)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn verbatim_drive_and_unc_split() {
        assert_eq!(
            strip_verbatim(r"\\?\C:\Users\example\nested\*.ini"),
            Some((r"\\?\C:\".to_string(), r"\Users\example\nested\*.ini"))
        );
        assert_eq!(
            strip_verbatim(r"\\?\UNC\server\share\dir\*.ini"),
            Some((r"\\?\UNC\server\share\".to_string(), r"\dir\*.ini"))
        );
        assert_eq!(strip_verbatim(r"C:\Users"), None);
    }

    /// 85 patterns (`a`, `.`, `*`, `?`, length 0 to 3) against 40 names
    /// (`a`, `.`, `b`, length 0 to 3). The FNV-1a 64 of the
    /// `pattern<TAB>name<TAB>0or1` lines is .NET 10.0.14
    /// `FileSystemName.TranslateWin32Expression` plus `MatchesWin32Expression`
    /// with `ignoreCase` false. The alphabet is lowercase, so the
    /// case-insensitive hash is the same number and does not prove case.
    #[test]
    fn win32_matrix_matches_dotnet_10() {
        let patterns = expand(&["a", ".", "*", "?"], 3);
        let names = expand(&["a", ".", "b"], 3);
        assert_eq!(patterns.len(), 85);
        assert_eq!(names.len(), 40);
        let sensitive = matrix_hash(&patterns, &names, false);
        let insensitive = matrix_hash(&patterns, &names, true);
        assert_eq!(sensitive, 0xa6d9_5b03_49ac_1463);
        assert_eq!(insensitive, 0xa6d9_5b03_49ac_1463);
    }

    #[test]
    fn star_literal_run_matches_in_linear_time() {
        let pattern = format!("{}X", "*a".repeat(15));
        let name = "a".repeat(30);
        let started = std::time::Instant::now();
        assert!(!name_matches(&pattern, &name));
        assert!(started.elapsed() < std::time::Duration::from_millis(50));
        assert!(name_matches(&"*a".repeat(15), &"a".repeat(15)));
        assert!(!name_matches(&"*a".repeat(15), &"a".repeat(14)));
        // `*` does not match an empty name. An empty pattern translates to
        // `*`, so it matches `a` and does not match an empty name.
        assert!(!name_matches("*", ""));
        assert!(!name_matches("?", ""));
        assert!(!name_matches("", ""));
        assert!(name_matches("", "a"));
    }

    #[test]
    fn ascii_case_follows_the_host() {
        if cfg!(windows) {
            assert!(name_matches("A", "a"));
        } else {
            assert!(!name_matches("A", "a"));
        }
    }

    /// `?` is one UTF-16 code unit. `é` is one unit and the fox is two, so
    /// `?.ini` matches `é.ini` and not `🦊.ini`. `Directory.GetFiles` on .NET
    /// 10.0.14 returned `a.ini` and `é.ini` for `?.ini`, and included `🦊.ini`
    /// for `??.ini`.
    #[test]
    fn question_mark_matches_one_utf16_unit() {
        assert!(name_matches("?.ini", "a.ini"));
        assert!(name_matches("?.ini", "é.ini"));
        assert!(!name_matches("?.ini", "🦊.ini"));
        assert!(name_matches("??.ini", "🦊.ini"));
        assert!(name_matches("??.ini", "a.ini"));
        assert!(name_matches("??.ini", "é.ini"));
    }

    /// Unix `EscapeExpression` keeps `<`, `>` and `"` literal. With both
    /// `x<z.ini` and `xyz.ini` present, `Directory.GetFiles` returned only
    /// `x<z.ini`.
    #[cfg(not(windows))]
    #[test]
    fn unix_dos_characters_stay_literal() {
        assert!(name_matches("x<z.ini", "x<z.ini"));
        assert!(!name_matches("x<z.ini", "xyz.ini"));
        assert!(name_matches("x>z.ini", "x>z.ini"));
        assert!(!name_matches("x>z.ini", "xyz.ini"));
        assert!(name_matches("x\"z.ini", "x\"z.ini"));
        assert!(!name_matches("x\"z.ini", "xyz.ini"));
    }

    /// On Windows those three characters are still the DOS wildcards.
    /// `x<z.ini` matches `xyz.ini`. `"` is DOS dot, so `x"z.ini` does not.
    #[cfg(windows)]
    #[test]
    fn windows_dos_characters_stay_wildcards() {
        assert!(name_matches("x<z.ini", "x<z.ini"));
        assert!(name_matches("x<z.ini", "xyz.ini"));
        assert!(name_matches("x>z.ini", "xyz.ini"));
        assert!(!name_matches("x\"z.ini", "xyz.ini"));
    }

    /// Windows ignore-case is `char.ToUpperInvariant`, not ASCII only.
    /// `é*.ini` matches `Étage.ini`. A leading `*` with a literal tail uses
    /// ordinal ignore-case, so `*ſ` does not match `s` and `ſ*` does.
    #[test]
    fn windows_case_follows_invariant_upper() {
        assert!(name_matches_case("é*.ini", "Étage.ini", true));
        assert!(!name_matches_case("é*.ini", "Étage.ini", false));
        assert!(name_matches_case("é*.ini", "étage.ini", false));
        assert!(name_matches_case("*.INI", "Étage.ini", true));
        assert!(name_matches_case("ſ*", "s", true));
        assert!(!name_matches_case("*ſ", "s", true));
        assert!(name_matches_case("*ſ", "ſ", true));
    }

    const SAMPLE_NAMES: &[&str] = &[
        ".hidden.ini",
        "One.INI",
        "a.ini",
        "aXbYc",
        "ab.ini",
        "abc",
        "config",
        "noext",
        "one.ini",
        "skip.txt",
        "two.ini",
    ];

    const ALL_SAMPLE_NAMES: &str =
        ".hidden.ini,One.INI,a.ini,aXbYc,ab.ini,abc,config,noext,one.ini,skip.txt,two.ini";

    /// `Directory.GetFiles` on Linux and macOS is case-sensitive. `*.*`
    /// matches `noext`, and `??.ini` matches `a.ini` and `ab.ini`.
    #[cfg(not(windows))]
    #[test]
    fn host_component_table() {
        let cases = [
            ("*.ini", ".hidden.ini,a.ini,ab.ini,one.ini,two.ini"),
            ("*", ALL_SAMPLE_NAMES),
            ("?.ini", "a.ini"),
            ("one.*", "one.ini"),
            ("*.*", ALL_SAMPLE_NAMES),
            ("*one*", "one.ini"),
            ("o*", "one.ini"),
            ("*.INI", "One.INI"),
            ("a*", "a.ini,aXbYc,ab.ini,abc"),
            ("*c", "aXbYc,abc"),
            ("a?c", "abc"),
            ("???", "abc"),
            ("config", "config"),
            ("??.ini", "a.ini,ab.ini"),
            ("*a*b*c", "aXbYc,abc"),
            ("a*b*c", "aXbYc,abc"),
        ];
        assert_host_cases(&cases);
        assert!(!name_matches("*.ini", "One.INI"));
        assert!(name_matches("*.INI", "One.INI"));
    }

    /// `Directory.GetFiles` on Windows ignores case. `*.ini` therefore
    /// includes `One.INI`, and `*.*` still matches every name.
    #[cfg(windows)]
    #[test]
    fn windows_component_table() {
        let cases = [
            ("*.ini", ".hidden.ini,One.INI,a.ini,ab.ini,one.ini,two.ini"),
            ("*", ALL_SAMPLE_NAMES),
            ("?.ini", "a.ini"),
            ("one.*", "One.INI,one.ini"),
            ("*.*", ALL_SAMPLE_NAMES),
            ("*one*", "One.INI,one.ini"),
            ("o*", "One.INI,one.ini"),
            ("*.INI", ".hidden.ini,One.INI,a.ini,ab.ini,one.ini,two.ini"),
            ("a*", "a.ini,aXbYc,ab.ini,abc"),
            ("*c", "aXbYc,abc"),
            ("a?c", "abc"),
            ("???", "abc"),
            ("config", "config"),
            ("??.ini", "a.ini,ab.ini"),
            ("*a*b*c", "aXbYc,abc"),
            ("a*b*c", "aXbYc,abc"),
        ];
        assert_host_cases(&cases);
        assert!(name_matches("*.ini", "One.INI"));
        assert!(name_matches("*.INI", "a.ini"));
    }

    fn assert_host_cases(cases: &[(&str, &str)]) {
        for (pattern, expected) in cases {
            let mut got: Vec<_> = SAMPLE_NAMES
                .iter()
                .copied()
                .filter(|name| name_matches(pattern, name))
                .collect();
            got.sort_unstable();
            let mut want: Vec<_> = expected
                .split(',')
                .filter(|item| !item.is_empty())
                .collect();
            want.sort_unstable();
            assert_eq!(got, want, "{pattern}");
        }
    }

    /// Literal `Directory.GetFiles` rows from .NET 10.0.14, both casings.
    /// The extra names (`a.b.c`, `foo.`, `foo`) pin DOS star and DOS dot.
    #[test]
    fn win32_literals_follow_directory_get_files() {
        let names = [
            ".hidden.ini",
            "One.INI",
            "a.ini",
            "aXbYc",
            "a.b.c",
            "ab.ini",
            "abc",
            "config",
            "foo.",
            "foo",
            "noext",
            "one.ini",
            "skip.txt",
            "two.ini",
        ];
        let sensitive = [
            ("*.ini", ".hidden.ini,a.ini,ab.ini,one.ini,two.ini"),
            (
                "*",
                ".hidden.ini,One.INI,a.ini,aXbYc,a.b.c,ab.ini,abc,config,foo.,foo,noext,one.ini,skip.txt,two.ini",
            ),
            (
                "*.*",
                ".hidden.ini,One.INI,a.ini,aXbYc,a.b.c,ab.ini,abc,config,foo.,foo,noext,one.ini,skip.txt,two.ini",
            ),
            (
                "",
                ".hidden.ini,One.INI,a.ini,aXbYc,a.b.c,ab.ini,abc,config,foo.,foo,noext,one.ini,skip.txt,two.ini",
            ),
            ("?.ini", "a.ini"),
            ("one.*", "one.ini"),
            ("*.INI", "One.INI"),
            ("??.ini", "a.ini,ab.ini"),
            ("???.ini", "a.ini,ab.ini,one.ini,two.ini"),
            ("*.", "aXbYc,abc,config,foo.,foo,noext"),
            ("foo*.", "foo.,foo"),
            ("???", "abc,foo"),
            ("?", ""),
            ("a?", ""),
            ("a.b.*", "a.b.c"),
            ("*.c", "a.b.c"),
            ("?.?.?", "a.b.c"),
            ("*a*b*c", "aXbYc,abc,a.b.c"),
            ("a*b*c", "aXbYc,abc,a.b.c"),
        ];
        let insensitive = [
            ("*.ini", ".hidden.ini,One.INI,a.ini,ab.ini,one.ini,two.ini"),
            ("*.INI", ".hidden.ini,One.INI,a.ini,ab.ini,one.ini,two.ini"),
            ("one.*", "One.INI,one.ini"),
            ("??.ini", "a.ini,ab.ini"),
            ("???.ini", "One.INI,a.ini,ab.ini,one.ini,two.ini"),
            (
                "*.*",
                ".hidden.ini,One.INI,a.ini,aXbYc,a.b.c,ab.ini,abc,config,foo.,foo,noext,one.ini,skip.txt,two.ini",
            ),
        ];
        assert_cased(&names, &sensitive, false);
        assert_cased(&names, &insensitive, true);
    }

    fn assert_cased(names: &[&str], cases: &[(&str, &str)], ignore_case: bool) {
        for (pattern, expected) in cases {
            let mut got: Vec<_> = names
                .iter()
                .copied()
                .filter(|name| name_matches_case(pattern, name, ignore_case))
                .collect();
            got.sort_unstable();
            let mut want: Vec<_> = expected
                .split(',')
                .filter(|item| !item.is_empty())
                .collect();
            want.sort_unstable();
            assert_eq!(got, want, "{pattern} ignore_case={ignore_case}");
        }
    }

    #[test]
    fn file_budget_refuses_before_the_next_path() {
        assert_eq!(MAX_MATCHES, 10_000);
        let dir = RemoveOnDrop(scratch_dir("files"));
        let root = dir.0.to_str().expect("utf8 temp path");
        for index in 0..2 {
            std::fs::write(dir.0.join(format!("{index}.ini")), b"x").expect("write");
        }
        let kept = walk(root, &["*.ini"], 2).expect("two files");
        assert_eq!(kept.len(), 2);
        std::fs::write(dir.0.join("extra.ini"), b"x").expect("write");
        let error = walk(root, &["*.ini"], 2).expect_err("third file");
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
        let kept = walk(root, &["*", "a.ini"], 2).expect("two directories");
        assert_eq!(kept.len(), 2);
        let extra = dir.0.join("d-extra");
        std::fs::create_dir(&extra).expect("dir");
        std::fs::write(extra.join("a.ini"), b"x").expect("write");
        let error = walk(root, &["*", "a.ini"], 2).expect_err("third directory");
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
        std::fs::create_dir_all(&path).expect("temp dir");
        path
    }

    struct RemoveOnDrop(std::path::PathBuf);

    impl Drop for RemoveOnDrop {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn expand(alphabet: &[&str], max_len: usize) -> Vec<String> {
        let mut all = vec![String::new()];
        let mut frontier = vec![String::new()];
        for _ in 0..max_len {
            let mut next = Vec::new();
            for item in &frontier {
                for ch in alphabet {
                    next.push(format!("{item}{ch}"));
                }
            }
            all.extend(next.iter().cloned());
            frontier = next;
        }
        all
    }

    fn matrix_hash(patterns: &[String], names: &[String], ignore_case: bool) -> u64 {
        let mut hash = 14_695_981_039_346_656_037_u64;
        for pattern in patterns {
            for name in names {
                let hit = u8::from(name_matches_case(pattern, name, ignore_case));
                for byte in pattern.bytes() {
                    hash ^= u64::from(byte);
                    hash = hash.wrapping_mul(1_099_511_628_211);
                }
                hash ^= u64::from(b'\t');
                hash = hash.wrapping_mul(1_099_511_628_211);
                for byte in name.bytes() {
                    hash ^= u64::from(byte);
                    hash = hash.wrapping_mul(1_099_511_628_211);
                }
                hash ^= u64::from(b'\t');
                hash = hash.wrapping_mul(1_099_511_628_211);
                hash ^= u64::from(hit + b'0');
                hash = hash.wrapping_mul(1_099_511_628_211);
                hash ^= u64::from(b'\n');
                hash = hash.wrapping_mul(1_099_511_628_211);
            }
        }
        hash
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
