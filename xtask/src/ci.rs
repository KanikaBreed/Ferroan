// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT

//! Pull-request scope, the live-job gate, and the sqlite3 install step.
//!
//! `cargo xtask ci scope` writes `docs_only=true` or `docs_only=false` and
//! `folded=true` or `folded=false` to `GITHUB_OUTPUT` (or stdout when that
//! variable is unset). A `pull_request` and a `merge_group` batch are
//! classified the same way, each against the base the event carries. A push,
//! a schedule, a manual run, a missing base, and a fetch or diff failure are
//! not documentation-only, so the full suite still runs.
//!
//! `folded` says whether the `fold-entries` staleness check runs (D-Q797).
//! It is true on a push, a schedule, a manual run and a missing base, where
//! every generated section is checked, and on a pull request or a batch only
//! when the diff touches one of the three documents `fold-entries` writes or
//! the fold task's own source `xtask/src/fold.rs`: the gate covers the
//! producer as well as the products, because a change to the joins, the
//! entry ordering, the link re-relativisation or the refusals can leave
//! every document unequal to what its entries fold to while the diff
//! touches none of them. A pull request that adds entry files only therefore
//! never fails on a section its own diff did not touch: the manager's daily
//! fold pull request, which touches the documents, and the nightly run carry
//! the check. The rest of `xtask/` cannot change what an entry folds to, so
//! it does not turn the check on.
//!
//! `cargo xtask ci gate` is the required check `live (ubuntu-latest)`. On a
//! `merge_group` batch, a push to `main`, a schedule and a manual run it
//! fails unless every parallel live job succeeded, and a documentation-only
//! run succeeds only when those jobs were skipped. On a `pull_request` the
//! nine work jobs are skipped by design and the full harness runs in the
//! merge queue and after the landing, so the gate takes a quick path: it
//! succeeds when the scope job succeeded and every work job was skipped, and
//! prints the note the job summary carries.
//!
//! `cargo xtask ci ensure-sqlite` installs the `sqlite3` command when it is
//! missing and `apt-get` is on `PATH`. When `sqlite3` is already present it
//! does nothing, which is the Arch runner (no `apt-get`).

use std::env;
use std::fs::OpenOptions;
use std::io::Write;
use std::path::Path;
use std::process::{Command, ExitCode};

/// Markdown a program reads. A search of `xtask/src` and the crates' test code
/// on 15 December 2026 (D-Q790 moved the shared lists into entry folders)
/// found these and no others: the pin and the Tranquillity cache key, the root
/// readme, and the eight entry folders — the limit-id gate and the crates that
/// pin bounds to rows read `docs/limits/<id>.md`, `cargo xtask docs` prints
/// `docs/testing/oracles/` (its real-tree test parses the limits and decisions
/// tables), and `cargo xtask fold-entries` reads the last three, writing them
/// into the generated sections of the three documents it folds (D-Q797). The
/// `entries/` folders beside a crate or tool README are not here: no program
/// reads them, so a pull request that edits only one is documentation-only.
const PROGRAM_READ: &[&str] = &["README.md", "docs/REFERENCES.md"];
const PROGRAM_READ_FOLDERS: &[&str] = &[
    "docs/limits/",
    "docs/decisions/",
    "docs/tranquillity-bugs/",
    "docs/testing/oracles/",
    "notice/",
    "docs/architecture/entries/",
    "docs/testing/entries/",
    "tools/script-oracle/naming/",
];

/// True when every path is Markdown and none is a file a program reads.
/// An empty list is false.
pub(crate) fn paths_are_docs_only(paths: &str) -> bool {
    let mut found = false;
    for path in paths.lines() {
        let path = path.trim();
        if path.is_empty() {
            continue;
        }
        found = true;
        if !path.ends_with(".md")
            || PROGRAM_READ.contains(&path)
            || PROGRAM_READ_FOLDERS
                .iter()
                .any(|folder| path.starts_with(folder))
        {
            return false;
        }
    }
    found
}

/// A `pull_request` or a `merge_group` batch plus a base revision can be
/// documentation-only. Anything else, including a diff that could not be
/// read, is not.
pub(crate) fn documentation_only(event: &str, base_sha: &str, diff: Result<&str, ()>) -> bool {
    if !matches!(event, "pull_request" | "merge_group") || !is_full_sha(base_sha) {
        return false;
    }
    match diff {
        Ok(paths) => paths_are_docs_only(paths),
        Err(()) => false,
    }
}

fn is_full_sha(text: &str) -> bool {
    text.len() == 40 && text.bytes().all(|byte| byte.is_ascii_hexdigit())
}

pub(crate) fn scope() -> ExitCode {
    let event = env::var("EVENT_NAME").unwrap_or_default();
    let base = env::var("BASE_SHA").unwrap_or_default();
    let github_output = env::var_os("GITHUB_OUTPUT");
    let output = github_output.as_deref().map(Path::new);
    match scope_run(&event, &base, output) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("ci scope: {error}");
            ExitCode::FAILURE
        }
    }
}

