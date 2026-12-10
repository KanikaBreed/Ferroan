// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

//! Q587: a deterministic, bounded fuzz of the migration markers.
//!
//! `store_versions_in_dir` is the whole of `ferroan-db`'s file-reading surface:
//! it names the stores from a directory's entries and reads the `:VERSION n`
//! markers out of each `*.migrations` resource. `max_version_marker`,
//! `old_style` and `new_style_store` are not exported, so every input here
//! reaches them through that one function, written into a temporary directory
//! as the file whose name it is.
//!
//! Inputs come from [`Rng`] seeded with a fixed constant or from the literal
//! tables, so a failure names the same input in every profile. The iteration
//! counts are fixed and the resources are small, so the file runs in
//! `cargo test` in seconds. Two tests write more than a few kilobytes:
//! [`the_oversized_resource_is_refused_before_it_is_read`] exhausts the per-file
//! bound with a 2 MiB resource, and
//! [`an_invalid_marker_does_not_put_its_line_in_the_error`] stays under it with
//! a 64 KiB one, so the marker reader runs on a long line that the bound never
//! refuses.
//!
//! The contract on every directory is the one AGENTS.md section 6 states: the
//! call returns, it does not panic, an `Ok` result satisfies the invariants a
//! store list must have, and an `Err` message is short. Before Q587 the last of
//! those did not hold — a resource with one long line returned an error larger
//! than the file.

use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::Path;

use ferroan_db::store_versions_in_dir;

/// Iterations of the seeded directory fuzz.
const ITERATIONS: usize = 250;

/// Longest generated marker text, in bytes.
const MAX_TEXT: usize = 512;

/// Longest error message the fuzz accepts. Every refusal the crate raises names
/// a path, a byte count or a line number, so none needs more than this.
const MAX_ERROR_BYTES: usize = 4_096;

/// xorshift64* over a fixed seed. No dependency, no clock, no thread id.
struct Rng(u64);

impl Rng {
    const fn new(seed: u64) -> Self {
        Self(seed | 1)
    }

    fn next_u64(&mut self) -> u64 {
        let mut word = self.0;
        word ^= word >> 12;
        word ^= word << 25;
        word ^= word >> 27;
        self.0 = word;
        word.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }

    fn below(&mut self, n: usize) -> usize {
        debug_assert!(n > 0);
        (self.next_u64() % n as u64) as usize
    }

    fn pick<'a, T>(&mut self, items: &'a [T]) -> &'a T {
        debug_assert!(!items.is_empty());
        &items[self.below(items.len())]
    }

    fn chance(&mut self, percent: u64) -> bool {
        self.next_u64() % 100 < percent
    }
}

/// Name fragments. The two recognised styles are `NNN_Store.sql` and
/// `Store.migrations[.NNN]`; everything else must be ignored, and a name that
/// is half of either must not panic or invent a store.
const NAME_PREFIX: &[&str] = &[
    "", "0", "00", "007", "1", "999", "1000", "a", "Store", "é", "中",
];
const NAME_MIDDLE: &[&str] = &["", "_", "__", "Store", "_Store", " ", "-"];
const NAME_SUFFIX: &[&str] = &[
    ".sql",
    ".migrations",
    ".migrations.001",
    ".migrations.",
    ".migrations.x",
    ".migrations.1000",
    ".MIGRATIONS",
    ".txt",
    "",
    ".sql.migrations",
];

/// Marker fragments. `Migration.cs` 367-391 at Pin10 skips an empty line and a
/// line starting with `#`, cuts a `:VERSION ` line at the first `#`, and parses
/// the rest with `int.TryParse`.
const MARKER_LINES: &[&str] = &[
    ":VERSION 1",
    ":VERSION 999999999999999999999",
    ":VERSION -1",
    ":VERSION 0",
    ":VERSION",
    ":VERSION ",
    ":version 3",
    ":Version 4 # a comment",
    ":VERSION 5#comment",
    ":VERSION   6   ",
    ":VERSION 7 extra",
    ":VERSION  eight",
    ":GO",
    "  :VERSION 9",
    "#:VERSION 10",
    "",
    "CREATE TABLE t(a INTEGER)",
    "ALTER TABLE t ADD COLUMN b TEXT",
    ":VERSION 11",
];

fn generate_name(rng: &mut Rng) -> String {
    let mut name = String::new();
    name.push_str(rng.pick(NAME_PREFIX));
    name.push_str(rng.pick(NAME_MIDDLE));
    name.push_str(rng.pick(NAME_PREFIX));
    name.push_str(rng.pick(NAME_SUFFIX));
    // A file system will not hold a separator or a NUL in a name, and a name it
    // will not hold never reaches `store_versions_in_dir`.
    name.retain(|ch| ch != '/' && ch != '\\' && ch != '\0');
    if name.is_empty() {
        name.push_str("Store.migrations");
    }
    name
}

