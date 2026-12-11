// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT

//! Read the version numbers in Tranquillity's migration resources.
//!
//! The rules follow `OpenSim.Data.Migration.GetMigrationsAfter` at the pinned
//! revision: a new-style `Store.migrations` file is a sequence of `:VERSION n`
//! sections, and an old-style `NNN_Store.sql` file is version `NNN`. The
//! version left in the `migrations` table after an update from empty is the
//! highest of those numbers. This module does not execute the SQL.

use std::collections::BTreeMap;
use std::fs;
use std::io::Read;
use std::path::Path;

/// Bytes in one migration resource.
///
/// Tranquillity reads these out of its own assembly as embedded resources
/// (`Source/OpenSim.Data/Migration.cs` 358, `GetManifestResourceStream`), so at
/// the pin they are the sizes it ships: the largest is `RegionStore.migrations`
/// at 46,961 bytes, and the three backends' resource directories hold 60 files
/// totalling 195,639 bytes. [`store_versions_in_dir`] re-reads a directory on
/// disk instead, and a hand-edited or corrupt directory holds any size. 1 MiB
/// is 22 times the largest file at the pin.
const MAX_MIGRATION_BYTES: u64 = 1024 * 1024;

/// Bytes one [`store_versions_in_dir`] call reads across every resource.
///
/// The per-file bound does not add up: a directory of 8,192 files at the
/// per-file bound is 8 GiB. The pin's three directories together hold 195,639
/// bytes, so 8 MiB is 42 times what a real one reads.
const MAX_MIGRATION_TOTAL_BYTES: u64 = 8 * 1024 * 1024;

/// Highest migration version for each store file in `dir`.
///
/// Names are sorted. A file that is neither `*.migrations` nor `NNN_Store.sql`
/// is ignored. A store that appears in both styles keeps the higher version.
///
/// A resource over [`MAX_MIGRATION_BYTES`] is refused before it is read, and a
/// directory whose resources together pass [`MAX_MIGRATION_TOTAL_BYTES`] is
/// refused as soon as one does: on the declared length before the read where
/// the entry reports one, and on the bytes read otherwise. Both report through
/// `ferroan-diag` as `db.migration-file-bytes` or `db.migration-total-bytes`.
pub fn store_versions_in_dir(dir: &Path) -> Result<Vec<(String, i32)>, String> {
    let entries =
        fs::read_dir(dir).map_err(|error| format!("could not read {}: {error}", dir.display()))?;
    let mut versions = BTreeMap::<String, i32>::new();
    let mut saw_file = false;
    let mut spent = 0u64;
    for entry in entries {
        let entry = entry.map_err(|error| format!("could not read {}: {error}", dir.display()))?;
        let path = entry.path();
        if !path.is_file() {
            continue;
        }
        let Some(name) = path.file_name().and_then(|name| name.to_str()) else {
            continue;
        };
        saw_file = true;
        if let Some((store, version)) = old_style(name) {
            insert_max(&mut versions, store, version);
            continue;
        }
        if let Some(store) = new_style_store(name) {
            let (text, read) = read_resource(&path, spent)?;
            spent = spent.saturating_add(read);
            // `read_resource` checked the declared length before it allocated.
            // This is the same bound on the bytes actually read, for the entry
            // whose declared length understates what it holds: a file being
            // appended to while it is read, or a special file, where `metadata`
            // reports no length. Without it the per-file bound alone would let
            // a directory of any number of entries read 1 MiB each.
            if spent > MAX_MIGRATION_TOTAL_BYTES {
                ferroan_diag::refuse(
                    ferroan_diag::DB_MIGRATION_TOTAL_BYTES,
                    ferroan_diag::Kind::Hard,
                    MAX_MIGRATION_TOTAL_BYTES,
                    spent,
                    "db.migrations",
                );
                return Err(format!(
                    "{} took the directory past the {MAX_MIGRATION_TOTAL_BYTES}-byte migration \
                     resource bound ({spent} bytes read)",
                    path.display()
                ));
            }
            let version = max_version_marker(&text)
                .map_err(|error| format!("{}: {error}", path.display()))?;
            let Some(version) = version else {
                return Err(format!("{} has no :VERSION marker", path.display()));
            };
            insert_max(&mut versions, store, version);
        }
    }
    if !saw_file {
        return Err(format!("{} has no migration files", dir.display()));
    }
    if versions.is_empty() {
        return Err(format!("{} has no store migrations", dir.display()));
    }
    Ok(versions.into_iter().collect())
}

