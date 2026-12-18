// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT

//! Runs `slua`'s own conformance doctest as the pinned tree ships it
//! (P4.28b).
//!
//! The `slua` tree at the pin in `docs/REFERENCES.md` ships its own C++
//! doctest, `tests/SLConformance.test.cpp`, and the CMake target
//! `Luau.Conformance` builds that file with the tree's other test files into
//! one binary. This task obtains the pinned sources the way the scripting
//! build does (D151: `FERROAN_SLUA_ARCHIVE`, a clean `$FERROAN_REF/slua`
//! checkout at the pin, or the GitHub archive of the pin), checks a sorted
//! per-file manifest fingerprint of the whole tree against the pin before it
//! builds anything (D151's source-integrity rule), configures an out-of-source
//! CMake build under `.scratch/slua-conformance`
//! with `LUAU_BUILD_TESTS=ON`, builds `Luau.Conformance` and runs the binary
//! with no arguments, as shipped. The reference checkout is only read;
//! nothing is ever built inside it.
//!
//! The primary build keeps the tree's own defaults for the doctest, the way
//! the tree's CI builds and runs this target. In particular it does not set
//! `LUAU_EXTERN_C`: that option belongs to the engine build the shim links
//! (D123, D151), and it switches the VM to the longjmp error mode, while the
//! doctest tests the exception-mode behaviour the tree ships with, such as
//! `CHECK_THROWS_AS(lua_pcall, lua_exception)` in `Conformance.test.cpp` and
//! the `catch (lua_exception&)` fault paths in `Executor/src/Script.cpp`.
//! The sources are the same pinned commit the scripting build links.
//!
//! The same unchanged sources are also built and run once under the linked
//! configuration, the error mode the engine build selects for this target:
//! the MSVC option set on a Windows MSVC host, and `LUAU_EXTERN_C=ON` —
//! which PUBLIC-defines `LUA_USE_LONGJMP=1` on `Luau.VM`, `CMakeLists.txt`
//! 254–257 of the pin — on every other host, Windows GNU included. That is
//! the distinction `crates/ferroan-scripting/build.rs` `host_layout` makes,
//! and this task makes the same one, so every run reports what the build
//! P4.1b links does. The shipped doctest tests the exception-mode behaviour
//! the tree ships with and does not pass under the longjmp error mode — at
//! the pin three cases fail deterministically (docs/found/Q293.md) — so
//! that result sits beside the tree-default verdict, which is the doctest as
//! the tree ships it and the row's subject. A linked *build* this host could
//! not produce is reported as absent evidence with its reason, never an
//! error, so no configuration outside this host's reach decides the exit
//! code; a run of an artifact this host did produce, which then could not be
//! reported, fails it (`linked_stopped`), the way the tree-default run fails
//! on the same error from the same `run_one`.
//!
//! Those three are the cases the maintainer accepted as failures of the
//! pinned engine itself on 17 December 2026
//! (`LINKED_FAILURE_DECISION`). The linked run's report names each one it
//! finds as an expected failure and points at that decision, names any case
//! it finds that the decision does not accept, and names any accepted case
//! the run did not report — so the marking is exactly the three and nothing
//! else, and a change on any side of it is visible in the output rather
//! than absorbed by it. A linked failure outside that set fails the command
//! (`linked_report`): the row tests the build P4.1b links, and the accepted
//! set is what stopped the linked run failing by design at every pin, which
//! was the reason an earlier round made the whole result evidence only.
//!
//! The tree-default run passes only when the full doctest exits zero and
//! each VM-only case the row names (`lljson`, `lljson_replacer`,
//! `LyieldableCheck` and `Weak Table Clearing`) is a `TEST_CASE` in the
//! shipped `tests/SLConformance.test.cpp`, appears in the binary's own case
//! list, and passes on its own in a filtered run. The tree is never edited.
//!
//! Source acquisition, the source walk, extraction and each run's captured
//! output are bounded before they consume disk or memory, through the
//! `slua.*` limit ids in `docs/LIMITS.md`: the walk counts entries and sums
//! file sizes while it enumerates, and a run's two streams are read through
//! a capped reader as the child writes them, so neither a large tree nor a
//! noisy child can grow this task's memory or its output files without
//! bounds. The build-program availability check is a version query, never
//! the program's default build in the caller's directory. This command is
//! not part of `cargo xtask check`.

use std::env;
use std::fs;
use std::io::{Read, Write};
use std::path::{Component, Path, PathBuf};
use std::process::{Command, ExitCode, ExitStatus, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::{Duration, Instant};

use sha2::{Digest, Sha256};

use crate::asset_oracle::{git, reference_root};
use crate::oracle_reference::row_revision;

const LABEL: &str = "slua-conformance";
const SCRATCH: &str = ".scratch/slua-conformance";
const TEST_FILE: &str = "tests/SLConformance.test.cpp";
const TARGET: &str = "Luau.Conformance";
const SUITE: &str = "SLConformance";
const RUN_TIMEOUT: Duration = Duration::from_secs(3600);
const QUERY_TIMEOUT: Duration = Duration::from_secs(300);

/// SHA-256 over a sorted manifest of every file of the pinned tree, `.git`
/// excluded: for each relative path, in sorted order, the path's UTF-8 bytes,
/// a zero byte, the file's length as eight little-endian bytes, and the
/// SHA-256 of the file's bytes. The zero byte ends the path — no path on any
/// supported host contains one — and the two fields after it have fixed
/// widths, so no two different sets of files produce the same byte stream and
/// one file's bytes cannot stand in for the next file's path. A git archive,
/// a GitHub archive and a clean checkout of the same pin hold the same bytes,
/// so one value covers every source route. Moving the slua pin changes this;
/// recompute it from a clean checkout at the new pin with the same walk.
const TREE_FINGERPRINT: &str = "9ebd59bcd0dd341bb602c0312431a01a914152a705293237bb432fd05cff7a08";

/// The source archive (the download, `FERROAN_SLUA_ARCHIVE` or the git
/// archive of the checkout) is bounded before it is unpacked: `slua.archive-bytes`.
const ARCHIVE_MAX_BYTES: u64 = 128 * 1024 * 1024;
/// The unpacked tree is bounded before `tar` writes a member:
/// `slua.expanded-bytes`. The pinned tree is 22.8 MiB of files.
const EXPANDED_MAX_BYTES: u64 = 512 * 1024 * 1024;
/// The archive entry count is bounded before `tar` writes a member:
/// `slua.archive-entries`. The pinned tree holds 2,956 files.
const ARCHIVE_MAX_ENTRIES: u64 = 32_768;
/// The archive-level extended header member's records are bounded before
/// they are read into memory: `slua.global-header-bytes`. The pinned
/// archive's header is 52 bytes (`comment=<pin>`).
const GLOBAL_HEADER_MAX_BYTES: u64 = 4_096;
/// One run's captured stdout and stderr are each bounded while the child
/// writes and before the file is read: `slua.output-bytes`. The full doctest
/// run writes under 1 KiB.
const OUTPUT_MAX_BYTES: u64 = 64 * 1024 * 1024;
/// One file of the given tree is bounded before the fingerprint walk reads
/// it into memory: `slua.source-file-bytes`. The largest file in the pinned
/// tree is 1,273,247 bytes.
const SOURCE_FILE_MAX_BYTES: u64 = 16 * 1024 * 1024;
/// The number of directory entries the fingerprint walk visits, files and
/// directories alike, is bounded while it enumerates: `slua.tree-entries`.
/// The pinned tree holds 2,956 files in 193 directories.
const TREE_MAX_ENTRIES: u64 = 32_768;
/// The bytes of the given tree are summed while the walk enumerates, before
/// any file is read: `slua.tree-bytes`. The pinned tree is 23,917,162 bytes.
const TREE_MAX_BYTES: u64 = 512 * 1024 * 1024;
/// The number of case names the `--list_content` scan keeps before it
/// refuses: `slua.list-entries`. The capture is bounded by `slua.output-bytes`
/// but not the collection it would become, and the pinned tree's binary lists
/// 494 cases.
const LIST_MAX_ENTRIES: u64 = 8192;

/// The VM-only cases the row names. Each is a `TEST_CASE` in the
/// `SLConformance` suite of `tests/SLConformance.test.cpp` at the pin:
/// `lljson` (1014), `lljson_replacer` (1019), `Weak Table Clearing` (1232)
/// and `LyieldableCheck` (1774).
const NAMED_CASES: &[&str] = &[
    "lljson",
    "lljson_replacer",
    "LyieldableCheck",
    "Weak Table Clearing",
];

/// The decision that accepts the conformance cases the pinned `slua` engine
/// itself fails in the linked error mode (maintainer, 17 December 2026).
/// Every expected-failure line the linked run reports names this file, so a
/// reader of the output can read the rule the marking rests on instead of
/// taking the list on trust.
const LINKED_FAILURE_DECISION: &str =
    "docs/decisions/D-Q293-accept-the-linked-mode-upstream-failures.md";

/// The cases that decision accepts: the three the unchanged pinned tree
/// fails when it is built the way `crates/ferroan-scripting` links it.
/// Each is named the way the binary names it — `<suite>/<case>`, the
/// spelling `--run_test` takes and the linked run's own failure blocks
/// carry — so the run's output marks it and no line number does. Exactly
/// these three are expected; `failed_linked_cases` reports any case that is
/// not here as not accepted, and any of these three the run does not report
/// as a change from the decision.
const EXPECTED_LINKED_FAILURES: &[&str] = &[
    "Conformance/KillError",
    "SLConformance/Yieldable C caller call contract",
    "SLExecutor/SLExecutor out of memory during event dispatch",
];

/// How many failed-case names the scan of a run's output keeps. The linked
/// run writes one at this pin; the cap exists because the captured stdout is
/// outside input bounded only by `slua.output-bytes`, and a run that wrote a
/// failure block per line would otherwise turn those bytes into an
/// unbounded `Vec` of `String`s. Past the cap the scan keeps counting and
/// the report says the names are not exhaustive.
const FAILED_CASE_CAP: usize = 64;

pub fn run(source: Option<&Path>) -> ExitCode {
    match execute(source) {
        Ok(()) => ExitCode::SUCCESS,
        Err(text) => {
            eprintln!("{LABEL}: {text}");
            ExitCode::FAILURE
        }
    }
}

fn execute(source: Option<&Path>) -> Result<(), String> {
    let root = crate::repo_root();
    let scratch = root.join(SCRATCH);
    fs::create_dir_all(&scratch)
        .map_err(|error| format!("could not create {}: {error}", scratch.display()))?;
    let pin = slua_pin()?;
    let (src, origin) = obtain(&scratch, &pin, source)?;
    verify_sources(&src, &pin)?;
    let build = scratch.join("build");
    configure_and_build(&src, &build, &default_flags())?;
    let binary = find_binary(&build)?;

    // The case list the binary reports for itself. The list carries bare
    // case names; the filtered run below is what proves the `SLConformance`
    // suite holds each named case.
    let listed = list_cases(&binary, &scratch)?;
    for name in NAMED_CASES {
        if !listed.iter().any(|case| case == name) {
            return Err(format!(
                "the binary does not list the named case {name:?}; the doctest does not cover it"
            ));
        }
    }

    // The doctest as shipped: no arguments, the tree's own defaults.
    let full = run_one(&binary, &[], &scratch, "run", RUN_TIMEOUT)?;
    if !full.status.success() {
        return Err(format!(
            "{} exited {}; the first failure is in {}",
            binary.display(),
            full.status,
            scratch.join("run.stdout.txt").display()
        ));
    }
    let full_count = summary_cases(&full)?;
    if full_count != listed.len() {
        return Err(format!(
            "the full run entered {full_count} cases but the binary lists {}",
            listed.len()
        ));
    }

    // Each named VM-only case, on its own, through the binary's own filter.
    for name in NAMED_CASES {
        let filter = format!("--run_test={SUITE}/{name}");
        let report = run_one(
            &binary,
            &[filter.as_str()],
            &scratch,
            &format!("case-{name}"),
            QUERY_TIMEOUT,
        )?;
        if !report.status.success() {
            return Err(format!(
                "the named case {SUITE}/{name} did not pass on its own; see {}",
                scratch.join(format!("case-{name}.stdout.txt")).display()
            ));
        }
        let cases = summary_cases(&report)?;
        if cases < 1 {
            return Err(format!(
                "the filter {filter} matched no test case; the named case did not run"
            ));
        }
    }

    // The same unchanged sources under the linked error mode the engine
    // build selects for this target. The shipped doctest tests the
    // exception-mode behaviour and does not pass under the longjmp error
    // mode at this pin, so the linked result sits beside the tree-default
    // verdict, and the tree-default verdict — the doctest as the tree ships
    // it, which is the row's subject — is the result the row is about
    // (first-pass review, 2026-12-08). The three cases that failure consists
    // of are the ones the maintainer accepted as upstream failures of the
    // pinned engine on 17 December 2026 (`LINKED_FAILURE_DECISION`), and the
    // report marks each one it finds against that list and names every other
    // side of it. A linked failure the decision does not cover does fail the
    // command (`linked_report`): the row tests the build P4.1b links, and
    // the accepted set is what stopped the linked run failing by design at
    // every pin, which was the whole reason the earlier round made it
    // evidence only. A linked build this host could not produce is reported
    // as absent evidence with its reason, so a configuration outside this
    // host's reach never decides the exit code; a run of an artifact it did
    // produce that could not be reported fails the command, the way the
    // tree-default run fails on the same error (`linked_stopped`).
    let linked = linked_run(&src, &scratch);

    let (verdict, problem) = linked_report(&linked.outcome);
    println!("{LABEL}: the tree-default run passed; the linked configuration {verdict}");
    println!("  pin: {pin} (docs/REFERENCES.md)");
    println!("  sources: {origin}");
    println!("  fingerprint: {TREE_FINGERPRINT}, verified before the build");
    println!(
        "  tree-default build: {} ({TARGET}, out of source, tree defaults)",
        build.display()
    );
    println!("  case list: {} cases", listed.len());
    println!("  full run: exit 0, {full_count} cases entered");
    println!(
        "  named cases: {} each listed and passing on its own",
        NAMED_CASES.join(", ")
    );
    println!("  linked configuration (the build P4.1b links):");
    for line in &linked.lines {
        println!("    {line}");
    }
    println!(
        "  output: {} and the case-* files under {}",
        scratch.join("run.stdout.txt").display(),
        scratch.display()
    );
    match problem {
        Some(text) => Err(text),
        None => Ok(()),
    }
}

/// What the command prints for one linked outcome, and the error it returns
/// when that outcome is a failure `LINKED_FAILURE_DECISION` does not cover.
///
/// The tree-default verdict is the doctest as the tree ships it and is the
/// row's subject; the linked run is the build P4.1b links, which the same row
/// says it tests, so a linked failure outside the accepted set fails the
/// command rather than passing as display text. That is the past-review rule
/// ("propagate linked-build failures to the gate") this row's second review
/// reversed on 8 December 2026 while the linked run failed by design at every
/// pin; the accepted set is what removes that design, and the reversal is
/// recorded in the decision file and in `docs/found/Q293.md` (Q293
/// self-review, check 7). `Accepted`, `Passed` and `Unavailable` stay reported
/// evidence: the last because a configuration this host does not have is not a
/// failure of the tree. `Uncaptured` fails for the same reason `Failed` does —
/// a run of an artifact this host produced that could not be reported is not
/// evidence the decision accepts, and the tree-default run fails the command
/// on that very error (Q293 self-review, check 7 of the second round).
fn linked_report(outcome: &LinkedOutcome) -> (&'static str, Option<String>) {
    match outcome {
        LinkedOutcome::Passed => ("passed (reported evidence)", None),
        LinkedOutcome::Accepted => (
            "failed only in the cases the decision accepts (reported evidence)",
            None,
        ),
        LinkedOutcome::Failed => (
            "DID NOT PASS beyond the cases the decision accepts",
            Some(format!(
                "the linked configuration did not pass in the cases {} accepts, and the lines above name them",
                LINKED_FAILURE_DECISION
            )),
        ),
        LinkedOutcome::Uncaptured => (
            "COULD NOT BE REPORTED (the run's own failure)",
            Some(format!(
                "the linked run could not be reported, and the lines above carry the reason; a run this host produced and could not report is not evidence {} accepts",
                LINKED_FAILURE_DECISION
            )),
        ),
        LinkedOutcome::Unavailable => ("COULD NOT BE PRODUCED (evidence absent)", None),
    }
}

/// The `slua` revision in `docs/REFERENCES.md`.
fn slua_pin() -> Result<String, String> {
    let path = crate::repo_root().join("docs/REFERENCES.md");
    let text = fs::read_to_string(&path)
        .map_err(|error| format!("could not read {}: {error}", path.display()))?;
    row_revision(&text, "slua")
}

/// Where the pinned sources come from: the argument, `FERROAN_SLUA_ARCHIVE`,
/// a clean `$FERROAN_REF/slua` checkout, or the GitHub archive of the pin.
/// None of these writes to the reference checkout; the extracted sources
/// always land under `.scratch/slua-conformance/src`.
fn obtain(scratch: &Path, pin: &str, source: Option<&Path>) -> Result<(PathBuf, String), String> {
    if let Some(dir) = source {
        if !dir.is_dir() {
            return Err(format!("{} is not a directory", dir.display()));
        }
        require_tree(dir)?;
        return Ok((dir.to_path_buf(), format!("given:{}", dir.display())));
    }
    if let Some(archive) = env::var_os("FERROAN_SLUA_ARCHIVE") {
        let archive = PathBuf::from(archive);
        if !archive.is_file() {
            return Err(format!(
                "FERROAN_SLUA_ARCHIVE is set but {} is not a file. It must name a local copy of the GitHub archive of {pin}.",
                archive.display()
            ));
        }
        let src = scratch.join("src");
        refresh(&src)?;
        extract(&archive, &src)?;
        return Ok((src, format!("archive:{}", archive.display())));
    }
    let reference = reference_root()?;
    let checkout = reference.join("slua");
    if checkout.join(".git").exists() {
        let head = git(&checkout, &["rev-parse", "HEAD"])?;
        if head != pin {
            return Err(format!(
                "{} is at {head}, docs/REFERENCES.md pins {pin}",
                checkout.display()
            ));
        }
        let status = git(&checkout, &["--no-optional-locks", "status", "--porcelain"])?;
        if !status.is_empty() {
            return Err(format!(
                "{} is not clean. It is a read-only reference:\n{status}",
                checkout.display()
            ));
        }
        let src = scratch.join("src");
        refresh(&src)?;
        let tar = scratch.join("slua.tar");
        remove_file(&tar)?;
        let status = Command::new("git")
            .arg("-C")
            .arg(&checkout)
            .arg("archive")
            .arg("--format=tar")
            .arg("-o")
            .arg(&tar)
            .arg(pin)
            .status()
            .map_err(|error| format!("could not run git: {error}"))?;
        if !status.success() {
            return Err(format!(
                "git archive of {pin} in {} exited {status}",
                checkout.display()
            ));
        }
        extract(&tar, &src)?;
        return Ok((src, format!("git-archive:{} at {pin}", checkout.display())));
    }
    let archive = scratch.join(format!("slua-{pin}.tar.gz"));
    if !archive.is_file() {
        let url = format!("https://github.com/secondlife/slua/archive/{pin}.tar.gz");
        // The declared size is checked before the download starts
        // (`slua.archive-bytes`); the file on disk is checked again before
        // it is unpacked.
        let max_filesize = ARCHIVE_MAX_BYTES.to_string();
        let status = Command::new("curl")
            .args([
                "--fail",
                "--location",
                "--silent",
                "--show-error",
                "--retry",
                "3",
                "--max-time",
                "180",
            ])
            .arg("--max-filesize")
            .arg(&max_filesize)
            .args(["--output"])
            .arg(&archive)
            .arg(&url)
            .status()
            .map_err(|error| format!("could not run curl: {error}"))?;
        if !status.success() || !archive.is_file() {
            return Err(format!(
                "the GitHub archive download of {pin} exited {status}. Set FERROAN_SLUA_ARCHIVE to a local copy of that archive, or set FERROAN_REF to the parent of a clean slua checkout at that revision."
            ));
        }
    }
    let src = scratch.join("src");
    refresh(&src)?;
    extract(&archive, &src)?;
    Ok((src, format!("download:{pin}")))
}

/// The tree must be the SLua tree with the doctest in it.
fn require_tree(dir: &Path) -> Result<(), String> {
    if !dir.join("CMakeLists.txt").is_file() {
        return Err(format!("{} has no CMakeLists.txt", dir.display()));
    }
    if !dir.join(TEST_FILE).is_file() {
        return Err(format!("{} has no {TEST_FILE}", dir.display()));
    }
    if !dir.join("tests/conformance").is_dir() {
        return Err(format!(
            "{} has no tests/conformance directory",
            dir.display()
        ));
    }
    Ok(())
}

/// The sources must be the pinned tree before anything is built or reported
/// (D151's source-integrity rule, Q293 review): the whole-tree fingerprint
/// must match the pin, and the shipped doctest file must hold the named
/// cases, so the run is checked against the cases the row names.
fn verify_sources(src: &Path, pin: &str) -> Result<(), String> {
    require_tree(src)?;
    let fingerprint = tree_fingerprint(src)?;
    if fingerprint != TREE_FINGERPRINT {
        return Err(format!(
            "slua sources fingerprint mismatch\nexpected: {TREE_FINGERPRINT}\nactual: {fingerprint}\nthe sources are not the pinned tree {pin}"
        ));
    }
    let text = fs::read_to_string(src.join(TEST_FILE))
        .map_err(|error| format!("could not read {}: {error}", TEST_FILE))?;
    for name in NAMED_CASES {
        let needle = format!("TEST_CASE(\"{name}\")");
        if !text.contains(&needle) {
            return Err(format!(
                "{TEST_FILE} at the sources has no {needle}; the pin does not match the row"
            ));
        }
    }
    Ok(())
}

/// SHA-256 over a sorted manifest of every file of the tree, `.git` excluded:
/// for each relative path, in sorted order, the path's UTF-8 bytes, a zero
/// byte, the file's length as eight little-endian bytes, and the SHA-256 of
/// the file's bytes. The zero byte ends the path and the two fields after it
/// have fixed widths, so no two different sets of files produce the same byte
/// stream and one file's bytes cannot stand in for the next file's path.
///
/// The walk is bounded while it enumerates (`slua.tree-entries`,
/// `slua.tree-bytes`, `slua.source-file-bytes`) and is iterative, so a tree
/// that is not the pin cannot grow this task's memory, its entry list or its
/// stack before the check refuses it. A symlink or any other entry type is
/// refused: the pinned tree holds only files and directories, and one value
/// must cover every source route.
fn tree_fingerprint(root: &Path) -> Result<String, String> {
    let files = collect_files(root)?;
    let mut hasher = Sha256::new();
    for (relative, _len) in &files {
        let path = root.join(relative);
        let bytes = read_source_file(&path)?;
        hasher.update(relative.as_bytes());
        hasher.update([0]);
        hasher.update((bytes.len() as u64).to_le_bytes());
        hasher.update(Sha256::digest(&bytes));
    }
    let digest = hasher.finalize();
    let mut hex = String::with_capacity(digest.len() * 2);
    for byte in digest {
        hex.push_str(&format!("{byte:02x}"));
    }
    Ok(hex)
}

/// Read one file of the given tree, bounded by `slua.source-file-bytes` while
/// it is read and not only by the size the walk stat'ed: a file that grows
/// between the two is refused rather than read past the cap.
fn read_source_file(path: &Path) -> Result<Vec<u8>, String> {
    let file = fs::File::open(path)
        .map_err(|error| format!("could not open {}: {error}", path.display()))?;
    let mut bytes = Vec::new();
    let mut limited = file.take(SOURCE_FILE_MAX_BYTES + 1);
    limited
        .read_to_end(&mut bytes)
        .map_err(|error| format!("could not read {}: {error}", path.display()))?;
    if bytes.len() as u64 > SOURCE_FILE_MAX_BYTES {
        ferroan_diag::refuse(
            ferroan_diag::SLUA_SOURCE_FILE_BYTES,
            ferroan_diag::Kind::Hard,
            SOURCE_FILE_MAX_BYTES,
            bytes.len() as u64,
            "slua conformance source file",
        );
        return Err(format!(
            "{} is past the {SOURCE_FILE_MAX_BYTES} byte per-file limit {}; it is refused before its bytes are hashed",
            path.display(),
            ferroan_diag::SLUA_SOURCE_FILE_BYTES
        ));
    }
    Ok(bytes)
}

/// Every file of the tree as a sorted `(relative path, length)` list. The
/// entry count and the summed file lengths are checked while the walk
/// enumerates, so a tree that is not the pin is refused before its files are
/// read. The walk is iterative: the entry cap bounds the stack it would
/// otherwise need for a deeply nested tree.
fn collect_files(root: &Path) -> Result<Vec<(String, u64)>, String> {
    let mut files: Vec<(String, u64)> = Vec::new();
    let mut entries = 0u64;
    let mut total = 0u64;
    let mut pending = vec![String::new()];
    while let Some(prefix) = pending.pop() {
        let dir = root.join(&prefix);
        for entry in fs::read_dir(&dir)
            .map_err(|error| format!("could not read {}: {error}", dir.display()))?
        {
            let entry = entry.map_err(|error| {
                format!("could not read an entry of {}: {error}", dir.display())
            })?;
            entries += 1;
            if entries > TREE_MAX_ENTRIES {
                ferroan_diag::refuse(
                    ferroan_diag::SLUA_TREE_ENTRIES,
                    ferroan_diag::Kind::Hard,
                    TREE_MAX_ENTRIES,
                    entries,
                    "slua conformance source tree",
                );
                return Err(format!(
                    "the source tree holds more than {TREE_MAX_ENTRIES} entries, past the limit {}; the walk is refused before it reads further",
                    ferroan_diag::SLUA_TREE_ENTRIES
                ));
            }
            let name = entry
                .file_name()
                .into_string()
                .map_err(|name| format!("{} is not valid UTF-8", name.to_string_lossy()))?;
            if name == ".git" {
                continue;
            }
            let file_type = entry
                .file_type()
                .map_err(|error| format!("could not stat {}: {error}", entry.path().display()))?;
            if file_type.is_dir() {
                pending.push(format!("{prefix}{name}/"));
            } else if file_type.is_file() {
                let len = entry
                    .metadata()
                    .map_err(|error| format!("could not stat {}: {error}", entry.path().display()))?
                    .len();
                if len > SOURCE_FILE_MAX_BYTES {
                    ferroan_diag::refuse(
                        ferroan_diag::SLUA_SOURCE_FILE_BYTES,
                        ferroan_diag::Kind::Hard,
                        SOURCE_FILE_MAX_BYTES,
                        len,
                        "slua conformance source file",
                    );
                    return Err(format!(
                        "{} is {len} bytes, past the {SOURCE_FILE_MAX_BYTES} byte per-file limit {}; the walk is refused before it reads further",
                        entry.path().display(),
                        ferroan_diag::SLUA_SOURCE_FILE_BYTES
                    ));
                }
                total += len;
                if total > TREE_MAX_BYTES {
                    ferroan_diag::refuse(
                        ferroan_diag::SLUA_TREE_BYTES,
                        ferroan_diag::Kind::Hard,
                        TREE_MAX_BYTES,
                        total,
                        "slua conformance source tree",
                    );
                    return Err(format!(
                        "the source tree holds more than {TREE_MAX_BYTES} bytes of files, past the limit {}; the walk is refused before it reads further",
                        ferroan_diag::SLUA_TREE_BYTES
                    ));
                }
                files.push((format!("{prefix}{name}"), len));
            } else {
                return Err(format!(
                    "{} is not a file or a directory; the pinned tree holds neither links nor other entry types",
                    entry.path().display()
                ));
            }
        }
    }
    files.sort();
    Ok(files)
}

fn refresh(dir: &Path) -> Result<(), String> {
    if dir.exists() {
        fs::remove_dir_all(dir)
            .map_err(|error| format!("could not remove {}: {error}", dir.display()))?;
    }
    fs::create_dir_all(dir)
        .map_err(|error| format!("could not create {}: {error}", dir.display()))?;
    Ok(())
}

fn remove_file(path: &Path) -> Result<(), String> {
    match fs::remove_file(path) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(format!("could not remove {}: {error}", path.display())),
    }
}