/// The scope task's body with its three inputs passed in, the way `gate()`
/// delegates to `evaluate_for_event()`: the event name, the base the event
/// carries, and the file `GITHUB_OUTPUT` names, `None` printing to stdout.
/// The two output names, their spellings and the order they are written in
/// live in the pair list below and nowhere else, so a test drives this
/// function and pins all three. Nothing between `scope()` and the file used
/// to pin them, and an empty `folded` would skip the workflow's staleness
/// step while leaving `FERROAN_FOLD_REAL_TREE` empty, which skips the
/// real-tree fold test with it — the whole gate off and CI green.
fn scope_run(event: &str, base: &str, output: Option<&Path>) -> Result<(), String> {
    let scoped = matches!(event, "pull_request" | "merge_group") && is_full_sha(base);
    let changed = if scoped {
        match changed_paths(base) {
            Ok(paths) => Some(paths),
            Err(error) => {
                eprintln!("ci scope: {error}");
                None
            }
        }
    } else {
        None
    };
    let docs_only = documentation_only(event, base, changed.as_deref().ok_or(()));
    let folded = !scoped || needs_fold_check(changed.as_deref());
    write_outputs(&[("docs_only", docs_only), ("folded", folded)], output)
}

/// The fold task's own source: the producer of every generated section.
/// The joins, the entry ordering, the link re-relativisation, the refusals
/// and the document table all live there, so a diff touching it can leave
/// the three documents no longer equal to what their entries fold to while
/// touching none of them. The staleness check must run on such a diff, or
/// the change lands with CI green and the documents only show stale on the
/// post-merge run or the next daily fold, by which time they have been
/// silently rewritten.
const FOLD_PRODUCER: &str = "xtask/src/fold.rs";

/// True when any changed path is one of the documents
/// `cargo xtask fold-entries` writes. The documents are read from the fold
/// task's own table, so a document added there is covered here too.
pub(crate) fn paths_touch_a_folded_document(paths: &str) -> bool {
    paths
        .lines()
        .any(|line| crate::fold::DOCS.iter().any(|doc| doc.path == line.trim()))
}

/// True when any changed path is the fold task's own source. The rest of
/// `xtask/` is not here: no other source file changes what an entry folds
/// to, and turning the check on for them would fail an item pull request
/// that registers its own task and adds its entry file on a section its own
/// diff did not touch.
pub(crate) fn paths_touch_the_fold_producer(paths: &str) -> bool {
    paths.lines().any(|line| line.trim() == FOLD_PRODUCER)
}

/// Whether the staleness check runs for a pull request or a batch whose diff
/// is known: when the diff touches one of the three documents or the
/// producer itself. A missing diff cannot say whether a generated section
/// is touched, so the check runs rather than being skipped on a guess.
pub(crate) fn needs_fold_check(changed: Option<&str>) -> bool {
    changed.is_none_or(|paths| {
        paths_touch_a_folded_document(paths) || paths_touch_the_fold_producer(paths)
    })
}

/// `--no-renames` lists a renamed source file under its old name, so a rename
/// from code to Markdown does not look like a documentation-only change. On a
/// `merge_group` run the checkout is the batch merge commit, so `HEAD` is the
/// batch head (`github.event.merge_group.head_sha`) and `base HEAD` is the
/// batch diff.
fn changed_paths(base: &str) -> Result<String, String> {
    let fetch = Command::new("git")
        .args(["fetch", "--no-tags", "--depth=1", "origin", base])
        .output()
        .map_err(|error| format!("could not run git fetch: {error}"))?;
    if !fetch.status.success() {
        return Err("git fetch of the base revision failed".to_string());
    }
    let diff = Command::new("git")
        .args(["diff", "--name-only", "--no-renames", base, "HEAD"])
        .output()
        .map_err(|error| format!("could not run git diff: {error}"))?;
    if !diff.status.success() {
        return Err("git diff against the base revision failed".to_string());
    }
    String::from_utf8(diff.stdout).map_err(|_| "git diff output is not UTF-8".to_string())
}

/// One `name=value` line per output, appended to `output` when the workflow
/// names a file and printed to stdout when it does not. The file is opened in
/// append mode because GitHub gives every step the same `GITHUB_OUTPUT`.
fn write_outputs(values: &[(&str, bool)], output: Option<&Path>) -> Result<(), String> {
    let mut lines = String::new();
    for (name, value) in values {
        lines.push_str(&format!(
            "{name}={}\n",
            if *value { "true" } else { "false" }
        ));
    }
    match output {
        Some(path) => {
            let mut file = OpenOptions::new()
                .create(true)
                .append(true)
                .open(path)
                .map_err(|error| format!("could not append GITHUB_OUTPUT: {error}"))?;
            file.write_all(lines.as_bytes())
                .map_err(|error| format!("could not write GITHUB_OUTPUT: {error}"))?;
        }
        None => print!("{lines}"),
    }
    Ok(())
}