fn generate_text(rng: &mut Rng) -> String {
    let lines = 1 + rng.below(12);
    let mut text = String::new();
    for _ in 0..lines {
        if text.len() >= MAX_TEXT {
            break;
        }
        text.push_str(rng.pick(MARKER_LINES));
        text.push('\n');
    }
    if rng.chance(15) {
        // A leading byte-order mark, which `max_version_marker` strips.
        text.insert(0, '\u{feff}');
    }
    if rng.chance(10) {
        // One line with no terminator, so the whole rest of the file is the
        // line the marker reader is on.
        text.push_str(&"y".repeat(1 + rng.below(200)));
    }
    text
}

fn run<T>(body: impl FnOnce() -> T) -> Result<T, ()> {
    catch_unwind(AssertUnwindSafe(body)).map_err(|_| ())
}

fn clear(dir: &Path) {
    for entry in std::fs::read_dir(dir).expect("read dir") {
        std::fs::remove_file(entry.expect("entry").path()).expect("remove file");
    }
}

/// The invariants an `Ok` store list must satisfy.
fn check_versions(store: &str, versions: &[(String, i32)]) {
    assert!(
        !versions.is_empty(),
        "{store}: an empty store list was accepted"
    );
    let mut previous: Option<&str> = None;
    for (name, version) in versions {
        assert!(!name.is_empty(), "{store}: an empty store name");
        assert!(!name.contains('.'), "{store}: {name} holds a dot");
        assert!(*version > 0, "{store}: {name} is at version {version}");
        if let Some(before) = previous {
            assert!(
                before < name.as_str(),
                "{store}: {before} then {name} is not sorted"
            );
        }
        previous = Some(name);
    }
}

/// Seeded directories: generated names and generated marker text, each written
/// as one resource. The call must return, and an `Ok` list must satisfy
/// [`check_versions`].
#[test]
fn fuzz_migration_directories() {
    let mut rng = Rng::new(0x0587_0005);
    let dir = ferroan_testkit::TempDir::new("ferroan-q587-migrations");
    let mut accepted = 0usize;
    for iteration in 0..ITERATIONS {
        clear(dir.path());
        let count = 1 + rng.below(4);
        let mut written = Vec::new();
        for _ in 0..count {
            let name = generate_name(&mut rng);
            let text = generate_text(&mut rng);
            // A name the file system refuses is not an input to this function.
            if std::fs::write(dir.path().join(&name), &text).is_err() {
                continue;
            }
            written.push((name, text.len()));
        }
        if written.is_empty() {
            continue;
        }
        let outcome = run(|| store_versions_in_dir(dir.path()));
        let outcome = match outcome {
            Ok(outcome) => outcome,
            Err(()) => {
                panic!("iteration {iteration}: store_versions_in_dir panicked on {written:?}")
            }
        };
        match outcome {
            Ok(versions) => {
                accepted += 1;
                check_versions(&format!("iteration {iteration}"), &versions);
            }
            Err(message) => assert!(
                message.len() <= MAX_ERROR_BYTES,
                "iteration {iteration}: the refusal was {} bytes for {:?}: {message}",
                message.len(),
                written
            ),
        }
    }
    assert!(
        accepted > 0,
        "no generated directory was accepted, so the fuzz proved nothing"
    );
}