/// Adds one member's declared size to the expanded sum. `entry.size()` is a
/// u64 the archive header declares, so the sum is checked with checked
/// arithmetic and not through the reader's own offset accounting: a declared
/// size that would carry the sum past `u64::MAX` is refused as past
/// `slua.expanded-bytes`, and the bound holds whatever the reader does with
/// its internals (Q293 first-pass review of the review fixes).
fn add_expanded_bytes(total: u64, size: u64) -> Result<u64, String> {
    match total.checked_add(size) {
        Some(sum) => Ok(sum),
        None => {
            ferroan_diag::refuse(
                ferroan_diag::SLUA_EXPANDED_BYTES,
                ferroan_diag::Kind::Hard,
                EXPANDED_MAX_BYTES,
                u64::MAX,
                "slua conformance source archive",
            );
            Err(format!(
                "the source archive's declared member sizes would wrap the expanded sum, past the {EXPANDED_MAX_BYTES} byte limit {}; it is refused before unpacking",
                ferroan_diag::SLUA_EXPANDED_BYTES
            ))
        }
    }
}

/// Count, type-check and size-check an archive before `tar` unpacks it
/// (Q293 review): the archive file itself, every member path, the entry
/// count and the total expanded bytes are bounded against `docs/LIMITS.md`,
/// every member must be a regular file or a directory, and a member past a
/// cap or naming a path outside the tree or holding another member type is
/// refused before it is written.
fn scan_archive(archive: &Path) -> Result<(), String> {
    let file = fs::File::open(archive)
        .map_err(|error| format!("could not open {}: {error}", archive.display()))?;
    let len = file
        .metadata()
        .map_err(|error| format!("could not stat {}: {error}", archive.display()))?
        .len();
    if len > ARCHIVE_MAX_BYTES {
        ferroan_diag::refuse(
            ferroan_diag::SLUA_ARCHIVE_BYTES,
            ferroan_diag::Kind::Hard,
            ARCHIVE_MAX_BYTES,
            len,
            "slua conformance source archive",
        );
        return Err(format!(
            "the source archive is {len} bytes, past the {ARCHIVE_MAX_BYTES} byte limit {}; it is refused before unpacking",
            ferroan_diag::SLUA_ARCHIVE_BYTES
        ));
    }
    let reader: Box<dyn std::io::Read> = if is_gzip(archive)? {
        Box::new(flate2::read::GzDecoder::new(file))
    } else {
        Box::new(file)
    };
    let mut packed = tar::Archive::new(reader);
    let entries = packed
        .entries()
        .map_err(|error| format!("could not read the archive listing: {error}"))?;
    let mut count = 0u64;
    let mut total = 0u64;
    for entry in entries {
        let mut entry =
            entry.map_err(|error| format!("could not read an archive entry: {error}"))?;
        count += 1;
        if count > ARCHIVE_MAX_ENTRIES {
            ferroan_diag::refuse(
                ferroan_diag::SLUA_ARCHIVE_ENTRIES,
                ferroan_diag::Kind::Hard,
                ARCHIVE_MAX_ENTRIES,
                count,
                "slua conformance source archive",
            );
            return Err(format!(
                "the source archive holds {count} entries, past the {ARCHIVE_MAX_ENTRIES} entry limit {}; it is refused before unpacking",
                ferroan_diag::SLUA_ARCHIVE_ENTRIES
            ));
        }
        let path = entry
            .path()
            .map_err(|error| format!("could not read an archive entry path: {error}"))?
            .into_owned();
        if path.is_absolute()
            || path.components().any(|component| {
                matches!(
                    component,
                    Component::Prefix(_) | Component::RootDir | Component::ParentDir
                )
            })
        {
            return Err(format!(
                "the source archive holds the member {} outside the tree; it is refused",
                path.display()
            ));
        }
        // Only members the unpack can write as tree members are accepted:
        // regular files, directories, and the archive-level extended header
        // member. The unpack is the system `tar`, which writes a later
        // member through an earlier symlink or hard link member, so a link
        // whose target the path check above cannot see — an absolute target,
        // or a `..` step in the link name — reaches outside the tree even
        // when every member path is inside it, and the fingerprint check
        // runs only after the bytes are written (Q293 first-pass review of
        // the review fixes). The extended header member (`XGlobalHeader`,
        // typeflag `g`, named `pax_global_header` in a GitHub archive) is
        // not a member `tar` writes: the system `tar` applies its records
        // to the following entries and materialises nothing for it — the
        // pinned archive carries the pin as its `comment` — and tar-rs
        // yields it instead of consuming it the way it consumes GNU long
        // names and PAX local headers, so the download route of the pinned
        // archive would otherwise be refused by this very rule (found by
        // the full run, which extracts the real archive). Every other type
        // — a link, a device, a FIFO, a continuous or sparse file — is
        // refused: the pinned tree and a git archive of it hold none, and
        // an unknown type fails closed.
        let entry_type = entry.header().entry_type();
        if !matches!(
            entry_type,
            tar::EntryType::Regular | tar::EntryType::Directory | tar::EntryType::XGlobalHeader
        ) {
            return Err(format!(
                "the source archive holds the member {} as {:?}, and only regular files, directories and the extended header member are accepted; it is refused",
                path.display(),
                entry_type
            ));
        }
        // The sum is checked here and not through the reader's own offset
        // accounting: `entry.size()` is a u64 the archive header declares,
        // and a bound this crate owns must hold whatever the reader does
        // with its internals. A declared size that would carry the sum past
        // `u64::MAX` is refused as past `slua.expanded-bytes`, so the bound
        // never depends on tar-rs's offset invariant (Q293 first-pass review
        // of the review fixes). With the locked tar 0.4.46 the reader
        // refuses such an entry during iteration first (`size overflow`),
        // which is the other arm of the same structured refusal; the check
        // itself is pinned by `the_expanded_sum_is_checked_not_wrapped`.
        total = add_expanded_bytes(total, entry.size())?;
        if total > EXPANDED_MAX_BYTES {
            ferroan_diag::refuse(
                ferroan_diag::SLUA_EXPANDED_BYTES,
                ferroan_diag::Kind::Hard,
                EXPANDED_MAX_BYTES,
                total,
                "slua conformance source archive",
            );
            return Err(format!(
                "the source archive would expand to {total} bytes, past the {EXPANDED_MAX_BYTES} byte limit {}; it is refused before unpacking",
                ferroan_diag::SLUA_EXPANDED_BYTES
            ));
        }
        // The extended header member's records are read and checked here,
        // before `tar` runs: the unpack applies a global record to the
        // members that follow it, so a record the scan does not read can
        // move a member the path and type rules already accepted (Q293
        // self-review of the extended-header acceptance).
        if entry_type == tar::EntryType::XGlobalHeader {
            let declared = entry.size();
            validate_global_header(&mut entry, declared)?;
        }
    }
    Ok(())
}