/// The direct dependencies of the required live gate, one entry per parallel
/// work job. Q591c split the old `scenarios` job into `scenarios_region`,
/// `scenarios_services` and `scenarios_harness`; the gate env names are the
/// job ids upper-cased, which is the pairing
/// `the_required_gate_reads_each_result_and_the_services_blocks_are_disjoint`
/// checks against the workflow.
const LIVE_JOBS: [&str; 9] = [
    "SCENARIOS_REGION",
    "SCENARIOS_SERVICES",
    "SCENARIOS_HARNESS",
    "FERROBOT",
    "MEMORY",
    "SERVICES_REGION",
    "SERVICES_GRID",
    "SERVICES_ASSETS",
    "IMAGES",
];

/// Check each direct dependency of the required live gate.
fn evaluate(scope: &str, docs_only: &str, jobs: &[(&str, String)]) -> Result<(), String> {
    if scope != "success" {
        return Err(format!("live scope result: {scope}"));
    }
    let expected = if docs_only == "true" {
        "skipped"
    } else {
        "success"
    };
    for (name, actual) in jobs {
        if actual != expected {
            return Err(format!("{name} result: {actual} (expected {expected})"));
        }
    }
    Ok(())
}

/// The note the pull-request quick path prints and puts in the job summary.
const QUICK_PATH_NOTE: &str = "Pull request: the full live harness runs on the merge queue, on every push to main, on the nightly schedule and on a manual run; the nine live jobs were skipped here.";

/// The quick path on a `pull_request`: the scope job must have succeeded and
/// every work job must have been skipped, because a pull request never runs
/// the full harness. Any other result means a work job ran where it should
/// not have, or the gate misread its inputs.
fn evaluate_pull_request(scope: &str, jobs: &[(&str, String)]) -> Result<(), String> {
    if scope != "success" {
        return Err(format!("live scope result: {scope}"));
    }
    for (name, actual) in jobs {
        if actual != "skipped" {
            return Err(format!(
                "{name} result: {actual} (expected skipped on a pull request)"
            ));
        }
    }
    Ok(())
}

/// The gate's dispatch on the workflow event name: the quick path on a
/// `pull_request`, the strict path on any other event. A missing `EVENT_NAME`
/// arrives here as the empty string and takes the strict path, so a hand run
/// fails closed instead of guessing the quick path.
fn evaluate_for_event(
    event: &str,
    scope: &str,
    docs_only: &str,
    jobs: &[(&str, String)],
) -> Result<(), String> {
    if event == "pull_request" {
        evaluate_pull_request(scope, jobs)
    } else {
        evaluate(scope, docs_only, jobs)
    }
}

pub(crate) fn gate() -> ExitCode {
    let read = |name: &str| env::var(name).map_err(|_| format!("{name} is not set"));
    // A missing EVENT_NAME takes the strict path, so a hand run fails closed
    // instead of guessing the quick path.
    let event = env::var("EVENT_NAME").unwrap_or_default();
    let result = (|| {
        let mut jobs = Vec::with_capacity(LIVE_JOBS.len());
        for name in LIVE_JOBS {
            jobs.push((name, read(name)?));
        }
        evaluate_for_event(&event, &read("SCOPE")?, &read("DOCS_ONLY")?, &jobs)
    })();
    match result {
        Ok(()) => {
            if event == "pull_request" {
                println!("{QUICK_PATH_NOTE}");
                // Best effort: a summary that cannot be written never fails
                // the required check.
                if let Err(error) = crate::memory::publish_summary(
                    "Live gate (pull request)",
                    &[QUICK_PATH_NOTE.to_string()],
                ) {
                    eprintln!("ci gate: {error}");
                }
            }
            ExitCode::SUCCESS
        }
        Err(error) => {
            eprintln!("{error}");
            ExitCode::FAILURE
        }
    }
}

/// What `ensure-sqlite` does. Tests call this; they do not run `apt-get`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum SqliteInstall {
    /// `sqlite3` is already on `PATH`.
    Present,
    /// Install it with `apt-get`.
    Apt,
}

/// `Present` when `sqlite3` is on `PATH`. `Apt` when it is missing and
/// `apt-get` exists. An error when neither exists, which is an Arch machine
/// that has not installed the `sqlite3` command.
pub(crate) fn sqlite_install(
    has_sqlite: bool,
    has_apt: bool,
) -> Result<SqliteInstall, &'static str> {
    if has_sqlite {
        Ok(SqliteInstall::Present)
    } else if has_apt {
        Ok(SqliteInstall::Apt)
    } else {
        Err("sqlite3 is not installed and apt-get is not available")
    }
}