/// Reads one `*.migrations` resource, bounded.
///
/// Returns the text and the bytes it read. Both bounds are checked against the
/// declared length before the buffer is grown, and the reader is capped again
/// so a file that grows while it is read cannot pass the per-file bound. The
/// caller charges the bytes read and re-checks the directory total, because a
/// declared length is not what a special file, or one under a writer, reports.
fn read_resource(path: &Path, spent: u64) -> Result<(String, u64), String> {
    let file = fs::File::open(path)
        .map_err(|error| format!("could not read {}: {error}", path.display()))?;
    let declared = file.metadata().map(|meta| meta.len()).unwrap_or(0);
    if declared > MAX_MIGRATION_BYTES {
        ferroan_diag::refuse(
            ferroan_diag::DB_MIGRATION_FILE_BYTES,
            ferroan_diag::Kind::Hard,
            MAX_MIGRATION_BYTES,
            declared,
            "db.migrations",
        );
        return Err(format!(
            "{} is {declared} bytes, past the {MAX_MIGRATION_BYTES}-byte migration resource bound",
            path.display()
        ));
    }
    if spent.saturating_add(declared) > MAX_MIGRATION_TOTAL_BYTES {
        ferroan_diag::refuse(
            ferroan_diag::DB_MIGRATION_TOTAL_BYTES,
            ferroan_diag::Kind::Hard,
            MAX_MIGRATION_TOTAL_BYTES,
            spent.saturating_add(declared),
            "db.migrations",
        );
        return Err(format!(
            "{} would take the directory past the {MAX_MIGRATION_TOTAL_BYTES}-byte migration \
             resource bound ({spent} already read, this file is {declared})",
            path.display()
        ));
    }
    let mut bytes = Vec::new();
    file.take(MAX_MIGRATION_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(|error| format!("could not read {}: {error}", path.display()))?;
    if bytes.len() as u64 > MAX_MIGRATION_BYTES {
        ferroan_diag::refuse(
            ferroan_diag::DB_MIGRATION_FILE_BYTES,
            ferroan_diag::Kind::Hard,
            MAX_MIGRATION_BYTES,
            bytes.len() as u64,
            "db.migrations",
        );
        return Err(format!(
            "{} grew past the {MAX_MIGRATION_BYTES}-byte migration resource bound while it was \
             read",
            path.display()
        ));
    }
    let read = bytes.len() as u64;
    let text =
        String::from_utf8(bytes).map_err(|_| format!("{} is not valid UTF-8", path.display()))?;
    Ok((text, read))
}

fn insert_max(versions: &mut BTreeMap<String, i32>, store: String, version: i32) {
    versions
        .entry(store)
        .and_modify(|current| {
            if version > *current {
                *current = version;
            }
        })
        .or_insert(version);
}

/// `001_GridUserStore.sql` -> (`GridUserStore`, 1).
fn old_style(file_name: &str) -> Option<(String, i32)> {
    let (prefix, store) = file_name.split_once('_')?;
    let store = store.strip_suffix(".sql")?;
    if prefix.len() != 3 || !prefix.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    if store.is_empty() || store.contains('.') {
        return None;
    }
    let version = prefix.parse().ok()?;
    Some((store.to_string(), version))
}

/// `AssetStore.migrations` or `AssetStore.migrations.006` -> `AssetStore`.
fn new_style_store(file_name: &str) -> Option<String> {
    let (store, rest) = file_name.split_once(".migrations")?;
    if store.is_empty() || store.contains('.') {
        return None;
    }
    if rest.is_empty() {
        return Some(store.to_string());
    }
    let rest = rest.strip_prefix('.')?;
    if rest.is_empty() || !rest.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    Some(store.to_string())
}

/// Highest positive `:VERSION n` marker, using Tranquillity's line rules.
///
/// An invalid marker is an error. Tranquillity stops at the first invalid
/// marker, so a later valid marker must not raise the result.
///
/// The error names the line's number and never its text. A resource is read as
/// one line when it holds no newline, and embedding the line would return an
/// error larger than the file: a 64 MiB resource produced a 67,109,058-byte
/// error string on the unfixed tree (Q587). `Migration.cs` 389 logs the file
/// and the line number for the same reason.
pub fn max_version_marker(text: &str) -> Result<Option<i32>, String> {
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let mut highest: Option<i32> = None;
    for (index, line) in text.lines().enumerate() {
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let Some(rest) = version_prefix(line) else {
            continue;
        };
        let rest = match rest.find('#') {
            Some(hash) => &rest[..hash],
            None => rest,
        };
        let rest = rest.trim();
        let version: i32 = rest
            .parse()
            .map_err(|_| format!("invalid version marker on line {}", index + 1))?;
        if version <= 0 {
            return Err(format!(
                "version marker on line {} is not positive",
                index + 1
            ));
        }
        highest = Some(highest.map_or(version, |current| current.max(version)));
    }
    Ok(highest)
}

/// The text after a leading `:VERSION `, compared case-insensitively.
fn version_prefix(line: &str) -> Option<&str> {
    const PREFIX: &str = ":version ";
    let mut line_bytes = line.bytes();
    for expected in PREFIX.bytes() {
        let actual = line_bytes.next()?.to_ascii_lowercase();
        if actual != expected {
            return None;
        }
    }
    Some(&line[PREFIX.len()..])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn version_markers_skip_comments_and_keep_the_highest() {
        let text = "\u{feff}:VERSION 1\n# :VERSION 99\n\nCREATE TABLE t(a);\n:VERSION 4 # skipped comment\n:version 2\n";
        assert_eq!(max_version_marker(text).unwrap(), Some(4));
    }

    #[test]
    fn invalid_marker_is_an_error() {
        let text = ":VERSION 2\n:VERSION no\n:VERSION 9\n";
        assert!(max_version_marker(text).is_err());
    }

    #[test]
    fn old_style_name_parses_the_three_digit_prefix() {
        let parsed = old_style("001_GridUserStore.sql").unwrap();
        assert_eq!(parsed.0, "GridUserStore");
        assert_eq!(parsed.1, 1);
        assert!(old_style("AssetStore.migrations").is_none());
        assert_eq!(
            new_style_store("os_groups_Store.migrations").as_deref(),
            Some("os_groups_Store")
        );
    }
}