/// Read an archive-level extended header member's records and accept it
/// only when every record is one the scan can prove inert (Q293
/// self-review of the extended-header acceptance). The system `tar`
/// applies a global record to the members that follow it: GNU tar 1.35 on
/// the build host renames a following member under a global `path` record
/// and retargets a following link under a global `linkpath` record
/// (observed 2026-12-08; bsdtar refuses both attributes instead, and the
/// host's behavior is exactly what this scan must not lean on). A record
/// the scan does not read can therefore move bytes the path and type
/// rules already accepted to a place the scan never saw, and the
/// fingerprint check runs only after the bytes are written.
///
/// The header is read through `slua.global-header-bytes` before it is
/// buffered, and its records are parsed in the locked reader's own
/// convention — tar-rs 0.4.46's `PaxExtensions`, which the real GitHub
/// archive also follows: each record is a decimal length covering the
/// whole record, then `key=value`, then a newline. A record is accepted
/// only under the `comment` key, the one record the pinned archive's
/// header carries; a `path` or `linkpath` record, an unknown key, a
/// length that disagrees with the record, a blank line inside the record
/// block or a header past its bound is refused before `tar` runs. An
/// empty record block carries no record and applies nothing, and is
/// accepted.
fn validate_global_header<R: Read>(
    entry: &mut tar::Entry<'_, R>,
    declared: u64,
) -> Result<(), String> {
    let mut content = Vec::new();
    entry
        .by_ref()
        .take(GLOBAL_HEADER_MAX_BYTES + 1)
        .read_to_end(&mut content)
        .map_err(|error| format!("could not read the extended header member's records: {error}"))?;
    if content.len() as u64 > GLOBAL_HEADER_MAX_BYTES {
        ferroan_diag::refuse(
            ferroan_diag::SLUA_GLOBAL_HEADER_BYTES,
            ferroan_diag::Kind::Hard,
            GLOBAL_HEADER_MAX_BYTES,
            content.len() as u64,
            "slua conformance source archive",
        );
        return Err(format!(
            "the source archive's extended header member holds more than the {GLOBAL_HEADER_MAX_BYTES} byte limit {}; it is refused before unpacking",
            ferroan_diag::SLUA_GLOBAL_HEADER_BYTES
        ));
    }
    if content.len() as u64 != declared {
        return Err(format!(
            "the source archive's extended header member declares {declared} bytes of records but the archive holds {} of them; it is refused before unpacking",
            content.len()
        ));
    }
    if content.is_empty() {
        return Ok(());
    }
    let records = content
        .strip_suffix(b"\n")
        .ok_or_else(|| "the source archive's extended header does not end its record block with a newline; it is refused".to_string())?;
    for line in records.split(|byte| *byte == b'\n') {
        if line.is_empty() {
            return Err(
                "the source archive's extended header holds a blank record line; it is refused"
                    .to_string(),
            );
        }
        let space = line
            .iter()
            .position(|byte| *byte == b' ')
            .ok_or_else(|| "the source archive's extended header holds a record without a length field; it is refused".to_string())?;
        let reported: usize = str::from_utf8(&line[..space])
            .map_err(|_| "the source archive's extended header holds a record whose length field is not text; it is refused".to_string())?
            .parse()
            .map_err(|_| "the source archive's extended header holds a record whose length field is not a decimal number; it is refused".to_string())?;
        if reported != line.len() + 1 {
            return Err(format!(
                "the source archive's extended header holds a record whose length field ({reported}) disagrees with the record itself ({} bytes); it is refused",
                line.len() + 1
            ));
        }
        let record = &line[space + 1..];
        let equals = record
            .iter()
            .position(|byte| *byte == b'=')
            .ok_or_else(|| "the source archive's extended header holds a record without a key=value pair; it is refused".to_string())?;
        let key = str::from_utf8(&record[..equals])
            .map_err(|_| "the source archive's extended header holds a record whose key is not text; it is refused".to_string())?;
        if key != "comment" {
            return Err(format!(
                "the source archive's extended header holds the record key {key}, and only the comment record — the one the pinned archive carries — is accepted; it is refused before tar runs, because the unpack applies a global record to the members that follow it"
            ));
        }
    }
    Ok(())
}

/// Unpack an archive into `dest`, flattening a single top-level directory.
fn extract(archive: &Path, dest: &Path) -> Result<(), String> {
    scan_archive(archive)?;
    let stage = dest.with_file_name("stage");
    if stage.exists() {
        fs::remove_dir_all(&stage)
            .map_err(|error| format!("could not clear {}: {error}", stage.display()))?;
    }
    // The acquisition routes create `dest` before they call this, and a
    // rename onto an existing directory fails on Windows, where the rename
    // cannot replace a directory; clear it here so the rename below lands
    // on a path that does not exist (Q293 first-pass review).
    if dest.exists() {
        fs::remove_dir_all(dest)
            .map_err(|error| format!("could not clear {}: {error}", dest.display()))?;
    }
    fs::create_dir_all(&stage)
        .map_err(|error| format!("could not create {}: {error}", stage.display()))?;
    let mut cmd = Command::new("tar");
    if is_gzip(archive)? {
        cmd.arg("-xzf");
    } else {
        cmd.arg("-xf");
    }
    cmd.arg(archive).arg("-C").arg(&stage);
    let status = cmd
        .status()
        .map_err(|error| format!("could not run tar: {error}"))?;
    if !status.success() {
        return Err(format!("tar exited {status}"));
    }
    let mut entries = Vec::new();
    for entry in fs::read_dir(&stage)
        .map_err(|error| format!("could not read {}: {error}", stage.display()))?
    {
        let entry = entry.map_err(|error| format!("could not read an archive entry: {error}"))?;
        entries.push(entry.path());
    }
    if entries.len() == 1 && entries[0].is_dir() {
        fs::rename(&entries[0], dest)
            .map_err(|error| format!("could not move the sources: {error}"))?;
        let _ = fs::remove_dir_all(&stage);
    } else {
        fs::rename(&stage, dest).map_err(|error| format!("could not move the sources: {error}"))?;
    }
    if !dest.join("CMakeLists.txt").is_file() {
        return Err(
            "the archive did not contain the SLua sources (CMakeLists.txt was missing)".to_string(),
        );
    }
    Ok(())
}

fn is_gzip(path: &Path) -> Result<bool, String> {
    let mut file = fs::File::open(path)
        .map_err(|error| format!("could not open {}: {error}", path.display()))?;
    let mut magic = [0u8; 2];
    match file.read(&mut magic) {
        Ok(2) => Ok(magic == [0x1f, 0x8b]),
        Ok(_) => Ok(false),
        Err(error) => Err(format!("could not read {}: {error}", path.display())),
    }
}

/// The CMake flags of the primary run: the tree's own defaults for the
/// doctest (see the module comment), as the tree's CI builds this target.
fn default_flags() -> Vec<String> {
    vec![
        "-DCMAKE_BUILD_TYPE=Release",
        "-DCMAKE_POSITION_INDEPENDENT_CODE=ON",
        "-DLUAU_BUILD_CLI=OFF",
        "-DLUAU_BUILD_TESTS=ON",
        "-DLUAU_BUILD_WEB=OFF",
        "-DLUAU_WERROR=OFF",
        "-DTAILSLIDE_SKIP_GEN=ON",
        "-DTAILSLIDE_BUILD_CLI=OFF",
    ]
    .into_iter()
    .map(str::to_owned)
    .collect()
}

/// True on a Windows MSVC host, the only Windows host the engine build
/// configures with `cl`, `LUAU_EXTERN_C=OFF` and `/DLUA_USE_LONGJMP=1`
/// (`crates/ferroan-scripting/build.rs` `host_layout`, the
/// `("windows", "msvc")` arm). A Windows GNU host falls in that build's
/// `("windows", _)` arm and takes `LUAU_EXTERN_C=ON` like every other host.
///
/// This task configures and runs CMake on the host it is built for, so the
/// compile-time target environment is the distinction that applies here; the
/// engine build reads the same two values from its build-script environment.
fn windows_msvc() -> bool {
    cfg!(all(target_os = "windows", target_env = "msvc"))
}

/// The flags the linked run adds to the primary set: the error-mode options
/// the scripting build passes for the engine (D151). On a Windows MSVC host
/// the engine build configures MSVC with `LUA_USE_LONGJMP=1` and
/// `LUAU_EXTERN_C=OFF`; every other host, Windows GNU included, gets
/// `LUAU_EXTERN_C=ON`, which PUBLIC-defines `LUA_USE_LONGJMP=1` on
/// `Luau.VM` (`CMakeLists.txt` 254–257 of the pin). Forcing the MSVC option
/// set on a GNU-only Windows host would ask CMake for a compiler that host
/// does not have, and with both compilers installed it would check a
/// configuration the engine build never produces (Q293 review).
fn linked_flags() -> Vec<String> {
    let mut flags = default_flags();
    if windows_msvc() {
        flags.extend(
            [
                "-DCMAKE_C_COMPILER=cl",
                "-DCMAKE_CXX_COMPILER=cl",
                "-DLUAU_EXTERN_C=OFF",
                "-DCMAKE_CXX_FLAGS_INIT=/DLUA_USE_LONGJMP=1",
            ]
            .into_iter()
            .map(str::to_owned),
        );
    } else {
        flags.push("-DLUAU_EXTERN_C=ON".to_owned());
    }
    flags
}

/// The CMake generator: Ninja on Windows, as the engine build requires it;
/// Ninja elsewhere when it is installed and `CMAKE_GENERATOR` is unset;
/// otherwise CMake's default. A multi-config default is built in Release.
fn generator() -> Option<&'static str> {
    if env::consts::OS == "windows" {
        return Some("Ninja");
    }
    if env::var_os("CMAKE_GENERATOR").is_some() {
        return None;
    }
    if runs_with_version("ninja") {
        return Some("Ninja");
    }
    None
}

/// True when `program --version` starts and exits zero. The availability
/// check is a version query and never the program's default build in the
/// caller's directory (Q293 review); the engine build probes Ninja the same
/// way (`build.rs`).
fn runs_with_version(program: &str) -> bool {
    Command::new(program)
        .arg("--version")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .is_ok_and(|status| status.success())
}

fn configure_and_build(src: &Path, build: &Path, flags: &[String]) -> Result<(), String> {
    let jobs = std::thread::available_parallelism()
        .map(|n| n.get().to_string())
        .unwrap_or_else(|_| "1".to_string());
    // The marker names the generator CMake will actually use: `generator()`
    // is `None` both when `CMAKE_GENERATOR` names one and when CMake's own
    // default applies, so the environment value belongs in the marker too or
    // two different configurations share one cache (Q293 review follow-up).
    let marker = format!(
        "{:?}\n{}\n{}\n{}",
        generator(),
        env::var("CMAKE_GENERATOR").unwrap_or_default(),
        src.display(),
        flags.join("\n")
    );
    let marker_path = build.join(".ferroan-slua-conformance");
    let recorded = fs::read_to_string(&marker_path).ok();
    if recorded.as_deref() != Some(marker.as_str()) && build.exists() {
        // A different source tree, generator or flag set: start clean rather
        // than mix two configurations in one cache.
        fs::remove_dir_all(build)
            .map_err(|error| format!("could not remove {}: {error}", build.display()))?;
    }
    let mut configure = Command::new("cmake");
    configure.args(flags);
    if let Some(generator) = generator() {
        configure.arg("-G").arg(generator);
    }
    configure.arg("-S").arg(src).arg("-B").arg(build);
    println!("$ cmake configure {}", build.display());
    let status = configure
        .status()
        .map_err(|error| format!("could not run cmake: {error}"))?;
    if !status.success() {
        let _ = remove_file(&marker_path);
        return Err(format!("cmake configure exited {status}"));
    }
    fs::write(&marker_path, &marker)
        .map_err(|error| format!("could not write {}: {error}", marker_path.display()))?;
    println!(
        "$ cmake --build {} --target {TARGET} --parallel {jobs}",
        build.display()
    );
    let status = Command::new("cmake")
        .arg("--build")
        .arg(build)
        .arg("--target")
        .arg(TARGET)
        .arg("--config")
        .arg("Release")
        .arg("--parallel")
        .arg(&jobs)
        .status()
        .map_err(|error| format!("could not run cmake: {error}"))?;
    if !status.success() {
        return Err(format!("cmake build of {TARGET} exited {status}"));
    }
    Ok(())
}

/// The linked run's reported result: the lines this task prints for it, and
/// what the linked configuration produced.
struct LinkedRun {
    lines: Vec<String>,
    outcome: LinkedOutcome,
}

/// What the linked configuration produced. The tree-default verdict is the
/// row's subject and decides the doctest-as-shipped result; `Failed` and
/// `Uncaptured` are the two outcomes here that also fail the command, because
/// the row tests the build P4.1b links — `Failed` when the run reported and
/// the decision's accepted set does not cover it, `Uncaptured` when the run
/// could not be reported at all. `Unavailable` is the one that stays
/// evidence, and `linked_stopped` is what keeps it to the stage that earns
/// it: an artifact this host could not produce (`linked_report`).
#[derive(Debug)]
enum LinkedOutcome {
    /// The unchanged doctest ran under the linked error mode and exited zero.
    Passed,
    /// The unchanged doctest ran under the linked error mode and failed only
    /// in the cases `LINKED_FAILURE_DECISION` accepts, and every one of them
    /// failed: the reported evidence at this pin (docs/found/Q293.md).
    Accepted,
    /// The unchanged doctest ran under the linked error mode and failed in a
    /// case the decision does not accept, or an accepted case did not fail,
    /// or a truncated scan could not tell. The lines name which, and the
    /// command fails: a linked regression the decision does not cover must
    /// not ship as display text.
    Failed,
    /// The linked artifact was produced on this host and its run could not be
    /// reported: it did not start, ran past the wall clock, overran the output
    /// cap, or could not be captured or decoded. The lines carry the reason,
    /// and the command fails — the tree-default run fails the command on the
    /// same error from the same `run_one`, and a run of an artifact this host
    /// did produce is not a configuration it lacks.
    Uncaptured,
    /// The linked artifact could not be produced on this host: configure,
    /// build or binary search. The lines carry the reason, and the reported
    /// evidence is absent. A configuration this host does not have says
    /// nothing about the tree, so this is the one linked stop that stays
    /// evidence (`linked_stopped`).
    Unavailable,
}