/// The literal names and marker texts: the shapes a hand-edited resource or a
/// wrong file in the directory produces.
#[test]
fn edge_migration_directories() {
    let names = [
        "AssetStore.migrations",
        "assetstore.migrations",
        ".migrations",
        "Store.migrations.",
        "Store.migrations.000",
        "Store.migrations.-1",
        "Store.migrations.sql",
        "001_Store.sql",
        "001_.sql",
        "_Store.sql",
        "00Store.sql",
        "0001_Store.sql",
        "1000_Store.sql",
        "é.migrations",
        "Store.méigrations",
        "Store.migrations.migrations",
        "no-extension",
        "Store.SQL",
    ];
    let texts = [
        "",
        "\n",
        "\u{feff}",
        ":VERSION 1\n",
        ":VERSION 1",
        ":VERSION 0\n:VERSION 2\n",
        ":VERSION -3\n",
        ":VERSION 2147483648\n",
        ":VERSION 2147483647\n",
        ":VERSION no\n:VERSION 9\n",
        ":VERSION 9\n:VERSION no\n",
        ":VERSION 1 # c\n:VERSION 2 # c\n",
        ":GO\n:VERSION 3\n",
        ":version 4\n:VERSION 5\n",
        "  :VERSION 6\n",
        "#:VERSION 7\n",
        ":VERSION 8\nno newline at the end",
        ":VERSION\u{feff} 9\n",
        ":VERSION 10\r\n",
        ":VERSION 11\r\r\n",
        "\u{0}:VERSION 12\n",
    ];
    let dir = ferroan_testkit::TempDir::new("ferroan-q587-edge-migrations");
    for (index, text) in texts.iter().enumerate() {
        clear(dir.path());
        std::fs::write(dir.path().join("AssetStore.migrations"), text).expect("write the resource");
        match run(|| store_versions_in_dir(dir.path())) {
            Ok(Ok(versions)) => check_versions(&format!("text {index}"), &versions),
            Ok(Err(message)) => assert!(
                message.len() <= MAX_ERROR_BYTES,
                "text {index} {:?}: the refusal was {} bytes: {message}",
                text.chars().take(40).collect::<String>(),
                message.len()
            ),
            Err(()) => panic!("text {index} {text:?}: store_versions_in_dir panicked"),
        }
    }
    for (index, name) in names.iter().enumerate() {
        clear(dir.path());
        if std::fs::write(dir.path().join(name), ":VERSION 1\n").is_err() {
            continue;
        }
        match run(|| store_versions_in_dir(dir.path())) {
            Ok(Ok(versions)) => check_versions(&format!("name {index}"), &versions),
            Ok(Err(message)) => assert!(
                message.len() <= MAX_ERROR_BYTES,
                "name {index} {name:?}: the refusal was {} bytes",
                message.len()
            ),
            Err(()) => panic!("name {index} {name:?}: store_versions_in_dir panicked"),
        }
    }
}

/// `db.migration-file-bytes`: a resource past 1 MiB is refused before it is
/// read, and the refusal is short and reported.
///
/// On the unfixed tree this same resource was read whole and its single line
/// was embedded in the error: a 64 MiB resource returned a 67,109,058-byte
/// string (Q587, measured on `origin/main` `560e817882`).
#[test]
fn the_oversized_resource_is_refused_before_it_is_read() {
    let dir = ferroan_testkit::TempDir::new("ferroan-q587-big");
    let mut text = String::from(":VERSION 1\n:VERSION not-a-number");
    text.push_str(&"x".repeat(2 * 1024 * 1024));
    std::fs::write(dir.path().join("AssetStore.migrations"), &text).expect("write");
    let outcome = run(|| store_versions_in_dir(dir.path()));
    let message = match outcome {
        Ok(Ok(_)) => panic!("a 2 MiB resource was accepted"),
        Ok(Err(message)) => message,
        Err(()) => panic!("store_versions_in_dir panicked"),
    };
    assert!(
        message.contains("1048576"),
        "the refusal does not name the bound: {message}"
    );
    assert!(
        message.len() <= MAX_ERROR_BYTES,
        "the refusal was {} bytes: {message}",
        message.len()
    );
    assert!(
        ferroan_diag::metrics().contains(
            "ferroan_limit_hits_total{limit=\"db.migration-file-bytes\",action=\"refuse\"}"
        ),
        "the refusal was not reported through ferroan-diag"
    );
}

/// The refusal names the line's number and never its text.
///
/// A resource holding no newline is one line, so an invalid marker whose line
/// runs to tens of kilobytes would put those kilobytes into the error if the
/// text were embedded: on the unfixed tree a 64 MiB resource returned a
/// 67,109,058-byte string (Q587, measured on `origin/main` `560e817882`).
/// [`the_oversized_resource_is_refused_before_it_is_read`] does not cover this:
/// its resource is 2 MiB, so it is refused on its declared length and
/// `max_version_marker` never runs. This one is 64 KiB, under both size bounds,
/// so the reader really reaches the long line.
///
/// The line number is what the pin logs for the same condition — `Migration.cs`
/// 389 names the file and the line, never the text — so asserting it here is
/// asserting the reference's observable, not a value read back from this
/// implementation. Re-embedding the line turns the test red twice over: the
/// error passes `MAX_ERROR_BYTES` and it carries the padding.
#[test]
fn an_invalid_marker_does_not_put_its_line_in_the_error() {
    let dir = ferroan_testkit::TempDir::new("ferroan-q587-longline");
    // No newline after the padding, so the whole rest of the file is the line
    // the marker reader is on and its text is what a reverted error would
    // embed. The padding is 64 KiB of `q`, which no temporary path holds.
    let padding = "q".repeat(64 * 1024);
    let text = format!(":VERSION 1\n:VERSION {padding}");
    assert!(
        text.len() < 1024 * 1024,
        "the resource reached the per-file bound: {} bytes",
        text.len()
    );
    std::fs::write(dir.path().join("AssetStore.migrations"), &text).expect("write");
    let message = match run(|| store_versions_in_dir(dir.path())) {
        Ok(Ok(_)) => panic!("an invalid marker was accepted"),
        Ok(Err(message)) => message,
        Err(()) => panic!("store_versions_in_dir panicked"),
    };
    assert!(
        message.contains("line 2"),
        "the refusal does not name the line: {message}"
    );
    assert!(
        !message.contains(&"q".repeat(64)),
        "the refusal carries the marker's text: {} bytes",
        message.len()
    );
    assert!(
        message.len() <= MAX_ERROR_BYTES,
        "the refusal was {} bytes",
        message.len()
    );
}