pub(crate) fn ensure_sqlite() -> ExitCode {
    let choice = match sqlite_install(command_on_path("sqlite3"), command_on_path("apt-get")) {
        Ok(choice) => choice,
        Err(error) => {
            eprintln!("ci ensure-sqlite: {error}");
            return ExitCode::FAILURE;
        }
    };
    match choice {
        SqliteInstall::Present => ExitCode::SUCCESS,
        SqliteInstall::Apt => match apt_install_sqlite() {
            Ok(()) => ExitCode::SUCCESS,
            Err(error) => {
                eprintln!("ci ensure-sqlite: {error}");
                ExitCode::FAILURE
            }
        },
    }
}

fn command_on_path(name: &str) -> bool {
    let Some(path) = env::var_os("PATH") else {
        return false;
    };
    env::split_paths(&path).any(|dir| dir.join(name).is_file())
}

fn apt_install_sqlite() -> Result<(), String> {
    run_apt(&["update"], "apt-get failed to install sqlite3")?;
    run_apt(
        &["install", "-y", "sqlite3"],
        "apt-get failed to install sqlite3",
    )
}

/// `Present` when `mysql` and `psql` are both on `PATH`. `Apt` when either is
/// missing and `apt-get` exists.
pub(crate) fn db_client_install(
    has_mysql: bool,
    has_psql: bool,
    has_apt: bool,
) -> Result<SqliteInstall, &'static str> {
    if has_mysql && has_psql {
        Ok(SqliteInstall::Present)
    } else if has_apt {
        Ok(SqliteInstall::Apt)
    } else {
        Err("mysql and psql are not both installed and apt-get is not available")
    }
}

pub(crate) fn ensure_db_clients() -> ExitCode {
    let choice = match db_client_install(
        command_on_path("mysql"),
        command_on_path("psql"),
        command_on_path("apt-get"),
    ) {
        Ok(choice) => choice,
        Err(error) => {
            eprintln!("ci ensure-db-clients: {error}");
            return ExitCode::FAILURE;
        }
    };
    match choice {
        SqliteInstall::Present => ExitCode::SUCCESS,
        SqliteInstall::Apt => match apt_install_db_clients() {
            Ok(()) => ExitCode::SUCCESS,
            Err(error) => {
                eprintln!("ci ensure-db-clients: {error}");
                ExitCode::FAILURE
            }
        },
    }
}

fn apt_install_db_clients() -> Result<(), String> {
    run_apt(&["update"], "apt-get failed to install mysql and psql")?;
    run_apt(
        &["install", "-y", "mysql-client", "postgresql-client"],
        "apt-get failed to install mysql and psql",
    )
}