/// The same unchanged sources, built and run once under the linked error
/// mode the engine build selects for this target (Q293 review). The result
/// sits beside the tree-default verdict, and the two stages at which the
/// linked side can stop before the run is reported are reported differently,
/// because the row tests the build P4.1b links. An artifact this host could
/// not produce is absent evidence with its reason and never an error: a
/// configuration this host does not have must not decide the exit code
/// (self-review of the first-pass fix, 2026-12-08). A run of an artifact this
/// host *did* produce, which then could not be reported, is `Uncaptured` and
/// fails the command, the way the tree-default run fails on the same error
/// from the same `run_one` (Q293 self-review, check 7 of the second round). A
/// run that completes and fails is not an error *here* either — this function
/// returns the lines and the outcome, and `linked_report` is what turns an
/// outcome the decision does not cover into the command's error — because the
/// shipped doctest tests the exception-mode behaviour the tree ships with and
/// does not pass under the longjmp error mode at this pin. The three cases
/// that failure consists of are the ones `LINKED_FAILURE_DECISION` accepts as
/// upstream failures of the pinned engine, and this function names each one
/// the run reports, any case the decision does not accept, and any accepted
/// case the run did not report.
fn linked_run(src: &Path, scratch: &Path) -> LinkedRun {
    let build = scratch.join("build-linked");
    let mode = if windows_msvc() {
        "LUAU_EXTERN_C=OFF with LUA_USE_LONGJMP=1, the engine build's MSVC options"
    } else {
        "LUAU_EXTERN_C=ON, as the engine build configures this target"
    };
    let mut lines = vec![
        format!("the engine's error mode ({mode})"),
        format!("build: {} ({TARGET}, out of source)", build.display()),
    ];
    let binary = match configure_and_build(src, &build, &linked_flags())
        .and_then(|()| find_binary(&build))
    {
        Ok(binary) => binary,
        Err(reason) => {
            let (stopped, outcome) = linked_stopped(LinkedStage::Build, &reason);
            lines.extend(stopped);
            return LinkedRun { lines, outcome };
        }
    };
    let report = match linked_run_report(&binary, scratch) {
        Ok(report) => report,
        Err((stopped, outcome)) => {
            lines.extend(stopped);
            return LinkedRun { lines, outcome };
        }
    };
    let passed = report.status.success();
    if passed {
        lines.push("the unchanged doctest passed there: exit 0".to_string());
    } else {
        lines.push(format!(
            "the unchanged doctest did not pass there: {}",
            report.status
        ));
    }
    lines.extend(summary_lines(&report));
    // The marking the decision rests on: exactly the cases it accepts are
    // expected, and every other side of that statement is named rather than
    // absorbed (maintainer, 17 December 2026).
    let (marked, outcome) = mark_linked_failures(&report.stdout, passed);
    lines.extend(marked);
    if !passed {
        lines.extend(failure_excerpt(&report.stdout, &src.display().to_string()));
    }
    lines.push(format!(
        "full output: {}",
        scratch.join("linked.stdout.txt").display()
    ));
    LinkedRun { lines, outcome }
}

/// The two stages at which the linked side can stop before a run is reported.
#[derive(Debug)]
enum LinkedStage {
    /// `configure_and_build` or `find_binary` failed: the artifact does not
    /// exist on this host.
    Build,
    /// `run_one` failed on a binary that was found: the artifact exists and
    /// the run could not be reported.
    Run,
}

/// The lines and the outcome the command reports for one linked stop.
///
/// The two stages are not the same fact. An artifact this host could not
/// produce says nothing about the tree, so it is absent evidence and the
/// command stands on its tree-default verdict; a run of an artifact this host
/// did produce, which then could not be reported, is the row's own failure,
/// because the tree-default run fails the command on the same error from the
/// same `run_one` (Q293 self-review, check 7 of the second round). Folding
/// both into one outcome let a linked hang, an output overrun or an
/// undecodable capture exit 0, which is the hole the decision's accepted set
/// was written to close.
fn linked_stopped(stage: LinkedStage, reason: &str) -> (Vec<String>, LinkedOutcome) {
    match stage {
        LinkedStage::Build => (
            vec![
                format!("the linked build could not be produced: {reason}"),
                "the reported evidence is absent; the tree-default verdict stands".to_string(),
            ],
            LinkedOutcome::Unavailable,
        ),
        LinkedStage::Run => (
            vec![
                format!("the linked run could not be reported: {reason}"),
                "a run this host produced and could not report is not evidence the decision accepts, so the command fails".to_string(),
            ],
            LinkedOutcome::Uncaptured,
        ),
    }
}

/// The linked run, started and reported. `Err` carries the lines and the
/// outcome for a run that could not be reported — it did not start, ran past
/// the wall clock, overran the output cap, or could not be captured or
/// decoded — and that outcome fails the command (`linked_report`). It is a
/// function of its own so a test can drive a real `run_one` failure into it:
/// reaching the run stage through `linked_run` needs a CMake configure this
/// repository does not require of its hosts.
fn linked_run_report(
    binary: &Path,
    scratch: &Path,
) -> Result<RunReport, (Vec<String>, LinkedOutcome)> {
    run_one(binary, &[], scratch, "linked", RUN_TIMEOUT)
        .map_err(|reason| linked_stopped(LinkedStage::Run, &reason))
}

/// The decision's marking of one linked run: the lines the report adds for
/// it, and the outcome its tally produces. `stdout` is the run's captured
/// output and `passed` its own exit status, as `linked_run` reads them. The
/// lines name each accepted case beside the decision file, each case the
/// decision does not accept, each accepted case the run did not report, and
/// the scan's bound when it bit.
///
/// The outcome reaches the command's exit code through `linked_report`: a run
/// that reported and failed only in the decision's cases stays evidence, and
/// any other side of that statement fails the command.
fn mark_linked_failures(stdout: &str, passed: bool) -> (Vec<String>, LinkedOutcome) {
    let failed = failed_linked_cases(stdout);
    let split = split_linked_failures(&failed);
    let mut lines = Vec::new();
    if failed.truncated() {
        lines.push(format!(
            "the scan kept the first {} failed-case names of the {} failure blocks this run wrote, so the list below is not exhaustive",
            FAILED_CASE_CAP, failed.blocks
        ));
    }
    for name in &split.accepted {
        lines.push(format!(
            "expected failure, accepted upstream ({LINKED_FAILURE_DECISION}): {name}"
        ));
    }
    for name in &split.unexpected {
        lines.push(format!("not accepted by {LINKED_FAILURE_DECISION}: {name}"));
    }
    for name in &split.missing {
        lines.push(format!(
            "{LINKED_FAILURE_DECISION} expects {name} to fail; this run did not report it"
        ));
    }
    if passed {
        if split.accepted.is_empty() && !failed.truncated() {
            lines.push(format!(
                "this run wrote no failure block, so none of the {} cases {} accepts failed there; the decision records them as failing at the pin",
                EXPECTED_LINKED_FAILURES.len(),
                LINKED_FAILURE_DECISION
            ));
        }
        return (lines, LinkedOutcome::Passed);
    }
    let outcome = if split.unexpected.is_empty()
        && split.missing.is_empty()
        && !split.accepted.is_empty()
        && !failed.truncated()
    {
        LinkedOutcome::Accepted
    } else {
        LinkedOutcome::Failed
    };
    (lines, outcome)
}

/// The one `Luau.Conformance` binary under the build directory.
fn find_binary(build: &Path) -> Result<PathBuf, String> {
    let exe = format!("{TARGET}.exe");
    let mut found = Vec::new();
    walk(build, &mut found, &|path| {
        path.is_file()
            && path
                .file_name()
                .and_then(|name| name.to_str())
                .is_some_and(|name| name == TARGET || name == exe.as_str())
    })?;
    if found.len() == 1 {
        return Ok(found.remove(0));
    }
    Err(format!(
        "expected one {TARGET} binary under {}, found {}",
        build.display(),
        found.len()
    ))
}

fn walk(dir: &Path, found: &mut Vec<PathBuf>, pred: &dyn Fn(&Path) -> bool) -> Result<(), String> {
    if !dir.exists() {
        return Ok(());
    }
    for entry in
        fs::read_dir(dir).map_err(|error| format!("could not read {}: {error}", dir.display()))?
    {
        let entry = entry.map_err(|error| format!("could not read a build file: {error}"))?;
        let path = entry.path();
        if path.is_dir() {
            walk(&path, found, pred)?;
        } else if pred(&path) {
            found.push(path);
        }
    }
    Ok(())
}

struct RunReport {
    status: ExitStatus,
    stdout: String,
}

/// The case list the binary reports for itself (`--list_content`). The
/// reporter writes a header line, one case name per line between the
/// separators, and a trailing count line; the names and the count must
/// agree.
fn list_cases(binary: &Path, scratch: &Path) -> Result<Vec<String>, String> {
    let report = run_one(binary, &["--list_content"], scratch, "list", QUERY_TIMEOUT)?;
    if !report.status.success() {
        return Err(format!(
            "{} --list_content exited {}; see {}",
            binary.display(),
            report.status,
            scratch.join("list.stderr.txt").display()
        ));
    }
    parse_case_list(&report.stdout)
}

/// The case names out of a `--list_content` capture. The capture is outside
/// input bounded only by `slua.output-bytes`, and a list of short lines turns
/// that many bytes into that many `String`s, so the scan counts the names it
/// collects and refuses past `LIST_MAX_ENTRIES` through `slua.list-entries`
/// rather than growing with the stream — the same class the failure excerpt's
/// tail and the reported summary were bounded for (Q293 self-review). A list
/// past the cap is a refusal and not a truncation, because the count below
/// compares the names against the binary's own case count and a truncated
/// list would fail that comparison for the wrong reason.
fn parse_case_list(stdout: &str) -> Result<Vec<String>, String> {
    let mut listed = Vec::new();
    let mut seen = 0u64;
    let mut count = None;
    let mut in_list = false;
    for line in stdout.lines() {
        let trimmed = line.trim();
        if trimmed.starts_with("====") {
            in_list = true;
            continue;
        }
        if let Some(rest) =
            trimmed.strip_prefix("[doctest] unskipped test cases passing the current filters:")
        {
            count = rest.trim().parse::<usize>().ok();
            in_list = false;
            continue;
        }
        if in_list && !trimmed.is_empty() {
            seen += 1;
            if seen > LIST_MAX_ENTRIES {
                ferroan_diag::refuse(
                    ferroan_diag::SLUA_LIST_ENTRIES,
                    ferroan_diag::Kind::Hard,
                    LIST_MAX_ENTRIES,
                    seen,
                    "slua conformance case list",
                );
                return Err(format!(
                    "the case list names more than {LIST_MAX_ENTRIES} cases, past the limit {}; the name past the bound is refused before it is kept",
                    ferroan_diag::SLUA_LIST_ENTRIES
                ));
            }
            listed.push(trimmed.to_string());
        }
    }
    let count = count.ok_or_else(|| "the case list has no trailing count line".to_string())?;
    if count != listed.len() {
        return Err(format!(
            "the case list counts {count} cases but names {}",
            listed.len()
        ));
    }
    if listed.is_empty() {
        return Err("the case list is empty".to_string());
    }
    Ok(listed)
}

/// Why a run stopped.
#[derive(Clone, Debug, PartialEq)]
enum Stop {
    /// The child exited; the carried status is the run's.
    Exited(ExitStatus),
    /// The run passed its wall-clock cap.
    Timeout,
    /// A captured stream passed `slua.output-bytes` while being consumed.
    Overrun,
    /// A captured stream could not be read or written.
    Capture,
    /// Waiting for the child failed.
    Wait(String),
}

/// The stop reason after the readers are joined. A capture failure outranks
/// the exit, and the exit does not hide an overrun the readers recorded: a
/// child that wrote past the output limit and exited before a poll noticed
/// it still owes the refusal the `slua.output-bytes` row in LIMITS.md
/// promises, so the cap is reported on every exit path (Q293 first-pass
/// review).
fn stop_after_readers(stop: &Stop, capture_failed: bool, consumed: u64) -> Stop {
    if capture_failed && matches!(stop, Stop::Exited(_)) {
        return Stop::Capture;
    }
    if matches!(stop, Stop::Exited(_)) && consumed > OUTPUT_MAX_BYTES {
        return Stop::Overrun;
    }
    stop.clone()
}

/// One run of the doctest binary, its output in files under `scratch`.
///
/// Neither stream is handed to the child as a file descriptor: both are read
/// through `consume_capped` as the child writes them, so the byte cap is
/// enforced while the bytes arrive and neither output file can grow past
/// `slua.output-bytes`, and a child that exits between two polls is still
/// caught because its streams are drained to the end (Q293 review). A reader
/// that passes the cap raises `overrun`; the run is stopped by handle while
/// the child runs, and an exit does not hide the overrun —
/// `stop_after_readers` turns that exit into the overrun, so the cap is
/// reported on every exit path (Q293 first-pass review). The two readers are
/// scoped threads joined before this function returns, so no thread outlives
/// the run.
fn run_one(
    binary: &Path,
    args: &[&str],
    scratch: &Path,
    tag: &str,
    cap: Duration,
) -> Result<RunReport, String> {
    let stdout_path = scratch.join(format!("{tag}.stdout.txt"));
    let stderr_path = scratch.join(format!("{tag}.stderr.txt"));
    let out_file = fs::File::create(&stdout_path)
        .map_err(|error| format!("could not create {}: {error}", stdout_path.display()))?;
    let err_file = fs::File::create(&stderr_path)
        .map_err(|error| format!("could not create {}: {error}", stderr_path.display()))?;
    let mut child = Command::new(binary)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|error| format!("could not start {}: {error}", binary.display()))?;
    let stdout = child
        .stdout
        .take()
        .ok_or_else(|| format!("{} started without a stdout pipe", binary.display()))?;
    let stderr = child
        .stderr
        .take()
        .ok_or_else(|| format!("{} started without a stderr pipe", binary.display()))?;
    // The larger of the two streams' consumed bytes, so the refusal reads
    // out what the child actually wrote rather than a fixed number.
    let consumed = AtomicU64::new(0);
    let failed = AtomicBool::new(false);
    let start = Instant::now();
    let mut stop = Stop::Capture;
    std::thread::scope(|scope| {
        let mut readers = Vec::new();
        // The counters are borrowed, so both readers can raise them while the
        // pipes and files they own are moved in.
        let consumed_ref = &consumed;
        let failed_ref = &failed;
        readers.push(scope.spawn(move || {
            consume_capped(stdout, out_file, consumed_ref, failed_ref, OUTPUT_MAX_BYTES)
        }));
        readers.push(scope.spawn(move || {
            consume_capped(stderr, err_file, consumed_ref, failed_ref, OUTPUT_MAX_BYTES)
        }));
        loop {
            match child.try_wait() {
                Ok(Some(status)) => {
                    stop = Stop::Exited(status);
                    break;
                }
                Ok(None) => {
                    if start.elapsed() > cap {
                        // The child is this process's own; stop it by handle.
                        let _ = child.kill();
                        let _ = child.wait();
                        stop = Stop::Timeout;
                        break;
                    }
                    if consumed.load(Ordering::Relaxed) > OUTPUT_MAX_BYTES
                        || failed.load(Ordering::Relaxed)
                    {
                        let _ = child.kill();
                        let _ = child.wait();
                        stop = if failed.load(Ordering::Relaxed) {
                            Stop::Capture
                        } else {
                            Stop::Overrun
                        };
                        break;
                    }
                    std::thread::sleep(Duration::from_millis(20));
                }
                Err(error) => {
                    let _ = child.kill();
                    let _ = child.wait();
                    stop = Stop::Wait(format!("could not wait for {}: {error}", binary.display()));
                    break;
                }
            }
        }
        // The child has exited or been stopped, so both pipes are closed and
        // both readers finish; joining them here is what drains the last
        // bytes a child that exited between two polls wrote.
        let mut capture_failed = failed.load(Ordering::Relaxed);
        for reader in readers {
            if reader.join().is_err() {
                capture_failed = true;
            }
        }
        // The exit does not hide an overrun the readers recorded, and a
        // capture failure outranks the exit (Q293 first-pass review).
        stop = stop_after_readers(&stop, capture_failed, consumed.load(Ordering::Relaxed));
    });
    match stop {
        Stop::Exited(status) => Ok(RunReport {
            status,
            stdout: read_capped(&stdout_path)?,
        }),
        Stop::Timeout => Err(format!(
            "{} ran past {} seconds; it was stopped. See {}",
            binary.display(),
            cap.as_secs(),
            stdout_path.display()
        )),
        Stop::Overrun => {
            let observed = consumed.load(Ordering::Relaxed);
            ferroan_diag::refuse(
                ferroan_diag::SLUA_OUTPUT_BYTES,
                ferroan_diag::Kind::Hard,
                OUTPUT_MAX_BYTES,
                observed,
                "slua conformance run output",
            );
            Err(format!(
                "{} wrote past the {OUTPUT_MAX_BYTES} byte output limit {} with {observed} bytes consumed; the run stopped at the cap. See {}",
                binary.display(),
                ferroan_diag::SLUA_OUTPUT_BYTES,
                stdout_path.display()
            ))
        }
        Stop::Capture => Err(format!(
            "could not capture the output of {}; see {} and {}",
            binary.display(),
            stdout_path.display(),
            stderr_path.display()
        )),
        Stop::Wait(text) => Err(text),
    }
}

/// Copy one captured stream into its file until the child closes it, stopping
/// at `limit` bytes (`slua.output-bytes` in a run): the bytes past the cap are
/// never written, and the stream's consumed count is folded into `consumed` so
/// the caller stops the child and reads out what it wrote. A read or write
/// error raises `failed` instead. Neither flag is set on the normal path.
fn consume_capped<R: Read>(
    mut pipe: R,
    mut file: fs::File,
    consumed: &AtomicU64,
    failed: &AtomicBool,
    limit: u64,
) {
    let mut buffer = [0u8; 8192];
    let mut total: u64 = 0;
    loop {
        let read = match pipe.read(&mut buffer) {
            Ok(0) => return,
            Ok(read) => read,
            Err(error) if error.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(_) => {
                failed.store(true, Ordering::Relaxed);
                return;
            }
        };
        total += read as u64;
        consumed.fetch_max(total, Ordering::Relaxed);
        if total > limit {
            return;
        }
        if file.write_all(&buffer[..read]).is_err() {
            failed.store(true, Ordering::Relaxed);
            return;
        }
    }
}