/// The bound does not refuse a resource a real one could hold: the largest file
/// at Pin10 is 46,961 bytes, and 1 MiB minus one is read and parsed.
#[test]
fn a_resource_under_the_bound_is_read() {
    let dir = ferroan_testkit::TempDir::new("ferroan-q587-under");
    let marker = ":VERSION 7\n";
    let mut text = String::from(":VERSION 1\n");
    while text.len() + marker.len() < 1024 * 1024 - 1 {
        text.push_str("CREATE TABLE pad(a INTEGER);\n");
    }
    // Exactly one byte under the bound, with the marker last so the version is
    // the one the test asserts.
    text.truncate((1024 * 1024 - 1) - marker.len());
    text.push_str(marker);
    assert_eq!(text.len(), 1024 * 1024 - 1);
    std::fs::write(dir.path().join("AssetStore.migrations"), &text).expect("write");
    let versions = run(|| store_versions_in_dir(dir.path()))
        .expect("no panic")
        .expect("a resource under the bound was refused");
    check_versions("under the bound", &versions);
    assert_eq!(versions, vec![("AssetStore".to_string(), 7)]);
}

/// `db.migration-total-bytes`: the per-file bound does not add up, so the
/// directory's total is bounded too.
#[test]
fn the_directory_total_is_bounded() {
    let dir = ferroan_testkit::TempDir::new("ferroan-q587-total");
    // Nine resources just under 1 MiB each: the ninth would take the directory
    // past 8 MiB.
    let mut text = String::from(":VERSION 1\n");
    while text.len() < 1024 * 1024 - 1 {
        text.push_str("CREATE TABLE pad(a INTEGER);\n");
    }
    text.truncate(1024 * 1024 - 1);
    for index in 0..9 {
        std::fs::write(dir.path().join(format!("Store{index}.migrations")), &text).expect("write");
    }
    let outcome = run(|| store_versions_in_dir(dir.path()));
    match outcome {
        Ok(Ok(versions)) => {
            // Read in directory order; whichever nine were read, the total
            // bound must have stopped them at eight.
            assert!(
                versions.len() <= 8,
                "nine 1 MiB resources were all read: {versions:?}"
            );
        }
        Ok(Err(message)) => assert!(
            message.contains("8388608"),
            "the refusal does not name the total bound: {message}"
        ),
        Err(()) => panic!("store_versions_in_dir panicked"),
    }
    // One limit id per test, the rule `tests/config_limits.rs` was
    // restructured to follow. `ferroan_diag::metrics()` is process-global and
    // cargo runs one binary's tests in parallel threads, and the
    // oversized-resource test above raises `db.migration-file-bytes` beside
    // this one, so an `||` over the two ids would be satisfied by the other
    // test's counter and stay green if this bound's own report were deleted.
    // Nothing else in the binary can raise `db.migration-total-bytes`: both
    // fuzz tests clear the directory between iterations and write few enough
    // small resources that a directory cannot approach 8 MiB — the seeded one
    // writes 1 to 4 generated texts, each bounded by `MAX_TEXT` 512 plus one
    // more line, a possible byte-order mark and at most 200 bytes of padding,
    // so under 3 KiB, and the edge-case one writes a single resource of at most
    // 32 bytes from its literal table, or 11 in its name loop. Only nine 1 MiB
    // files reach the total.
    assert!(
        ferroan_diag::metrics().contains(
            "ferroan_limit_hits_total{limit=\"db.migration-total-bytes\",action=\"refuse\"}"
        ),
        "the total bound was not reported through ferroan-diag"
    );
}
