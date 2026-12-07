// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! `OpenSim.Framework.Util.Glob` at Tranquillity `713857f`.
//!
//! The walk starts at the filesystem root (or the Windows drive root). Each
//! path component is a `Directory.GetDirectories` / `GetFiles` pattern: `*`
//! and `?` match inside that one component. `/` and `\` both separate
//! components, including on Linux, so a component never contains `\`. `*` is
//! any byte sequence, including empty, and `?` is one byte. The match takes
//! time proportional to the pattern length times the name length.
//!
//! A pattern longer than [`MAX_GLOB_PATTERN`] is refused before any directory
//! is read (`config.glob-pattern`). The returned paths are sorted by ordinal
//! byte order so two includes that set the same key do not depend on
//! directory enumeration. The shipped examples never make that matter: every
//! include matches one file or none.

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
    let mut directories = vec![PathBuf::from(&root)];
    let mut found = Vec::new();
    for (index, component) in components.iter().enumerate() {
        let last = index + 1 == components.len();
        let mut next = Vec::new();
        for directory in &directories {
            if last {
                found.extend(list_matching(directory, component, false)?);
            }
            next.extend(list_matching(directory, component, true)?);
        }
        directories = next;
        if found.len() > MAX_MATCHES {
            return Err(ConfigError::Limit {
                what: "glob matches",
            });
        }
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
) -> Result<Vec<PathBuf>, ConfigError> {
    let entries = std::fs::read_dir(directory).map_err(|error| ConfigError::Io {
        path: directory.display().to_string(),
        message: error.to_string(),
    })?;
    let mut matched = Vec::new();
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
        if name_matches(pattern, name) {
            matched.push(path);
        }
    }
    Ok(matched)
}

fn name_matches(pattern: &str, name: &str) -> bool {
    match_at(pattern.as_bytes(), name.as_bytes())
}

/// `prev[j]` is 1 when the pattern consumed so far matches `name[..j]`.
/// A `*` reaches every later index from the first index that already matched,
/// which is the same set of splits the old recursive search tried.
fn match_at(pattern: &[u8], name: &[u8]) -> bool {
    let width = name.len() + 1;
    let mut prev = vec![0u8; width];
    let mut curr = vec![0u8; width];
    prev[0] = 1;
    for &token in pattern {
        curr.fill(0);
        match token {
            b'*' => {
                let mut seen = 0u8;
                for (index, cell) in curr.iter_mut().enumerate() {
                    seen |= prev[index];
                    *cell = seen;
                }
            }
            b'?' => {
                curr[1..width].copy_from_slice(&prev[..width - 1]);
            }
            byte => {
                for index in 1..width {
                    if byte_eq(byte, name[index - 1]) {
                        curr[index] = prev[index - 1];
                    }
                }
            }
        }
        std::mem::swap(&mut prev, &mut curr);
    }
    prev[name.len()] == 1
}

fn byte_eq(pattern_byte: u8, name_byte: u8) -> bool {
    if cfg!(windows) {
        pattern_byte.eq_ignore_ascii_case(&name_byte)
    } else {
        pattern_byte == name_byte
    }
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

    #[test]
    fn glob_language_matches_the_bounded_search() {
        let tokens = *b"ab*?";
        let mut patterns = vec![Vec::new()];
        for _ in 0..4 {
            let mut next = Vec::new();
            for pattern in &patterns {
                for &token in &tokens {
                    let mut extended = pattern.clone();
                    extended.push(token);
                    next.push(extended);
                }
            }
            patterns.extend(next);
        }
        let mut names = vec![Vec::new()];
        for _ in 0..3 {
            let mut next = Vec::new();
            for name in &names {
                for byte in *b"ab" {
                    let mut extended = name.clone();
                    extended.push(byte);
                    next.push(extended);
                }
            }
            names.extend(next);
        }
        for pattern in &patterns {
            for name in &names {
                assert_eq!(
                    match_at(pattern, name),
                    recursive_match(pattern, name),
                    "{} vs {}",
                    String::from_utf8_lossy(pattern),
                    String::from_utf8_lossy(name)
                );
            }
        }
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
        assert!(name_matches("*", ""));
        assert!(!name_matches("?", ""));
        assert!(name_matches("", ""));
        assert!(!name_matches("", "a"));
    }

    #[test]
    fn ascii_case_follows_the_host() {
        if cfg!(windows) {
            assert!(name_matches("A", "a"));
        } else {
            assert!(!name_matches("A", "a"));
        }
    }

    /// Component results for the names used with `Directory.GetFiles` on Linux,
    /// .NET 10.0.14. `*.*` there also matched `aXbYc`, `abc`, `config` and
    /// `noext`, and `??.ini` also matched `a.ini`. A byte `*` still needs the
    /// dot, and a byte `?` is one byte. Shipped includes use `*.ini` and `*`.
    #[test]
    fn ascii_components_keep_the_byte_language() {
        let names = [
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
        let cases = [
            ("*.ini", ".hidden.ini,a.ini,ab.ini,one.ini,two.ini"),
            (
                "*",
                ".hidden.ini,One.INI,a.ini,aXbYc,ab.ini,abc,config,noext,one.ini,skip.txt,two.ini",
            ),
            ("?.ini", "a.ini"),
            ("one.*", "one.ini"),
            (
                "*.*",
                ".hidden.ini,One.INI,a.ini,ab.ini,one.ini,skip.txt,two.ini",
            ),
            ("*one*", "one.ini"),
            ("o*", "one.ini"),
            ("*.INI", "One.INI"),
            ("a*", "a.ini,aXbYc,ab.ini,abc"),
            ("*c", "aXbYc,abc"),
            ("a?c", "abc"),
            ("???", "abc"),
            ("config", "config"),
            ("??.ini", "ab.ini"),
            ("*a*b*c", "aXbYc,abc"),
            ("a*b*c", "aXbYc,abc"),
        ];
        for (pattern, expected) in cases {
            let mut got: Vec<_> = names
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

    fn recursive_match(pattern: &[u8], name: &[u8]) -> bool {
        fn rec(pattern: &[u8], name: &[u8], budget: &mut u32) -> bool {
            *budget += 1;
            assert!(*budget < 200_000, "recursive budget");
            let mut pattern_index = 0;
            let mut name_index = 0;
            while pattern_index < pattern.len() {
                match pattern[pattern_index] {
                    b'*' => {
                        if pattern_index + 1 == pattern.len() {
                            return true;
                        }
                        for skip in name_index..=name.len() {
                            if rec(&pattern[pattern_index + 1..], &name[skip..], budget) {
                                return true;
                            }
                        }
                        return false;
                    }
                    b'?' => {
                        if name_index >= name.len() {
                            return false;
                        }
                        pattern_index += 1;
                        name_index += 1;
                    }
                    byte => {
                        if name_index >= name.len() || !byte_eq(byte, name[name_index]) {
                            return false;
                        }
                        pattern_index += 1;
                        name_index += 1;
                    }
                }
            }
            name_index == name.len()
        }
        let mut budget = 0;
        rec(pattern, name, &mut budget)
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