/// Read a captured file into memory, checking its length first
/// (`slua.output-bytes`): a file past the limit is refused before its bytes
/// are copied.
fn read_capped(path: &Path) -> Result<String, String> {
    let len = fs::metadata(path)
        .map_err(|error| format!("could not stat {}: {error}", path.display()))?
        .len();
    if len > OUTPUT_MAX_BYTES {
        ferroan_diag::refuse(
            ferroan_diag::SLUA_OUTPUT_BYTES,
            ferroan_diag::Kind::Hard,
            OUTPUT_MAX_BYTES,
            len,
            "slua conformance run output",
        );
        return Err(format!(
            "{} is {len} bytes, past the {OUTPUT_MAX_BYTES} byte output limit {}",
            path.display(),
            ferroan_diag::SLUA_OUTPUT_BYTES
        ));
    }
    fs::read_to_string(path).map_err(|error| format!("could not read {}: {error}", path.display()))
}

/// The doctest summary line of a run, e.g. `[doctest] test cases:   1 |   1
/// passed | 0 failed | 0 skipped`. The count after `test cases:` is the
/// number of top-level cases the run entered.
fn summary_cases(report: &RunReport) -> Result<usize, String> {
    for line in report.stdout.lines() {
        if let Some(rest) = line.split("[doctest] test cases:").nth(1) {
            let number = rest
                .split('|')
                .next()
                .and_then(|count| count.split_whitespace().next())
                .and_then(|count| count.parse::<usize>().ok());
            return match number {
                Some(number) => Ok(number),
                None => Err(format!("the doctest summary has no case count: {line}")),
            };
        }
    }
    Err("the run output has no doctest summary line".to_string())
}

/// The run's own `[doctest]` summary lines, so the separate linked result
/// carries the case and assertion counts. The captured stdout is outside
/// input bounded only by `slua.output-bytes`, so the collection is bounded
/// the way the failure excerpt's is (Q293 self-review): the first line of
/// each of the three markers — a doctest run writes each once, and
/// `summary_cases` reads the first `test cases:` line the same way — at
/// most three lines, each cut at 160 characters like the excerpt's, and
/// the scan stops once all three are in.
fn summary_lines(report: &RunReport) -> Vec<String> {
    let mut lines: Vec<String> = Vec::new();
    let mut seen_cases = false;
    let mut seen_assertions = false;
    let mut seen_status = false;
    for line in report.stdout.lines() {
        let trimmed = line.trim();
        if trimmed.starts_with("[doctest] test cases:") {
            if !seen_cases {
                seen_cases = true;
                lines.push(cut_line(trimmed));
            }
        } else if trimmed.starts_with("[doctest] assertions:") {
            if !seen_assertions {
                seen_assertions = true;
                lines.push(cut_line(trimmed));
            }
        } else if trimmed.starts_with("[doctest] Status:") && !seen_status {
            seen_status = true;
            lines.push(cut_line(trimmed));
        }
        if seen_cases && seen_assertions && seen_status {
            break;
        }
    }
    if lines.is_empty() {
        lines.push("the run output has no doctest summary line".to_string());
    }
    lines
}

/// What the scan of one run's output found.
struct FailedCases {
    /// The failed test cases as `<suite>/<case>`, in first-seen order and at
    /// most `FAILED_CASE_CAP` of them. A case that crashed writes its block
    /// twice — once with the subcase and once with the deepest-subcase note
    /// — so the names are deduplicated.
    names: Vec<String>,
    /// Every `TEST CASE:` header the scan saw, duplicates included.
    blocks: usize,
    /// How many names the cap kept out of the list, so a non-empty count
    /// means `names` is not the whole set.
    dropped: usize,
}

impl FailedCases {
    fn truncated(&self) -> bool {
        self.dropped > 0
    }
}

/// How many characters one half of a failed-case name keeps, and so how
/// much of one line of the run's output the scan may turn into a `String`.
/// The captured stdout is bounded by `slua.output-bytes` but a single line
/// of it can be most of that, and a suite or case header carries whatever
/// the run wrote after its marker, so each half is cut the way the excerpt's
/// and the summary's lines are rather than kept whole. Every case the
/// decision names is far below the cut, so cutting cannot hide one.
const FAILED_CASE_NAME_CHARS: usize = 160;

/// The first `cap` characters of `text`, marked with `...` when it was
/// longer. The iterator is lazy, so a line of most of `slua.output-bytes`
/// costs one pass over its first `cap + 1` characters and not over the line.
fn bounded_name(text: &str, cap: usize) -> String {
    let mut cut: String = text.chars().take(cap + 1).collect();
    if cut.chars().count() > cap {
        cut.pop();
        cut.push_str("...");
    }
    cut
}

/// The test cases a doctest run reported as failed, named `<suite>/<case>`.
///
/// doctest writes one block per failed case: a rule of `=` characters, the
/// source position, then `TEST SUITE: <suite>` and `TEST CASE:  <case>`,
/// then the failed assertions, and a subcase contributes an indented line
/// under its case rather than a block of its own. A passing run writes no
/// block at all, which is what the tree-default run does at this pin. The
/// lines are outside input bounded only by `slua.output-bytes`, so the scan
/// keeps at most `FAILED_CASE_CAP` names, each cut at
/// `FAILED_CASE_NAME_CHARS`, and counts what the cap dropped instead of
/// growing with the stream.
fn failed_linked_cases(stdout: &str) -> FailedCases {
    let mut names: Vec<String> = Vec::new();
    let mut blocks = 0usize;
    let mut dropped = 0usize;
    let mut suite: Option<String> = None;
    for line in stdout.lines() {
        let trimmed = line.trim();
        if let Some(rest) = trimmed.strip_prefix("TEST SUITE:") {
            let name = bounded_name(rest.trim(), FAILED_CASE_NAME_CHARS);
            suite = if name.is_empty() { None } else { Some(name) };
        } else if let Some(rest) = trimmed.strip_prefix("TEST CASE:") {
            blocks += 1;
            if names.len() >= FAILED_CASE_CAP {
                dropped += 1;
            } else if let Some(suite) = suite.as_ref() {
                let case = bounded_name(rest.trim(), FAILED_CASE_NAME_CHARS);
                if !case.is_empty() {
                    let name = format!("{suite}/{case}");
                    if !names.contains(&name) {
                        names.push(name);
                    }
                }
            }
        }
    }
    FailedCases {
        names,
        blocks,
        dropped,
    }
}

/// The run's failed cases against the decision's list: the accepted ones the
/// run reported, the reported ones the decision does not accept, and the
/// accepted ones the run did not report. A truncated scan reports no
/// `missing`, because a name the cap dropped would read as an accepted case
/// that no longer fails.
struct LinkedSplit {
    accepted: Vec<String>,
    unexpected: Vec<String>,
    missing: Vec<String>,
}

fn split_linked_failures(failed: &FailedCases) -> LinkedSplit {
    let mut accepted = Vec::new();
    let mut unexpected = Vec::new();
    for name in &failed.names {
        if EXPECTED_LINKED_FAILURES.contains(&name.as_str()) {
            accepted.push(name.clone());
        } else {
            unexpected.push(name.clone());
        }
    }
    let mut missing = Vec::new();
    if !failed.truncated() {
        for expected in EXPECTED_LINKED_FAILURES {
            if !failed.names.iter().any(|name| name.as_str() == *expected) {
                missing.push((*expected).to_string());
            }
        }
    }
    LinkedSplit {
        accepted,
        unexpected,
        missing,
    }
}

/// Up to eight lines of a failed run that name a failure, so the separate
/// result stays visible without reading the whole file. doctest writes a
/// failed assertion as an `ERROR:` line and a fatal one as `FATAL ERROR:`;
/// `FAILED` and `failed:` cover the other spellings. A run that stopped
/// without printing one (an abort before any failure line, for example)
/// shows its last lines instead. The source root `prefix` is dropped from
/// each line, and each line is cut at 160 characters.
fn failure_excerpt(stdout: &str, prefix: &str) -> Vec<String> {
    let mut lines = Vec::new();
    for line in stdout.lines() {
        let trimmed = line.trim();
        if trimmed.starts_with("[doctest]") {
            continue;
        }
        if trimmed.contains("ERROR:") || trimmed.contains("FAILED") || trimmed.contains("failed:") {
            let shown = trimmed.strip_prefix(prefix).unwrap_or(trimmed);
            let shown = shown.strip_prefix('/').unwrap_or(shown);
            lines.push(cut_line(shown));
            if lines.len() == 8 {
                return lines;
            }
        }
    }
    if lines.is_empty() {
        // The last four non-empty lines, kept in a rolling buffer: the
        // captured stdout is bounded by `slua.output-bytes`, but it can
        // still be 64 MiB of short lines, and collecting every one of them
        // would multiply that outside input into a several-hundred-megabyte
        // Vec to show its tail (self-review, 2026-12-08).
        let mut tail: Vec<&str> = Vec::with_capacity(5);
        for line in stdout.lines() {
            let trimmed = line.trim();
            if trimmed.is_empty() {
                continue;
            }
            if tail.len() == 4 {
                tail.remove(0);
            }
            tail.push(trimmed);
        }
        for line in tail {
            lines.push(cut_line(line));
        }
    }
    lines
}