fn run_apt(args: &[&str], failure: &str) -> Result<(), String> {
    let status = Command::new("sudo")
        .args(["-n", "apt-get"])
        .args(args)
        .env("DEBIAN_FRONTEND", "noninteractive")
        .status()
        .map_err(|error| format!("could not run apt-get: {error}"))?;
    if status.success() {
        Ok(())
    } else {
        Err(failure.to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::{
        LIVE_JOBS, PROGRAM_READ_FOLDERS, SqliteInstall, db_client_install, documentation_only,
        evaluate, evaluate_for_event, evaluate_pull_request, needs_fold_check, paths_are_docs_only,
        paths_touch_a_folded_document, paths_touch_the_fold_producer, scope_run, sqlite_install,
    };

    #[test]
    fn documentation_only_paths_skip_the_live_run() {
        assert!(paths_are_docs_only("docs/TESTING.md\ndocs/LIVE.md\n"));
        assert!(paths_are_docs_only("crates/ferroan-region/README.md\n"));
        assert!(!paths_are_docs_only(""));
        assert!(!paths_are_docs_only("README.md\n"));
        assert!(!paths_are_docs_only("docs/REFERENCES.md\n"));
        assert!(paths_are_docs_only("docs/LIMITS.md\n"));
        assert!(!paths_are_docs_only("docs/limits/avatar.rows.md\n"));
        assert!(!paths_are_docs_only("notice/q256-tools-script-oracle.md\n"));
        assert!(!paths_are_docs_only(
            "docs/decisions/D-Q790-docs-one-file-per-entry.md\n"
        ));
        assert!(!paths_are_docs_only("docs/TESTING.md\nxtask/src/main.rs\n"));
        assert!(!paths_are_docs_only(
            "docs/TESTING.md\n.github/workflows/live.yml\n"
        ));
        // The three entry folders Q797 added are read by `fold-entries`.
        assert!(!paths_are_docs_only(
            "docs/architecture/entries/implemented/001-ferroan-types.md\n"
        ));
        assert!(!paths_are_docs_only(
            "docs/testing/entries/honest-status/001-x.md\n"
        ));
        assert!(!paths_are_docs_only(
            "tools/script-oracle/naming/001-bot.md\n"
        ));
    }

    #[test]
    fn the_fold_staleness_check_runs_when_a_document_or_the_producer_changes() {
        // Every document the fold writes, read from its own table.
        for doc in crate::fold::DOCS {
            assert!(paths_touch_a_folded_document(doc.path));
            assert!(paths_touch_a_folded_document(&format!(
                "x\ntext\n{}",
                doc.path
            )));
        }
        assert!(!paths_touch_a_folded_document(""));
        assert!(!paths_touch_a_folded_document("docs/LIMITS.md\n"));
        // An item pull request adds entry files and never touches a
        // generated section, so the check stays off for it (D-Q797).
        assert!(!needs_fold_check(Some(
            "docs/testing/entries/honest-status/069-x.md\n\
             tools/script-oracle/naming/084-y.md\n"
        )));
        assert!(needs_fold_check(Some("ARCHITECTURE.md\n")));
        assert!(needs_fold_check(Some("docs/TESTING.md\ndocs/LIMITS.md\n")));
        // The producer as well as the products (first-pass review of
        // dbd74b916a, check 4): a diff that changes the joins, the entry
        // ordering, the link re-relativisation or the refusals leaves every
        // document stale while touching none of them, so the check must run
        // on it. A rename's deletion side carries the old path, so moving
        // the file does not slip the gate either.
        assert!(needs_fold_check(Some("xtask/src/fold.rs\n")));
        assert!(needs_fold_check(Some(
            "docs/LIMITS.md\nxtask/src/fold.rs\n"
        )));
        assert!(paths_touch_the_fold_producer("xtask/src/fold.rs"));
        // The rest of the task folder cannot change what an entry folds to,
        // so it does not turn the check on: an item pull request that
        // registers its own task and adds its own entry file stays exempt.
        assert!(!needs_fold_check(Some("xtask/src/memory.rs\n")));
        assert!(!needs_fold_check(Some("xtask/src/main.rs\n")));
        assert!(!paths_touch_the_fold_producer("xtask/src/fold.rs.bak\n"));
        // A diff that could not be read runs the check rather than skipping
        // it on a guess.
        assert!(needs_fold_check(None));
    }

    #[test]
    fn the_fold_entry_folders_are_the_ones_the_scope_rule_names() {
        // The scope rule and the fold must agree on the folders, or a pull
        // request adding an entry file would be classified one way and
        // folded another.
        for doc in crate::fold::DOCS {
            assert!(
                PROGRAM_READ_FOLDERS.iter().any(|folder| {
                    let folder = folder.trim_end_matches('/');
                    doc.root == folder || doc.root.starts_with(&format!("{folder}/"))
                }),
                "{} is not a program-read folder",
                doc.root
            );
        }
    }

    #[test]
    fn a_push_or_a_schedule_is_not_documentation_only() {
        let paths = "docs/TESTING.md\n";
        let sha = "a".repeat(40);
        assert!(!documentation_only("push", &sha, Ok(paths)));
        assert!(!documentation_only("schedule", &sha, Ok(paths)));
        assert!(!documentation_only("workflow_dispatch", &sha, Ok(paths)));
        assert!(!documentation_only("pull_request", "", Ok(paths)));
        assert!(!documentation_only("pull_request", &sha, Err(())));
        assert!(documentation_only("pull_request", &sha, Ok(paths)));
    }

    #[test]
    fn the_scope_task_writes_both_outputs_in_the_order_the_workflow_reads() {
        // The workflow decides the staleness step from
        // `steps.scope.outputs.folded` and sets `FERROAN_FOLD_REAL_TREE` from
        // it, so a pair dropped, renamed or mis-spelled between `scope()` and
        // the file turns the whole fold gate off while CI stays green: an
        // empty `folded` skips the step, and the real-tree fold test skips
        // with it. Nothing between the two used to pin the pair list, so the
        // test drives the function `scope()` delegates to and asserts the
        // file's whole content — both names, both spellings and their order.
        let dir = ferroan_testkit::TempDir::new("ferroan-ci-scope");
        let path = dir.path().join("github_output");
        // A missing event name is a push, a schedule, a manual run or a hand
        // run: neither output is documentation-only and the check runs.
        assert!(scope_run("", "", Some(&path)).is_ok());
        assert_eq!(
            std::fs::read_to_string(&path).expect("read the output file"),
            "docs_only=false\nfolded=true\n"
        );
        // A `pull_request` whose base is not a full sha is unscoped the same
        // way, and the writer appends to the file GitHub gives every step.
        assert!(scope_run("pull_request", "", Some(&path)).is_ok());
        assert_eq!(
            std::fs::read_to_string(&path).expect("read the output file"),
            "docs_only=false\nfolded=true\ndocs_only=false\nfolded=true\n"
        );
    }

    #[test]
    fn a_merge_group_batch_is_classified_like_a_pull_request() {
        let paths = "docs/TESTING.md\n";
        let sha = "a".repeat(40);
        assert!(documentation_only("merge_group", &sha, Ok(paths)));
        assert!(!documentation_only("merge_group", "", Ok(paths)));
        assert!(!documentation_only("merge_group", &sha, Err(())));
        assert!(!documentation_only(
            "merge_group",
            &sha,
            Ok("docs/TESTING.md\nxtask/src/ci.rs\n")
        ));
    }

    #[test]
    fn the_live_gate_fails_when_any_parallel_job_fails() {
        let mut jobs = LIVE_JOBS.map(|name| (name, String::from("success")));
        assert!(evaluate("success", "false", &jobs).is_ok());
        for i in 0..jobs.len() {
            for bad in ["failure", "cancelled", "skipped"] {
                jobs[i].1 = bad.into();
                assert!(
                    evaluate("success", "false", &jobs).is_err(),
                    "{} {bad}",
                    jobs[i].0
                );
            }
            jobs[i].1 = "success".into();
        }
        let mut skipped = LIVE_JOBS.map(|name| (name, String::from("skipped")));
        assert!(evaluate("failure", "true", &skipped).is_err());
        assert!(evaluate("success", "true", &skipped).is_ok());
        skipped[0].1 = "success".into();
        assert!(evaluate("success", "true", &skipped).is_err());
    }

    #[test]
    fn the_pull_request_gate_passes_only_when_every_live_job_was_skipped() {
        let mut jobs = LIVE_JOBS.map(|name| (name, String::from("skipped")));
        assert!(evaluate_pull_request("success", &jobs).is_ok());
        // A scope job that did not succeed fails the quick path closed.
        assert!(evaluate_pull_request("failure", &jobs).is_err());
        assert!(evaluate_pull_request("skipped", &jobs).is_err());
        for i in 0..jobs.len() {
            for bad in ["success", "failure", "cancelled"] {
                jobs[i].1 = bad.into();
                assert!(
                    evaluate_pull_request("success", &jobs).is_err(),
                    "{} {bad}",
                    jobs[i].0
                );
            }
            jobs[i].1 = "skipped".into();
        }
    }

    #[test]
    fn the_gate_takes_the_quick_path_only_on_a_pull_request() {
        let skipped = LIVE_JOBS.map(|name| (name, String::from("skipped")));
        // The quick path: the scope job succeeded and every work job was
        // skipped. The strict path with a non-docs-only change would have
        // failed on the skipped jobs, so passing here proves the dispatch.
        assert!(evaluate_for_event("pull_request", "success", "false", &skipped).is_ok());
        // A scope that did not succeed fails the quick path closed.
        assert!(evaluate_for_event("pull_request", "failure", "false", &skipped).is_err());
        assert!(evaluate_for_event("pull_request", "skipped", "false", &skipped).is_err());
        // A work job that ran where it should have been skipped fails it: the
        // quick path accepts nothing but all skipped.
        let mut ran = skipped;
        for i in 0..ran.len() {
            ran[i].1 = String::from("success");
            assert!(
                evaluate_for_event("pull_request", "success", "false", &ran).is_err(),
                "{} ran",
                ran[i].0
            );
            ran[i].1 = String::from("skipped");
        }
    }

    #[test]
    fn the_gate_takes_the_strict_path_on_every_other_event() {
        let mut jobs = LIVE_JOBS.map(|name| (name, String::from("success")));
        // The empty string is what a missing EVENT_NAME arrives as: the
        // strict path, so a hand run fails closed instead of guessing the
        // quick path. The quick path would have failed on the running jobs.
        for event in ["merge_group", "push", "schedule", "workflow_dispatch", ""] {
            assert!(
                evaluate_for_event(event, "success", "false", &jobs).is_ok(),
                "{event}"
            );
            // A skipped work job fails the strict path when the change is not
            // documentation-only...
            jobs[0].1 = String::from("skipped");
            assert!(
                evaluate_for_event(event, "success", "false", &jobs).is_err(),
                "{event}"
            );
            // ...and on a documentation-only change the strict path expects
            // every work job skipped, so all skipped passes.
            let all_skipped = LIVE_JOBS.map(|name| (name, String::from("skipped")));
            assert!(
                evaluate_for_event(event, "success", "true", &all_skipped).is_ok(),
                "{event}"
            );
            jobs[0].1 = String::from("success");
            // A scope that did not succeed fails the strict path closed.
            assert!(
                evaluate_for_event(event, "failure", "false", &jobs).is_err(),
                "{event}"
            );
        }
    }

    #[test]
    fn the_required_gate_reads_each_result_and_the_services_blocks_are_disjoint() {
        let workflow = include_str!("../../.github/workflows/live.yml");
        let (_, gate) = workflow.split_once("\n  live:\n").unwrap();
        let needs = gate
            .lines()
            .find_map(|line| line.trim().strip_prefix("needs: [")?.strip_suffix(']'))
            .unwrap();
        let mut bases = std::collections::BTreeSet::new();
        for var in LIVE_JOBS {
            let job = var.to_ascii_lowercase();
            assert!(needs.split(", ").any(|needed| needed == job));
            assert!(gate.contains(&format!("{var}: ${{{{ needs.{job}.result }}}}")));
            if job.starts_with("services_") {
                let (_, rest) = workflow.split_once(&format!("\n  {job}:\n")).unwrap();
                let body = rest.split_once("\n\n").unwrap().0;
                assert!(body.contains("needs: scope"));
                let base: u16 = body
                    .lines()
                    .find_map(|line| {
                        line.trim()
                            .strip_prefix("FERROAN_LIVE_PORT_BASE: ")?
                            .trim_matches('"')
                            .parse()
                            .ok()
                    })
                    .unwrap();
                assert!((1024..=32736).contains(&base) && base.is_multiple_of(crate::ports::SPAN));
                assert!(bases.insert(base), "reused port base {base}");
            }
        }
    }

    /// The verify commands the split delivered to each area job at Q591c:
    /// 34 to `scenarios_region` and 18 to `scenarios_services`, in the old
    /// job's order. Each area job must still carry every one of them — the
    /// assertion is coverage, not equality — so a new row adds its verify
    /// command to its area job and edits neither list, and only retiring a
    /// command edits them. That keeps this test from becoming the shared
    /// list every oracle pull request would conflict on (the
    /// script_oracle_digests.rs lesson) while still failing when a merge
    /// resolution or an edit drops a command.
    const REGION_VERIFY_BASELINE: [&str; 34] = [
        "cargo xtask sound verify",
        "cargo xtask jolt substeps-verify",
        "cargo xtask jolt config-verify",
        "cargo xtask jolt file-verify",
        "cargo xtask jolt record-verify",
        "cargo xtask access verify",
        "cargo xtask permissions verify",
        "cargo xtask oar verify",
        "cargo xtask oar-owners verify",
        "cargo xtask creator-name verify",
        "cargo xtask skywater verify",
        "cargo xtask vector-render verify",
        "cargo xtask linkset-data verify",
        "cargo xtask oar-parcels verify",
        "cargo xtask parcel-props verify",
        "cargo xtask return verify",
        "cargo xtask parcel-info verify",
        "cargo xtask land-buy verify",
        "cargo xtask oar-assets verify",
        "cargo xtask oar-settings verify",
        "cargo xtask raw32 verify",
        "cargo xtask load-oar-options verify",
        "cargo xtask oar-save verify",
        "cargo xtask iar verify",
        "cargo xtask terrain-member verify",
        "cargo xtask maptile verify",
        "cargo xtask object-media verify",
        "cargo xtask wind verify",
        "cargo xtask region-write verify",
        "cargo xtask estate-access verify",
        "cargo xtask map-refresh verify",
        "cargo xtask sit-oracle verify",
        "cargo xtask sit-height verify",
        "cargo xtask remote-admin verify",
    ];
    const SERVICES_VERIFY_BASELINE: [&str; 18] = [
        "cargo xtask oracle verify",
        "cargo xtask schema verify",
        "cargo xtask config verify",
        "cargo xtask http verify",
        "cargo xtask http status-verify",
        "cargo xtask http auth-verify",
        "cargo xtask avatar appearance-verify",
        "cargo xtask avatar bakes-verify",
        "cargo xtask asset verify",
        "cargo xtask pin3 verify",
        "cargo xtask throttle verify",
        "cargo xtask viewer-bakes verify",
        "cargo xtask presence verify",
        "cargo xtask friends service-verify",
        "cargo xtask mutelist service-verify",
        "cargo xtask friends parse-verify",
        "cargo xtask xmlrpc verify",
        "cargo xtask offlineim parsers-verify",
    ];

    /// Q591c split the old single `scenarios` job into `scenarios_region`,
    /// `scenarios_services` and `scenarios_harness`. The split must keep
    /// every check of the old job: each area job still covers the verify
    /// commands the split delivered to it (the two baselines above), no
    /// `cargo xtask` command runs twice across the family, the two live-run
    /// steps and the CAPS polls stay together in the harness job in their
    /// original order, and each job keeps the scope dependency, the
    /// documentation-only guard and the pull-request guard Q793 added to it.
    #[test]
    fn the_scenarios_split_keeps_every_check_exactly_once() {
        let workflow = include_str!("../../.github/workflows/live.yml");
        for job in [
            "scenarios_region",
            "scenarios_services",
            "scenarios_harness",
        ] {
            let (_, rest) = workflow
                .split_once(&format!("\n  {job}:\n"))
                .unwrap_or_else(|| panic!("job {job} is gone from live.yml"));
            let head = rest.split_once("\n\n").unwrap().0;
            assert!(head.contains("needs: scope"), "{job} lost its scope");
            // The guard is checked by the clauses it carries, not by the whole
            // `if:` line as it stood before the split. Q793 prefixed the
            // documentation-only clause with `github.event_name != 'pull_request'`
            // to keep a pull request from starting the full live harness, and
            // both clauses are things each area job must keep carrying: drop
            // the first and a pull request runs a live harness, drop the second
            // and a documentation-only batch does. Pinning the old spelling
            // would fail on every change to either clause, which is the shared
            // list this test exists to avoid becoming.
            assert!(
                head.contains("needs.scope.outputs.docs_only != 'true'"),
                "{job} lost its documentation-only guard"
            );
            assert!(
                head.contains("github.event_name != 'pull_request'"),
                "{job} lost Q793's pull-request guard, so a pull request would run it"
            );
            assert!(head.contains("timeout-minutes:"), "{job} has no limit");
        }
        let (_, rest) = workflow.split_once("\n  scenarios_region:\n").unwrap();
        let (family, _) = rest.split_once("\n  ferrobot:\n").unwrap();
        let commands: Vec<&str> = family
            .lines()
            .map(str::trim)
            .filter(|line| line.starts_with("cargo xtask "))
            .collect();
        let mut seen = std::collections::BTreeSet::new();
        for command in &commands {
            assert!(
                seen.insert(*command),
                "the split runs {command} in more than one job"
            );
        }
        // Each area job still carries every verify command the split
        // delivered to it: a dropped line — a merge resolution that lost a
        // side, an edit that meant to move rather than delete — fails here.
        let (region_block, after_region) = family
            .split_once("\n  scenarios_services:\n")
            .unwrap_or_else(|| panic!("the services job is gone from the family"));
        let services_block = after_region
            .split_once("\n  scenarios_harness:\n")
            .unwrap_or_else(|| panic!("the harness job is gone from the family"))
            .0;
        let region_cmds: Vec<&str> = region_block
            .lines()
            .map(str::trim)
            .filter(|line| line.starts_with("cargo xtask "))
            .collect();
        let services_cmds: Vec<&str> = services_block
            .lines()
            .map(str::trim)
            .filter(|line| line.starts_with("cargo xtask "))
            .collect();
        for want in REGION_VERIFY_BASELINE {
            assert!(
                region_cmds.contains(&want),
                "the region job lost its baseline verify {want}"
            );
        }
        for want in SERVICES_VERIFY_BASELINE {
            assert!(
                services_cmds.contains(&want),
                "the services job lost its baseline verify {want}"
            );
        }
        // The harness job keeps the old job's two run steps whole, in order.
        let harness = {
            let (_, rest) = workflow.split_once("\n  scenarios_harness:\n").unwrap();
            rest.split_once("\n  ferrobot:\n").unwrap().0
        };
        let runs: Vec<&str> = harness
            .lines()
            .map(str::trim)
            .filter(|line| line.starts_with("cargo xtask "))
            .collect();
        let expected = [
            "cargo xtask live build",
            "cargo xtask live record-twice",
            "cargo xtask live run all",
            "cargo xtask live run all grid",
            "cargo xtask live run neighbour grid",
            "cargo xtask live run uploads",
            "cargo xtask live run caps grid",
            "cargo xtask live run caps grid --region ferroan",
        ];
        let mut at = 0;
        for want in expected {
            let found = runs[at..]
                .iter()
                .position(|line| *line == want)
                .unwrap_or_else(|| panic!("the harness job lost {want}"));
            at += found + 1;
        }
    }

    #[test]
    fn sqlite_is_installed_only_when_it_is_missing() {
        assert_eq!(sqlite_install(true, true), Ok(SqliteInstall::Present));
        assert_eq!(sqlite_install(true, false), Ok(SqliteInstall::Present));
        assert_eq!(sqlite_install(false, true), Ok(SqliteInstall::Apt));
        assert_eq!(
            sqlite_install(false, false),
            Err("sqlite3 is not installed and apt-get is not available")
        );
    }

    #[test]
    fn db_clients_are_installed_only_when_one_is_missing() {
        assert_eq!(
            db_client_install(true, true, true),
            Ok(SqliteInstall::Present)
        );
        assert_eq!(
            db_client_install(true, true, false),
            Ok(SqliteInstall::Present)
        );
        assert_eq!(db_client_install(false, true, true), Ok(SqliteInstall::Apt));
        assert_eq!(db_client_install(true, false, true), Ok(SqliteInstall::Apt));
        assert_eq!(
            db_client_install(false, false, false),
            Err("mysql and psql are not both installed and apt-get is not available")
        );
    }
}