fn cut_line(line: &str) -> String {
    let mut cut: String = line.chars().take(160).collect();
    if line.chars().count() > 160 {
        cut.push_str("...");
    }
    cut
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A scratch tree under the system temporary directory, removed on the
    /// way out. The name carries the process id and a counter so two tests
    /// in one run cannot share it.
    struct ScratchTree(PathBuf);

    impl ScratchTree {
        fn new(tag: &str) -> ScratchTree {
            static NEXT: AtomicU64 = AtomicU64::new(0);
            let index = NEXT.fetch_add(1, Ordering::Relaxed);
            let path = std::env::temp_dir().join(format!(
                "ferroan-slua-conformance-{tag}-{}-{index}",
                std::process::id()
            ));
            let _ = fs::remove_dir_all(&path);
            fs::create_dir_all(&path)
                .unwrap_or_else(|error| panic!("could not create {}: {error}", path.display()));
            ScratchTree(path)
        }

        fn write(&self, relative: &str, bytes: &[u8]) {
            let path = self.0.join(relative);
            if let Some(parent) = path.parent() {
                fs::create_dir_all(parent).unwrap_or_else(|error| {
                    panic!("could not create {}: {error}", parent.display())
                });
            }
            fs::write(&path, bytes)
                .unwrap_or_else(|error| panic!("could not write {}: {error}", path.display()));
        }
    }

    impl Drop for ScratchTree {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    /// The scheme the previous fingerprint used: each file's path, a zero
    /// byte, then its bytes, concatenated. Kept here only to show what the
    /// review found wrong with it.
    fn unframed_digest(files: &[(String, Vec<u8>)]) -> String {
        let mut hasher = Sha256::new();
        for (relative, bytes) in files {
            hasher.update(relative.as_bytes());
            hasher.update([0]);
            hasher.update(bytes);
        }
        let digest = hasher.finalize();
        digest.iter().map(|byte| format!("{byte:02x}")).collect()
    }

    /// Two different trees whose files the old scheme hashed to one byte
    /// stream: two files `a`=`b` and `c`=`d`, against the single file `a`
    /// whose bytes are `b`, `c`, a zero byte and `d`. The manifest records
    /// each file's length and its own digest, so the two now differ
    /// (Q293 review).
    #[test]
    fn the_manifest_separates_layouts_the_old_scheme_conflated() {
        let old = [
            ("a".to_string(), b"b".to_vec()),
            ("c".to_string(), b"d".to_vec()),
        ];
        let other = [("a".to_string(), b"bc\0d".to_vec())];
        assert_eq!(
            unframed_digest(&old),
            unframed_digest(&other),
            "the two layouts are meant to share one byte stream"
        );

        let first = ScratchTree::new("layout-a");
        first.write("a", b"b");
        first.write("c", b"d");
        let second = ScratchTree::new("layout-b");
        second.write("a", b"bc\0d");

        let first_fingerprint = tree_fingerprint(&first.0).expect("fingerprint of the first tree");
        let second_fingerprint =
            tree_fingerprint(&second.0).expect("fingerprint of the second tree");
        assert_ne!(first_fingerprint, second_fingerprint);
    }

    /// One changed byte of one file changes the fingerprint, and moving a
    /// file into a subdirectory changes it too: the manifest covers the whole
    /// tree, not only the doctest file the row names.
    #[test]
    fn the_manifest_covers_every_file_of_the_tree() {
        let base = ScratchTree::new("manifest-base");
        base.write("CMakeLists.txt", b"cmake");
        base.write(TEST_FILE, b"TEST_CASE(\"lljson\")");
        let before = tree_fingerprint(&base.0).expect("fingerprint of the base tree");

        let edited = ScratchTree::new("manifest-edited");
        edited.write("CMakeLists.txt", b"cmake");
        edited.write(TEST_FILE, b"TEST_CASE(\"lljson\")X");
        let after = tree_fingerprint(&edited.0).expect("fingerprint of the edited tree");
        assert_ne!(before, after);

        let moved = ScratchTree::new("manifest-moved");
        moved.write("tests/CMakeLists.txt", b"cmake");
        moved.write("tests/SLConformance.test.cpp", b"TEST_CASE(\"lljson\")");
        let relocated = tree_fingerprint(&moved.0).expect("fingerprint of the moved tree");
        assert_ne!(before, relocated);
    }

    /// A stream is bounded while it is consumed, not after the child has
    /// written it (Q293 review). The assertions are the properties the
    /// bound owes, not the reader's chunk arithmetic: whatever the buffer
    /// inside `consume_capped` is, the captured file stays at or under the
    /// limit and is a prefix of the source, the consumed count is past the
    /// limit, and the reader stops before draining the stream — so the
    /// test holds when the buffer size changes and fails when the bound
    /// itself breaks (Q293 first-pass review).
    #[test]
    fn a_captured_stream_stops_at_its_limit_while_it_is_read() {
        let scratch = ScratchTree::new("stream");
        let path = scratch.0.join("stream.txt");
        let file = fs::File::create(&path).expect("create the captured file");
        let consumed = AtomicU64::new(0);
        let failed = AtomicBool::new(false);
        // Twenty thousand distinguishable bytes against a limit of 8,200:
        // the prefix check below reads the bytes the source actually
        // carries, so a captured file that cut or repeated them fails.
        let source: Vec<u8> = (0..20_000u32).map(|i| (i % 251) as u8).collect();
        consume_capped(
            std::io::Cursor::new(source.clone()),
            file,
            &consumed,
            &failed,
            8_200,
        );
        assert!(
            !failed.load(Ordering::Relaxed),
            "a stream past its limit is not a capture failure"
        );
        let read = consumed.load(Ordering::Relaxed);
        assert!(
            read > 8_200,
            "the reader crossed the limit before it stopped: {read}"
        );
        assert!(
            read < 20_000,
            "the reader stopped before draining the source: {read}"
        );
        let written = fs::read(&path).expect("read the captured file");
        assert!(
            written.len() <= 8_200,
            "the captured file stays at the limit: {}",
            written.len()
        );
        assert_eq!(
            written,
            source[..written.len()],
            "the captured file is a prefix of the source"
        );
    }

    /// A stream that ends inside its limit is captured whole and raises
    /// nothing.
    #[test]
    fn a_captured_stream_under_its_limit_is_read_to_the_end() {
        let scratch = ScratchTree::new("stream-under");
        let path = scratch.0.join("stream.txt");
        let file = fs::File::create(&path).expect("create the captured file");
        let consumed = AtomicU64::new(0);
        let failed = AtomicBool::new(false);
        consume_capped(
            std::io::repeat(b'y').take(100),
            file,
            &consumed,
            &failed,
            OUTPUT_MAX_BYTES,
        );
        assert!(!failed.load(Ordering::Relaxed));
        assert_eq!(consumed.load(Ordering::Relaxed), 100);
        assert_eq!(
            fs::metadata(&path).expect("stat the captured file").len(),
            100
        );
    }

    /// The walk refuses a tree with more entries than `slua.tree-entries`
    /// allows, and one file past `slua.source-file-bytes`, before it reads
    /// anything: both bounds are checked while the tree is enumerated.
    #[test]
    fn the_walk_refuses_a_tree_past_its_bounds() {
        let wide = ScratchTree::new("walk-wide");
        for index in 0..=TREE_MAX_ENTRIES {
            wide.write(&format!("f{index:05}"), b"x");
        }
        let error = tree_fingerprint(&wide.0).expect_err("a tree past the entry limit");
        assert!(
            error.contains(ferroan_diag::SLUA_TREE_ENTRIES),
            "the refusal names the limit: {error}"
        );

        let tall = ScratchTree::new("walk-tall");
        tall.write("big.bin", &vec![b'x'; SOURCE_FILE_MAX_BYTES as usize + 1]);
        let error = tree_fingerprint(&tall.0).expect_err("a file past the per-file limit");
        assert!(
            error.contains(ferroan_diag::SLUA_SOURCE_FILE_BYTES),
            "the refusal names the limit: {error}"
        );
    }

    /// Builds a tar archive in memory: each member gets a header declaring
    /// `declared` bytes and then its `bytes`. A member whose declared size
    /// is past its bytes is the truncated shape a hostile archive has when
    /// it claims more than it carries, and `scan_archive` sums the declared
    /// sizes from the listing, so the test never has to write them. `gzip`
    /// wraps the archive the way a GitHub archive arrives (Q293
    /// first-pass review).
    fn build_tar(gzip: bool, members: &[(&str, u64, &[u8])]) -> Vec<u8> {
        let mut raw: Vec<u8> = Vec::new();
        if gzip {
            let mut encoder = flate2::write::GzEncoder::new(&mut raw, flate2::Compression::fast());
            append_tar_members(&mut encoder, members);
            encoder
                .finish()
                .unwrap_or_else(|error| panic!("could not finish the gzip stream: {error}"));
        } else {
            append_tar_members(&mut raw, members);
        }
        raw
    }

    fn append_tar_members<W: Write>(mut writer: W, members: &[(&str, u64, &[u8])]) {
        let mut builder = tar::Builder::new(&mut writer);
        for (path, declared, bytes) in members {
            let mut header = tar::Header::new_gnu();
            set_member_path(&mut header, path);
            header.set_size(*declared);
            header.set_mtime(0);
            header.set_cksum();
            builder
                .append(&header, *bytes)
                .unwrap_or_else(|error| panic!("could not append the member {path}: {error}"));
        }
        builder
            .finish()
            .unwrap_or_else(|error| panic!("could not finish the tar: {error}"));
    }

    /// Builds a tar archive in memory whose members are links and other
    /// special files: each header carries the given entry type and, when
    /// `target` is not empty, a link name, with no member bytes — the
    /// hostile shape `tar` unpacks as a link, whose target the member path
    /// check cannot see (Q293 first-pass review of the review fixes).
    fn build_link_tar(gzip: bool, members: &[(&str, tar::EntryType, &str)]) -> Vec<u8> {
        let mut raw: Vec<u8> = Vec::new();
        if gzip {
            let mut encoder = flate2::write::GzEncoder::new(&mut raw, flate2::Compression::fast());
            append_link_members(&mut encoder, members);
            encoder
                .finish()
                .unwrap_or_else(|error| panic!("could not finish the gzip stream: {error}"));
        } else {
            append_link_members(&mut raw, members);
        }
        raw
    }

    fn append_link_members<W: Write>(mut writer: W, members: &[(&str, tar::EntryType, &str)]) {
        let mut builder = tar::Builder::new(&mut writer);
        for (path, entry_type, target) in members {
            let mut header = tar::Header::new_gnu();
            header.set_entry_type(*entry_type);
            header
                .set_path(path)
                .unwrap_or_else(|error| panic!("could not set the member path {path}: {error}"));
            if !target.is_empty() {
                header.set_link_name(*target).unwrap_or_else(|error| {
                    panic!("could not set the link name for {path}: {error}")
                });
            }
            header.set_size(0);
            header.set_mtime(0);
            header.set_cksum();
            builder
                .append(&header, &[][..])
                .unwrap_or_else(|error| panic!("could not append the member {path}: {error}"));
        }
        builder
            .finish()
            .unwrap_or_else(|error| panic!("could not finish the tar: {error}"));
    }

    /// One record of an extended header member, in the convention the
    /// locked reader parses and the real GitHub archive follows: a decimal
    /// length covering the whole record, then the payload, then a newline
    /// (the pinned archive's record is `52 comment=<pin>\n`, 52 bytes;
    /// GNU tar 1.35 reads the prefix as decimal too — it rejected the same
    /// record written octal-prefixed with "Extended header length 36 is
    /// out of range" — so the prefix has to be the decimal record length)
    /// (Q293 self-review of the extended-header acceptance).
    fn global_header_record(payload: &str) -> Vec<u8> {
        for width in 1..=8usize {
            let total = width + 1 + payload.len() + 1;
            let length = format!("{total:0width$}");
            if length.len() == width {
                return format!("{length} {payload}\n").into_bytes();
            }
        }
        unreachable!("the record width always settles");
    }

    /// Builds a tar archive in the shape the GitHub download route arrives
    /// in: an extended header member (`XGlobalHeader`, named
    /// `pax_global_header`, carrying `records`) ahead of regular files. The
    /// system `tar` applies the header's records to the following entries
    /// and materialises nothing for the member itself (Q293 first-pass
    /// review of the review fixes, found by the full run on the real pinned
    /// archive); the scan accepts the header only under records it can
    /// prove inert (Q293 self-review), so the test records decide what the
    /// scan accepts.
    fn build_github_shaped_tar(gzip: bool, records: &[u8], files: &[(&str, &[u8])]) -> Vec<u8> {
        let mut raw: Vec<u8> = Vec::new();
        if gzip {
            let mut encoder = flate2::write::GzEncoder::new(&mut raw, flate2::Compression::fast());
            append_github_shaped_members(&mut encoder, records, files);
            encoder
                .finish()
                .unwrap_or_else(|error| panic!("could not finish the gzip stream: {error}"));
        } else {
            append_github_shaped_members(&mut raw, records, files);
        }
        raw
    }

    fn append_github_shaped_members<W: Write>(
        mut writer: W,
        records: &[u8],
        files: &[(&str, &[u8])],
    ) {
        let mut builder = tar::Builder::new(&mut writer);
        let mut header = tar::Header::new_gnu();
        header.set_entry_type(tar::EntryType::XGlobalHeader);
        header
            .set_path("pax_global_header")
            .unwrap_or_else(|error| panic!("could not set the header member path: {error}"));
        header.set_size(records.len() as u64);
        header.set_mtime(0);
        header.set_cksum();
        builder
            .append(&header, records)
            .unwrap_or_else(|error| panic!("could not append the extended header member: {error}"));
        for (path, bytes) in files {
            let mut header = tar::Header::new_gnu();
            header
                .set_path(path)
                .unwrap_or_else(|error| panic!("could not set the member path {path}: {error}"));
            header.set_size(bytes.len() as u64);
            header.set_mtime(0);
            header.set_cksum();
            builder
                .append(&header, *bytes)
                .unwrap_or_else(|error| panic!("could not append the member {path}: {error}"));
        }
        builder
            .finish()
            .unwrap_or_else(|error| panic!("could not finish the tar: {error}"));
    }

    /// Sets the member path of a test archive. tar-rs refuses to write a
    /// `..` member through its validated setters — right for an archive
    /// builder, wrong for this test — so the `..` case patches the name
    /// field the way a hostile archive carries it, and the caller's
    /// `set_cksum` recomputes the checksum over the patched header.
    fn set_member_path(header: &mut tar::Header, path: &str) {
        if Path::new(path)
            .components()
            .any(|component| matches!(component, Component::ParentDir))
        {
            let name = &mut header.as_old_mut().name;
            let bytes = path.as_bytes();
            assert!(
                bytes.len() < name.len(),
                "the test path must fit the name field: {path}"
            );
            name.fill(0);
            name[..bytes.len()].copy_from_slice(bytes);
        } else if path.starts_with('/') {
            header.set_path_absolute(path).unwrap_or_else(|error| {
                panic!("could not set the absolute member path {path}: {error}")
            });
        } else {
            header
                .set_path(path)
                .unwrap_or_else(|error| panic!("could not set the member path {path}: {error}"));
        }
    }

    /// `scan_archive` is the only bound on the archive file itself — the
    /// `FERROAN_SLUA_ARCHIVE` copy and the download — and it was the one
    /// bounded outside input without a test (Q293 first-pass review). Each
    /// bound is exercised here on archives built in memory, plain and gzip,
    /// and each past-limit refusal names its limit id.
    #[test]
    fn the_archive_scan_refuses_past_each_of_its_limits() {
        let scratch = ScratchTree::new("scan-limits");
        let small = vec![
            ("a.txt", 5u64, &b"hello"[..]),
            ("dir/b.txt", 5, &b"world"[..]),
        ];

        // An archive under every limit is accepted, in both forms.
        for (gzip, tag) in [(false, "plain"), (true, "gz")] {
            let archive = scratch
                .0
                .join(format!("small-{tag}.tar{}", if gzip { ".gz" } else { "" }));
            fs::write(&archive, build_tar(gzip, &small)).expect("write the small archive");
            scan_archive(&archive).expect("the small archive is under every limit");
        }

        // The archive file itself is bounded before it is unpacked: one
        // byte past `slua.archive-bytes` is refused on its length alone, so
        // the file need not be an archive at all.
        let oversized = scratch.0.join("oversized.tar");
        let file = fs::File::create(&oversized).expect("create the oversized archive");
        file.set_len(ARCHIVE_MAX_BYTES + 1)
            .expect("size the oversized archive");
        drop(file);
        let error = scan_archive(&oversized).expect_err("an archive past the byte limit");
        assert!(
            error.contains(ferroan_diag::SLUA_ARCHIVE_BYTES),
            "the refusal names the limit: {error}"
        );

        // The entry count is bounded while the listing is read: the
        // 32,769th entry is refused, in both forms, before any member is
        // written.
        let names: Vec<String> = (0..=ARCHIVE_MAX_ENTRIES)
            .map(|index| format!("f{index:05}.txt"))
            .collect();
        let members: Vec<(&str, u64, &[u8])> = names
            .iter()
            .map(|name| (name.as_str(), 1u64, &b"x"[..]))
            .collect();
        for (gzip, tag) in [(false, "plain"), (true, "gz")] {
            let archive = scratch.0.join(format!(
                "entries-{tag}.tar{}",
                if gzip { ".gz" } else { "" }
            ));
            fs::write(&archive, build_tar(gzip, &members)).expect("write the entry-count archive");
            let error = scan_archive(&archive).expect_err("an archive past the entry limit");
            assert!(
                error.contains(ferroan_diag::SLUA_ARCHIVE_ENTRIES),
                "the refusal names the limit: {error}"
            );
        }

        // The summed expanded size is bounded from the listing alone: a
        // member whose header declares one byte past `slua.expanded-bytes`
        // is refused before `tar` writes it. The test declares the size and
        // carries no member bytes — the hostile shape — because the listing
        // sums the declared sizes.
        let liars = vec![
            ("first.txt", 5u64, &b"hello"[..]),
            ("liar.bin", EXPANDED_MAX_BYTES + 1, &[][..]),
        ];
        for (gzip, tag) in [(false, "plain"), (true, "gz")] {
            let archive = scratch.0.join(format!(
                "expanded-{tag}.tar{}",
                if gzip { ".gz" } else { "" }
            ));
            fs::write(&archive, build_tar(gzip, &liars)).expect("write the expanded-size archive");
            let error = scan_archive(&archive).expect_err("an archive past the expanded limit");
            assert!(
                error.contains(ferroan_diag::SLUA_EXPANDED_BYTES),
                "the refusal names the limit: {error}"
            );
        }
    }

    /// A member whose path names a place outside the tree is refused at any
    /// count, in both forms: an absolute path and `..` steps, nested and at
    /// the front. The same tree escape through a link member is refused too:
    /// `tar` writes a later member through an earlier symlink or hard link,
    /// so a link whose target leaves the tree reaches outside even when its
    /// own path does not, and the scan refuses every member the unpack would
    /// write as a link or special file. The boundary of the rule is pinned
    /// by the same test's last block: the extended header member a GitHub
    /// archive carries ahead of its files is metadata `tar` applies to the
    /// following entries and does not write, so the download route's archive
    /// is accepted — the first version of the rule refused it and the full
    /// run caught it on the real pinned archive (Q293 first-pass review, and
    /// its review of the review fixes). The refusal names the offending
    /// member; the path and type rules are the ones `slua.archive-entries`'
    /// row in LIMITS.md carries, so they have no limit id of their own.
    #[test]
    fn the_archive_scan_refuses_members_outside_the_tree() {
        let scratch = ScratchTree::new("scan-outside");
        let members: [(&str, u64, &[u8]); 3] = [
            ("/etc/ferroan-evil", 1, &b"x"[..]),
            ("../ferroan-evil", 1, &b"x"[..]),
            ("a/../../ferroan-evil", 1, &b"x"[..]),
        ];
        for (gzip, tag) in [(false, "plain"), (true, "gz")] {
            for (index, member) in members.iter().enumerate() {
                let archive = scratch.0.join(format!(
                    "outside-{tag}-{index}.tar{}",
                    if gzip { ".gz" } else { "" }
                ));
                fs::write(&archive, build_tar(gzip, &[*member]))
                    .expect("write the outside-tree archive");
                let error = scan_archive(&archive).expect_err("an archive with an outside member");
                assert!(
                    error.contains(member.0) && error.contains("outside the tree"),
                    "the refusal names the member {}: {error}",
                    member.0
                );
            }
        }

        // The same escape through a link: a symlink to an absolute target,
        // a hard link to a `..` target and a named pipe, each with an inside
        // member path, are refused by the member-type rule.
        let links: [(&str, tar::EntryType, &str); 3] = [
            ("link", tar::EntryType::Symlink, "/etc/ferroan-evil"),
            ("hard", tar::EntryType::Link, "../ferroan-evil"),
            ("pipe", tar::EntryType::Fifo, ""),
        ];
        for (gzip, tag) in [(false, "plain"), (true, "gz")] {
            for (index, link) in links.iter().enumerate() {
                let archive = scratch.0.join(format!(
                    "link-{tag}-{index}.tar{}",
                    if gzip { ".gz" } else { "" }
                ));
                // One member per archive: the scan refuses the first member
                // that is not a file or directory, so each archive must hold
                // only the member the assertion names.
                fs::write(&archive, build_link_tar(gzip, &[links[index]]))
                    .expect("write the link archive");
                let error = scan_archive(&archive).expect_err("an archive with a link member");
                assert!(
                    error.contains(link.0)
                        && error.contains("only regular files, directories and the extended header member are accepted"),
                    "the refusal names the member {}: {error}",
                    link.0
                );
            }
        }

        // The boundary of the rule: the extended header member of a GitHub
        // archive is metadata `tar` applies to the following entries and
        // does not write, so an archive shaped like the download route's —
        // the header member ahead of regular files — is accepted. The scan
        // reads the records and accepts the header only under the comment
        // key (Q293 self-review); the shape is the real one, down to the
        // record's decimal length convention, so the test archive reads
        // like the one the full run extracts.
        let records = global_header_record("comment=ferroan-test-conformance");
        let files = [("a.txt", &b"hello"[..]), ("dir/b.txt", &b"world"[..])];
        for (gzip, tag) in [(false, "plain"), (true, "gz")] {
            let archive = scratch
                .0
                .join(format!("global-{tag}.tar{}", if gzip { ".gz" } else { "" }));
            fs::write(&archive, build_github_shaped_tar(gzip, &records, &files))
                .expect("write the GitHub-shaped archive");
            scan_archive(&archive)
                .expect("the extended header member is metadata, not a tree member");
        }
    }

    /// The extended header member is accepted only under the records the
    /// scan can prove inert (Q293 self-review of the extended-header
    /// acceptance): the system `tar` applies a global record to the members
    /// that follow it — GNU tar 1.35 on the build host renames a following
    /// member under a global `path` record and retargets a following link
    /// under a global `linkpath` record (observed 2026-12-08; bsdtar
    /// refuses both attributes instead, and the host's behavior is exactly
    /// what this scan must not lean on) — so a record the scan does not
    /// read moves a member the path and type rules already accepted to a
    /// place the scan never saw. Each refusal below names the offending
    /// record or the bound it crossed.
    #[test]
    fn the_archive_scan_refuses_an_extended_header_record_it_cannot_prove_inert() {
        let scratch = ScratchTree::new("scan-global-header");
        let files = [("a.txt", &b"hello"[..]), ("dir/b.txt", &b"world"[..])];

        // A global `path` record renames the members that follow it, a
        // global `linkpath` record retargets the links that follow, and an
        // unrecognised key is a record this scan has not proven inert.
        let hostile: [(&str, Vec<u8>); 3] = [
            ("path", global_header_record("path=../ferroan-evil")),
            (
                "linkpath",
                global_header_record("linkpath=/etc/ferroan-evil"),
            ),
            ("mtime", global_header_record("mtime=0")),
        ];
        for (key, record) in hostile {
            let archive = scratch.0.join(format!("hostile-{key}.tar"));
            fs::write(&archive, build_github_shaped_tar(false, &record, &files))
                .expect("write the hostile-header archive");
            let error = scan_archive(&archive).expect_err("an archive with an applicable record");
            assert!(
                error.contains(key) && error.contains("only the comment record"),
                "the refusal names the record key {key}: {error}"
            );
        }

        // An acceptable record ahead of an applicable one does not carry
        // it: the header is accepted only when every record is the comment
        // the pinned archive carries.
        let mut mixed = global_header_record("comment=ferroan-test-conformance");
        mixed.extend(global_header_record("path=../ferroan-evil"));
        let archive = scratch.0.join("mixed.tar");
        fs::write(&archive, build_github_shaped_tar(false, &mixed, &files))
            .expect("write the mixed-record archive");
        let error = scan_archive(&archive).expect_err("an archive with an applicable record");
        assert!(
            error.contains("path") && error.contains("only the comment record"),
            "the refusal names the applicable record: {error}"
        );

        // A length field that disagrees with the record is malformed: the
        // real archive's lengths agree with the locked reader's parse, and
        // GNU tar rejects a record whose declared length is not what the
        // block holds.
        let lying = b"99 comment=ferroan-test-conformance\n".to_vec();
        let archive = scratch.0.join("lying-length.tar");
        fs::write(&archive, build_github_shaped_tar(false, &lying, &files))
            .expect("write the lying-length archive");
        let error = scan_archive(&archive).expect_err("an archive with a disagreeing length");
        assert!(
            error.contains("disagrees"),
            "the refusal names the malformed record: {error}"
        );

        // A header past its bound is refused with its own limit id, before
        // the records are buffered whole.
        let many: Vec<u8> = (0..300)
            .flat_map(|index| global_header_record(&format!("comment=ferroan-record-{index}")))
            .collect();
        assert!(
            many.len() as u64 > GLOBAL_HEADER_MAX_BYTES,
            "the record block is past the bound"
        );
        let archive = scratch.0.join("oversized-header.tar");
        fs::write(&archive, build_github_shaped_tar(false, &many, &files))
            .expect("write the oversized-header archive");
        let error = scan_archive(&archive).expect_err("an archive with a header past its bound");
        assert!(
            error.contains(ferroan_diag::SLUA_GLOBAL_HEADER_BYTES),
            "the refusal names the limit: {error}"
        );

        // A record block that does not end with a newline, or holds a
        // blank line, is malformed and refused.
        let terminated = global_header_record("comment=ferroan-test-conformance");
        let unterminated = terminated[..terminated.len() - 1].to_vec();
        let archive = scratch.0.join("unterminated.tar");
        fs::write(
            &archive,
            build_github_shaped_tar(false, &unterminated, &files),
        )
        .expect("write the unterminated archive");
        let error = scan_archive(&archive).expect_err("an archive with an unterminated block");
        assert!(
            error.contains("newline"),
            "the refusal names the unterminated block: {error}"
        );

        let mut blank = global_header_record("comment=ferroan-one");
        blank.push(b'\n');
        blank.extend(global_header_record("comment=ferroan-two"));
        let archive = scratch.0.join("blank-line.tar");
        fs::write(&archive, build_github_shaped_tar(false, &blank, &files))
            .expect("write the blank-line archive");
        let error = scan_archive(&archive).expect_err("an archive with a blank record line");
        assert!(
            error.contains("blank"),
            "the refusal names the blank line: {error}"
        );

        // An empty record block carries no record and applies nothing: it
        // is accepted like the pinned archive's comment-only header.
        let archive = scratch.0.join("empty-header.tar");
        fs::write(&archive, build_github_shaped_tar(false, &[], &files))
            .expect("write the empty-header archive");
        scan_archive(&archive).expect("an empty record block applies nothing");
    }

    /// A member declaring a size that would carry the summed sizes past
    /// 2^64 must never be accepted and must never wrap the sum (Q293
    /// first-pass review, checked: the overflow itself is unreachable with
    /// the locked tar 0.4.46, whose checked offset accounting refuses such
    /// an entry during iteration — the entry read fails with `size
    /// overflow`, which `scan_archive` turns into a structured refusal).
    /// The test pins the end-to-end property on every reader version: the
    /// hostile archive is refused with a structured error, never wrapped
    /// past `slua.expanded-bytes` and never accepted. It would go red if a
    /// future reader yielded the entry and the sum wrapped to an accepted
    /// archive in release, or panicked in debug.
    #[test]
    fn the_archive_scan_refuses_a_sum_that_overflows() {
        let scratch = ScratchTree::new("scan-overflow");
        let members = vec![
            ("first.txt", 1u64, &b"x"[..]),
            ("liar.bin", u64::MAX, &[][..]),
        ];
        for (gzip, tag) in [(false, "plain"), (true, "gz")] {
            let archive = scratch.0.join(format!(
                "overflow-{tag}.tar{}",
                if gzip { ".gz" } else { "" }
            ));
            fs::write(&archive, build_tar(gzip, &members)).expect("write the overflow archive");
            let error =
                scan_archive(&archive).expect_err("an archive whose sizes overflow the sum");
            assert!(
                error.contains("size overflow")
                    || error.contains(ferroan_diag::SLUA_EXPANDED_BYTES),
                "the refusal is structured, not a wrap: {error}"
            );
        }
    }

    /// The expanded sum is checked arithmetic, not the reader's offset
    /// accounting: `add_expanded_bytes` refuses a declared size that would
    /// carry the sum past `u64::MAX` as past `slua.expanded-bytes` (Q293
    /// first-pass review of the review fixes). The helper is pinned directly
    /// because the locked tar 0.4.46 refuses such an entry during iteration
    /// before `scan_archive` sums it — the wrap itself is unreachable
    /// through an archive on that reader — so this is the test that goes red
    /// if the checked add is ever replaced with a wrapping one.
    #[test]
    fn the_expanded_sum_is_checked_not_wrapped() {
        assert_eq!(add_expanded_bytes(10, 5).expect("the sum fits"), 15);
        assert_eq!(
            add_expanded_bytes(u64::MAX - 1, 1).expect("the sum fits exactly"),
            u64::MAX
        );
        let error =
            add_expanded_bytes(u64::MAX - 1, 2).expect_err("a size that would wrap the sum");
        assert!(
            error.contains(ferroan_diag::SLUA_EXPANDED_BYTES)
                && error.contains("would wrap the expanded sum"),
            "the refusal names the limit and is structured, not a wrap: {error}"
        );
    }

    /// The walk's aggregate byte bound is checked while it enumerates: the
    /// summed lengths cross `slua.tree-bytes` at the 33rd 16 MiB file, and
    /// the refusal names the limit before any file is read. The files are
    /// sparse — the walk sums the lengths the stat reports, not the bytes
    /// on disk (Q293 first-pass review).
    #[test]
    fn the_walk_refuses_a_tree_past_its_byte_bound() {
        let tree = ScratchTree::new("walk-bytes");
        for index in 0..=TREE_MAX_BYTES / SOURCE_FILE_MAX_BYTES {
            let path = tree.0.join(format!("big{index:02}.bin"));
            let file = fs::File::create(&path).expect("create the sparse file");
            file.set_len(SOURCE_FILE_MAX_BYTES)
                .expect("size the sparse file");
        }
        let error = tree_fingerprint(&tree.0).expect_err("a tree past the byte bound");
        assert!(
            error.contains(ferroan_diag::SLUA_TREE_BYTES),
            "the refusal names the limit: {error}"
        );
    }

    /// The exit path does not hide an overrun (Q293 first-pass review): a
    /// child that wrote past the output cap and exited before a poll
    /// noticed it still owes the refusal, while a capture failure outranks
    /// the exit, a stop at the cap is not past it, and a stop that was not
    /// an exit is unchanged.
    #[test]
    fn the_exit_does_not_hide_an_output_overrun() {
        // A real exit status, portable across the CI hosts: the test binary
        // listing its own cases exits zero. There is no portable
        // constructor for an `ExitStatus` otherwise.
        let status = std::process::Command::new(std::env::current_exe().expect("the test binary"))
            .arg("--list")
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status()
            .expect("the test binary runs");
        assert!(status.success(), "the listing child exits zero");
        let exited = Stop::Exited(status);
        assert_eq!(
            stop_after_readers(&exited, false, OUTPUT_MAX_BYTES + 1),
            Stop::Overrun,
            "an exit past the cap becomes the overrun report"
        );
        assert_eq!(
            stop_after_readers(&exited, false, OUTPUT_MAX_BYTES),
            Stop::Exited(status),
            "a stop at the cap is not past it"
        );
        assert_eq!(
            stop_after_readers(&exited, true, OUTPUT_MAX_BYTES + 1),
            Stop::Capture,
            "a capture failure outranks the exit"
        );
        assert_eq!(
            stop_after_readers(&Stop::Timeout, false, OUTPUT_MAX_BYTES + 1),
            Stop::Timeout,
            "a timeout is not rewritten"
        );
    }

    /// The linked configuration is reported evidence, so a build this host
    /// cannot produce is reported with its reason and never fails the command
    /// (Q293 self-review): an empty source directory cannot configure, and
    /// the outcome carries the absence instead of an error. A run of an
    /// artifact this host *did* produce that could not be reported is the
    /// other side of that split and fails the command
    /// (`a_linked_run_that_could_not_be_reported_fails_the_command`). The
    /// tree-default verdict — the row's subject — is what this test leaves
    /// untouched on the one linked path that stays evidence.
    #[test]
    fn the_linked_evidence_reports_a_build_that_cannot_be_produced() {
        let scratch = ScratchTree::new("linked-unavailable");
        let src = scratch.0.join("empty-tree");
        fs::create_dir_all(&src).expect("create the empty source directory");
        let linked = linked_run(&src, &scratch.0);
        assert!(
            matches!(linked.outcome, LinkedOutcome::Unavailable),
            "an unbuildable source directory is absent evidence, not a pass or a failure"
        );
        let joined = linked.lines.join("\n");
        assert!(
            joined.contains("could not be produced"),
            "the lines name the absent evidence: {joined}"
        );
        assert!(
            joined.contains("tree-default verdict stands"),
            "the lines say the row's verdict is unaffected: {joined}"
        );
    }

    /// The excerpt's fallback shows the last four non-empty lines from a
    /// rolling buffer instead of collecting the stream (Q293 self-review):
    /// the captured stdout is bounded by `slua.output-bytes` but can still
    /// be large, and the excerpt only ever shows its tail. The failure
    /// markers still win over the tail, and the source root is still
    /// dropped from the line it names.
    #[test]
    fn the_failure_excerpt_keeps_only_its_last_lines() {
        // No failure marker anywhere: the fallback shows the tail, in order.
        let stdout: String = (0..5_000).map(|i| format!("line {i}\n")).collect();
        assert_eq!(
            failure_excerpt(&stdout, ""),
            vec!["line 4996", "line 4997", "line 4998", "line 4999"],
            "the last four non-empty lines, in order"
        );
        // Empty lines between the tail lines do not displace them.
        let gappy = "one\n\n  \ntwo\n\nthree\nfour\nfive\n";
        assert_eq!(
            failure_excerpt(gappy, ""),
            vec!["two", "three", "four", "five"],
            "the buffer skips the empty lines"
        );
        // A failure marker wins over the tail, and a marker line that
        // starts with the source root has the root dropped from it.
        let markers =
            "start\n/tmp/tree/tests/conformance/callthrough.lua:41: ERROR: boom\nmiddle\n";
        assert_eq!(
            failure_excerpt(markers, "/tmp/tree"),
            vec!["tests/conformance/callthrough.lua:41: ERROR: boom"],
            "the failure line wins, with the source root dropped"
        );
    }

    /// The reported summary keeps one cut line per marker (Q293
    /// self-review): the captured stdout is outside input bounded only by
    /// `slua.output-bytes`, so a stream of short matching lines must not
    /// turn into a collection of that many strings — the same class the
    /// failure excerpt's tail path was fixed for — and one enormous
    /// matching line must not be kept whole. The first line of each marker
    /// is the one a doctest run writes once, and `summary_cases` reads the
    /// first `test cases:` line the same way.
    #[test]
    fn the_reported_summary_keeps_one_line_per_marker() {
        // A real exit status, portable across the CI hosts, as the output
        // overrun test's is; each report carries its own.
        let real_status = || {
            std::process::Command::new(std::env::current_exe().expect("the test binary"))
                .arg("--list")
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null())
                .status()
                .expect("the test binary runs")
        };

        // No summary line at all keeps the fallback the report shows.
        let silent = RunReport {
            status: real_status(),
            stdout: "the run wrote nothing\n".to_string(),
        };
        assert_eq!(
            summary_lines(&silent),
            vec!["the run output has no doctest summary line".to_string()],
            "the fallback stays"
        );

        // Thousands of matching lines keep one line per marker, in the
        // order the markers first appear; later occurrences are dropped.
        let mut stdout = String::new();
        for index in 0..5_000 {
            stdout.push_str(&format!("[doctest] Status: run {index}\n"));
        }
        stdout.push_str("[doctest] test cases:   494 |   494 passed | 0 failed | 0 skipped\n");
        for index in 0..5_000 {
            stdout.push_str(&format!("[doctest] Status: later {index}\n"));
        }
        stdout.push_str("[doctest] assertions: 22229 | 22225 passed | 4 failed |\n");
        stdout.push_str("[doctest] Status: FAILURE!\n");
        stdout.push_str("[doctest] test cases:   1 | 1 passed\n");
        let repeated = RunReport {
            status: real_status(),
            stdout,
        };
        let lines = summary_lines(&repeated);
        assert_eq!(
            lines,
            vec![
                "[doctest] Status: run 0".to_string(),
                "[doctest] test cases:   494 |   494 passed | 0 failed | 0 skipped".to_string(),
                "[doctest] assertions: 22229 | 22225 passed | 4 failed |".to_string(),
            ],
            "one line per marker, in first-appearance order"
        );

        // One enormous matching line is cut like the excerpt's lines.
        let enormous = RunReport {
            status: real_status(),
            stdout: format!("[doctest] Status: {}\n", "x".repeat(1_000_000)),
        };
        let lines = summary_lines(&enormous);
        assert_eq!(lines.len(), 1, "the single marker stays one line");
        assert!(
            lines[0].len() <= 163 && lines[0].starts_with("[doctest] Status: "),
            "the line is cut at the excerpt's width: {}",
            lines[0].len()
        );
        assert!(lines[0].ends_with("..."), "the cut is marked");
    }

    /// The doctest rule line, as the run writes it.
    const RULE: &str =
        "===============================================================================";

    /// One of the pin's three linked-run failure blocks, as the run wrote
    /// it: the rule, the source position, the suite and case header, a
    /// subcase line where the case has one, then the failed assertions. The
    /// source paths are relative, so this file carries no home or mount
    /// path. Index 2 is the crashing case, which doctest writes twice — once
    /// with the subcase and once with the deepest-subcase note.
    fn recorded_block(index: usize) -> String {
        let lines: Vec<String> = match index {
            0 => vec![
                RULE.to_string(),
                "tests/Conformance.test.cpp:5065:".to_string(),
                "TEST SUITE: Conformance".to_string(),
                "TEST CASE:  KillError".to_string(),
                String::new(),
                "tests/Conformance.test.cpp:5246: ERROR: CHECK_THROWS_AS( lua_pcall(T, 0, 0, 0), lua_exception ) did NOT throw at all!".to_string(),
                String::new(),
                "tests/Conformance.test.cpp:5247: ERROR: CHECK( lua_status(T) == LUA_ERRKILL ) is NOT correct!".to_string(),
                "  values: CHECK( 0 == 7 )".to_string(),
                String::new(),
            ],
            1 => vec![
                RULE.to_string(),
                "tests/SLConformance.test.cpp:758:".to_string(),
                "TEST SUITE: SLConformance".to_string(),
                "TEST CASE:  Yieldable C caller call contract".to_string(),
                String::new(),
                "tests/SLConformance.test.cpp:117: FATAL ERROR: callthrough.lua:41: a caught error comes straight back like a return".to_string(),
                "stacktrace:".to_string(),
                "[C] function assert".to_string(),
                "callthrough.lua:41".to_string(),
                String::new(),
                "tests/SLConformance.test.cpp:344: ERROR: CHECK_EQ( std::string(lua_tolstring(L, (-1), __null)), std::string(\"OK\") ) is NOT correct!".to_string(),
                "  values: CHECK_EQ( callthrough.lua:41: a caught error comes straight back like a return, OK )".to_string(),
                String::new(),
            ],
            2 => vec![
                RULE.to_string(),
                "tests/SLExecutor.test.cpp:1834:".to_string(),
                "TEST SUITE: SLExecutor".to_string(),
                "TEST CASE:  SLExecutor out of memory during event dispatch".to_string(),
                "  oversized argument push faults gracefully".to_string(),
                String::new(),
                "tests/SLExecutor.test.cpp:1834: FATAL ERROR: test case CRASHED: SIGABRT - Abort (abnormal termination) signal".to_string(),
                String::new(),
                RULE.to_string(),
                "tests/SLExecutor.test.cpp:1834:".to_string(),
                "TEST SUITE: SLExecutor".to_string(),
                "TEST CASE:  SLExecutor out of memory during event dispatch".to_string(),
                String::new(),
                "DEEPEST SUBCASE STACK REACHED (DIFFERENT FROM THE CURRENT ONE):".to_string(),
                "  oversized argument push faults gracefully".to_string(),
                String::new(),
            ],
            other => panic!("no recorded block {other}"),
        };
        lines.join("\n") + "\n"
    }

    /// The linked run's whole output for `blocks` of the pin's three failure
    /// blocks, plus the summary the run wrote.
    fn recorded_linked_stdout(blocks: usize) -> String {
        let mut text = String::from("[doctest] run with \"--help\" for options\n");
        for index in 0..blocks {
            text.push_str(&recorded_block(index));
        }
        text.push_str("[doctest] test cases:   451 |   448 passed | 3 failed | 42 skipped\n");
        text.push_str("[doctest] assertions: 22229 | 22225 passed | 4 failed |\n");
        text.push_str("[doctest] Status: FAILURE!\n");
        text
    }

    /// One failure block for a made-up case, so a test can write as many as
    /// it needs without carrying the pin's own.
    fn made_up_block(index: usize) -> String {
        [
            RULE.to_string(),
            "tests/Made.test.cpp:1:".to_string(),
            "TEST SUITE: Made".to_string(),
            format!("TEST CASE:  case {index}"),
            String::new(),
            "tests/Made.test.cpp:2: ERROR: CHECK( false ) is NOT correct!".to_string(),
            String::new(),
        ]
        .join("\n")
            + "\n"
    }

    /// The marking on the run the pin actually writes: every one of the three
    /// is named as an accepted failure beside the decision file, nothing is
    /// named as not accepted, nothing is named as missing, and the outcome is
    /// `Accepted`. A wrong implementation that accepted every failure would
    /// name a case the decision does not list, and one that named none would
    /// leave the three unmarked, so both fail here.
    #[test]
    fn the_recorded_linked_run_marks_exactly_the_accepted_failures() {
        let (lines, outcome) = mark_linked_failures(&recorded_linked_stdout(3), false);
        assert!(
            matches!(outcome, LinkedOutcome::Accepted),
            "the run failed only in the accepted cases, got {outcome:?}"
        );
        let joined = lines.join("\n");
        for name in EXPECTED_LINKED_FAILURES {
            let wanted =
                format!("expected failure, accepted upstream ({LINKED_FAILURE_DECISION}): {name}");
            assert!(
                joined.contains(&wanted),
                "the run does not mark {name}: {joined}"
            );
        }
        assert!(
            !joined.contains("not accepted by"),
            "no case is outside the decision: {joined}"
        );
        assert!(
            !joined.contains("to fail; this run did not report it"),
            "every accepted case failed: {joined}"
        );
        assert!(
            !joined.contains("not exhaustive"),
            "the scan kept every name: {joined}"
        );
        assert_eq!(
            lines.len(),
            EXPECTED_LINKED_FAILURES.len(),
            "one line per accepted case"
        );
    }

    /// A fourth failure is not absorbed by the marking: it is named as not
    /// accepted, the outcome stops being `Accepted`, and the three are still
    /// named beside it.
    #[test]
    fn a_failure_the_decision_does_not_accept_is_named() {
        let mut stdout = recorded_linked_stdout(3);
        stdout.push_str(&made_up_block(0));
        let (lines, outcome) = mark_linked_failures(&stdout, false);
        assert!(
            matches!(outcome, LinkedOutcome::Failed),
            "a case outside the decision is not an accepted failure, got {outcome:?}"
        );
        let joined = lines.join("\n");
        let wanted = format!("not accepted by {LINKED_FAILURE_DECISION}: Made/case 0");
        assert!(
            joined.contains(&wanted),
            "the fourth failure is not named: {joined}"
        );
        for name in EXPECTED_LINKED_FAILURES {
            assert!(
                joined.contains(&format!(
                    "accepted upstream ({LINKED_FAILURE_DECISION}): {name}"
                )),
                "the three stay marked beside it: {joined}"
            );
        }
    }

    /// An accepted case that stopped failing is a change from the decision,
    /// not a pass: it is named, and the outcome is not `Accepted`.
    #[test]
    fn an_accepted_failure_that_did_not_happen_is_named() {
        let (lines, outcome) = mark_linked_failures(&recorded_linked_stdout(2), false);
        assert!(
            matches!(outcome, LinkedOutcome::Failed),
            "one of the decision's cases did not fail, got {outcome:?}"
        );
        let joined = lines.join("\n");
        let wanted = format!(
            "{LINKED_FAILURE_DECISION} expects SLExecutor/SLExecutor out of memory during event dispatch to fail; this run did not report it"
        );
        assert!(
            joined.contains(&wanted),
            "the missing case is not named: {joined}"
        );
        assert!(
            !joined.contains("not accepted by"),
            "the two that failed are still accepted: {joined}"
        );
    }

    /// A linked run that passes writes no failure block, so the decision no
    /// longer describes the run; the report says so instead of staying
    /// silent.
    #[test]
    fn a_linked_run_that_passes_names_the_decision_as_stale() {
        let stdout = "[doctest] test cases:   451 |   451 passed | 0 failed | 42 skipped\n\
                      [doctest] Status: SUCCESS!\n";
        let (lines, outcome) = mark_linked_failures(stdout, true);
        assert!(
            matches!(outcome, LinkedOutcome::Passed),
            "the run passed, got {outcome:?}"
        );
        let joined = lines.join("\n");
        assert!(joined.contains("wrote no failure block"), "{joined}");
        assert!(
            joined.contains(LINKED_FAILURE_DECISION),
            "the line points at the decision: {joined}"
        );
        assert!(
            !joined.contains("expected failure"),
            "no case is marked as failing: {joined}"
        );
    }

    /// The scan of the run's output is bounded like the excerpt's and the
    /// summary's: a stream of failure blocks keeps at most `FAILED_CASE_CAP`
    /// names, says the list is not exhaustive, and reports no `missing` — a
    /// name the cap dropped would otherwise read as an accepted case that no
    /// longer fails.
    #[test]
    fn the_failure_scan_is_bounded_and_says_so() {
        let mut stdout = String::new();
        for index in 0..(FAILED_CASE_CAP + 20) {
            stdout.push_str(&made_up_block(index));
        }
        let failed = failed_linked_cases(&stdout);
        assert_eq!(failed.names.len(), FAILED_CASE_CAP, "the cap holds");
        assert_eq!(
            failed.blocks,
            FAILED_CASE_CAP + 20,
            "every block is counted"
        );
        assert!(failed.truncated(), "the report says the cap bit");
        let (lines, outcome) = mark_linked_failures(&stdout, false);
        assert!(
            matches!(outcome, LinkedOutcome::Failed),
            "a truncated scan cannot vouch for the decision, got {outcome:?}"
        );
        let joined = lines.join("\n");
        assert!(joined.contains("not exhaustive"), "{joined}");
        assert!(
            !joined.contains("to fail; this run did not report it"),
            "a dropped name is not read as a missing one: {joined}"
        );
    }

    /// One enormous header line does not become one enormous name. The
    /// captured stdout is bounded by `slua.output-bytes` but one line of it
    /// can be most of that, and a suite or case header carries whatever the
    /// run wrote after its marker, so each half is cut the way the excerpt's
    /// and the summary's lines are cut — without the cut, a run whose output
    /// is one long line would turn that line into a `String` of its own.
    #[test]
    fn an_enormous_case_header_is_cut_not_kept_whole() {
        let enormous = "x".repeat(1_000_000);
        let stdout = format!("TEST SUITE: {enormous}\nTEST CASE:  {enormous}\n");
        let failed = failed_linked_cases(&stdout);
        assert_eq!(failed.names.len(), 1, "the two headers are one name");
        let name = &failed.names[0];
        let bound = 2 * (FAILED_CASE_NAME_CHARS + 3) + 1;
        assert!(
            name.chars().count() <= bound,
            "the name is cut at {} characters, not kept whole: {}",
            bound,
            name.chars().count()
        );
        assert!(name.ends_with("..."), "both halves are marked as cut");
        assert!(
            !name.contains(&enormous[..1000]),
            "the body of the line is not in the name"
        );
    }

    /// One case is one name whatever its blocks look like: the crashing case
    /// writes two blocks and a subcase line, and a header with no suite
    /// before it, or a suite with no case after it, names nothing.
    #[test]
    fn one_case_is_one_name_whatever_its_blocks_look_like() {
        let failed = failed_linked_cases(&recorded_linked_stdout(3));
        assert_eq!(
            failed.names.len(),
            EXPECTED_LINKED_FAILURES.len(),
            "three cases from four blocks: {:?}",
            failed.names
        );
        assert_eq!(failed.blocks, 4, "the run wrote four failure blocks");
        assert!(!failed.truncated(), "four blocks fit the cap");
        let orphan = failed_linked_cases("TEST CASE:  Orphan\n");
        assert!(
            orphan.names.is_empty(),
            "a case with no suite is not nameable"
        );
        let bare = failed_linked_cases("TEST SUITE: Bare\n");
        assert!(bare.names.is_empty(), "a suite with no case names nothing");
    }

    /// The pointer every expected-failure line carries resolves: the decision
    /// file exists in the repository and names each of the three cases the
    /// way the run does, so the marking cannot outlive its own authority.
    #[test]
    fn the_decision_the_report_points_at_exists_and_names_the_three() {
        let path = crate::repo_root().join(LINKED_FAILURE_DECISION);
        assert!(
            path.is_file(),
            "{} is not in the repository, so the report's pointer is stale",
            LINKED_FAILURE_DECISION
        );
        let text = fs::read_to_string(&path).expect("the decision reads as UTF-8");
        for name in EXPECTED_LINKED_FAILURES {
            assert!(
                text.contains(*name),
                "the decision does not name {name}, so the marking is not its own"
            );
        }
    }

    /// The two linked outcomes that fail the command, and the three that stay
    /// reported evidence (Q293 self-review, check 7, against the past-review
    /// rule that a linked failure reaches the gate). A linked regression the
    /// decision does not cover must not ship as display text, and neither must
    /// a run that could not be reported at all, while a run that passes, a run
    /// that fails only in the accepted cases, and a configuration this host
    /// does not have must not fail it.
    #[test]
    fn only_a_failure_outside_the_decision_fails_the_command() {
        for outcome in [
            LinkedOutcome::Passed,
            LinkedOutcome::Accepted,
            LinkedOutcome::Unavailable,
        ] {
            let (verdict, problem) = linked_report(&outcome);
            assert!(
                problem.is_none(),
                "{outcome:?} is reported evidence and does not fail the command"
            );
            assert!(
                verdict.contains("reported evidence") || verdict.contains("evidence absent"),
                "{outcome:?} still says what it reported: {verdict}"
            );
        }
        for outcome in [LinkedOutcome::Failed, LinkedOutcome::Uncaptured] {
            let (verdict, problem) = linked_report(&outcome);
            assert!(
                problem.is_some(),
                "{outcome:?} fails the command rather than printing as display text"
            );
            assert!(
                !verdict.contains("reported evidence") && !verdict.contains("evidence absent"),
                "{outcome:?} is not called evidence: {verdict}"
            );
            let problem = problem.expect("the assertion above proved it is there");
            assert!(
                problem.contains(LINKED_FAILURE_DECISION),
                "the error names the decision the report's lines point at: {problem}"
            );
        }
    }

    /// The two stages the linked side can stop at, and the outcomes they
    /// report (Q293 self-review, check 7 of the second round): an artifact
    /// this host could not produce stays absent evidence, and a run of an
    /// artifact it did produce that could not be reported fails the command,
    /// because the tree-default run fails on the same error from the same
    /// `run_one`. Reaching the run stage through `linked_run` needs a CMake
    /// configure this repository does not require of its hosts, so the test
    /// drives the classifier the production path calls and the mapping that
    /// turns its outcome into the command's error.
    #[test]
    fn a_linked_run_that_could_not_be_reported_fails_the_command() {
        let (lines, outcome) = linked_stopped(
            LinkedStage::Run,
            "the conformance binary ran past 3600 seconds; it was stopped",
        );
        assert_eq!(lines.len(), 2, "the reason, and what it means for the row");
        assert!(
            lines[0].contains("could not be reported") && lines[0].contains("3600 seconds"),
            "the first line carries the reason: {:?}",
            lines[0]
        );
        assert!(
            matches!(outcome, LinkedOutcome::Uncaptured),
            "a run that could not be reported is not absent evidence: {outcome:?}"
        );
        let (verdict, problem) = linked_report(&outcome);
        assert!(problem.is_some(), "the command fails on it: {verdict}");
        assert!(
            !verdict.contains("reported evidence") && !verdict.contains("evidence absent"),
            "and the verdict does not call a lost run evidence: {verdict}"
        );

        let (build_lines, build) = linked_stopped(LinkedStage::Build, "no CMake on this host");
        assert_eq!(build_lines.len(), 2);
        assert!(
            build_lines[0].contains("could not be produced"),
            "the build stage says what it could not produce: {:?}",
            build_lines[0]
        );
        assert!(
            matches!(build, LinkedOutcome::Unavailable),
            "a configuration this host lacks is still absent evidence: {build:?}"
        );
        assert!(
            linked_report(&build).1.is_none(),
            "and still does not fail the command"
        );
    }

    /// A real `run_one` failure on the linked side, driven through the
    /// function `linked_run` calls for that stage (Q293 self-review, check 7
    /// of the second round): a binary that cannot be started is a run this
    /// host could not report, not a configuration it lacks, so the outcome is
    /// `Uncaptured` and the command fails on it. The reason the line carries
    /// is the one `run_one` produced, not one the test made up.
    #[test]
    fn a_linked_run_that_cannot_start_fails_the_command_through_the_run_stage() {
        let scratch = ScratchTree::new("linked-run-stage");
        let missing = scratch.0.join("no-such-conformance-binary");
        let Err((lines, outcome)) = linked_run_report(&missing, &scratch.0) else {
            panic!("a binary that cannot be started must stop the linked run");
        };
        assert_eq!(lines.len(), 2, "the reason, and what it means for the row");
        assert!(
            lines[0].contains("could not be reported"),
            "the line names the stage: {:?}",
            lines[0]
        );
        assert!(
            lines[0].contains("could not start"),
            "and carries the reason `run_one` produced: {:?}",
            lines[0]
        );
        assert!(
            matches!(outcome, LinkedOutcome::Uncaptured),
            "a run that cannot be reported is not absent evidence: {outcome:?}"
        );
        assert!(
            linked_report(&outcome).1.is_some(),
            "so the command fails on it"
        );
    }

    /// The case-list scan is bounded the way the failure excerpt's and the
    /// reported summary's collections are (Q293 self-review): the capture is
    /// outside input bounded only by `slua.output-bytes`, and a list of short
    /// lines becomes one `String` per line, so the scan refuses past
    /// `LIST_MAX_ENTRIES` through `slua.list-entries` instead of growing with
    /// the stream. The refusal is a refusal and not a truncation, because the
    /// binary's own case count is compared against the names it collected, and
    /// the two checks the bound did not replace still fire.
    #[test]
    fn the_case_list_scan_refuses_past_its_entry_bound() {
        // A `--list_content` capture of `names` cases: the rule, the names,
        // then the count line the binary writes, which is what ends the list.
        fn list_of(count_line: &str, names: usize) -> String {
            let mut text = String::from(RULE);
            text.push('\n');
            for index in 0..names {
                text.push_str(&format!("case {index}\n"));
            }
            text.push_str(&format!("{count_line} {names}\n"));
            text
        }

        let count_line = "[doctest] unskipped test cases passing the current filters:";
        let bound: usize = usize::try_from(LIST_MAX_ENTRIES).expect("the bound fits a usize");
        let listed =
            parse_case_list(&list_of(count_line, bound)).expect("a list at the bound parses");
        assert_eq!(listed.len(), bound, "the bound itself is kept");
        assert_eq!(listed[0], "case 0", "the first name is kept");
        assert_eq!(
            listed[bound - 1],
            format!("case {}", bound - 1),
            "the last name at the bound is kept"
        );

        // One name past the bound, inside the list and before the count line
        // that ends it.
        let problem = parse_case_list(&list_of(count_line, bound + 1))
            .expect_err("the name past the bound is refused before it is kept");
        assert!(
            problem.contains(ferroan_diag::SLUA_LIST_ENTRIES),
            "the refusal names the limit id: {problem}"
        );
        assert!(
            problem.contains(&LIST_MAX_ENTRIES.to_string()),
            "the refusal names the bound: {problem}"
        );

        // The bound did not replace the three checks the list already had.
        let disagreeing = format!("{RULE}\none\ntwo\n{count_line} 3\n");
        assert!(
            parse_case_list(&disagreeing).is_err(),
            "the reported count still has to agree with the names"
        );
        let no_count = format!("{RULE}\none\ntwo\n");
        assert!(
            parse_case_list(&no_count).is_err(),
            "the count line is still required"
        );
        let empty = format!("{RULE}\n{count_line} 0\n");
        assert!(
            parse_case_list(&empty).is_err(),
            "an empty list is still refused"
        );
    }
}
