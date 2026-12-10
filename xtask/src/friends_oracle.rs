// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT

//! Build and run `tools/friends-oracle` against the pinned Tranquillity checkout.
//! Build output goes under `.scratch/`, never into the checkout, and the
//! checkout itself is only read.
//!
//! One oracle serves both suites: `friends` records `POST /friends` and
//! `mutelist` records `POST /mutelist`, each over SQLite, MySQL and PostgreSQL.
//! A backend whose ADO string is unset is skipped with a printed reason, as the
//! other service oracles do.
//!
//! The same binary carries `parse-generate` and `parse-verify`, which record
//! the `Int64` fold the pin's PostgreSQL parameter builder answers for a
//! `bigint` cell. That recording needs no database, so unlike the two service
//! suites it runs wherever the pin checkout does.

use std::fs;
use std::path::PathBuf;
use std::process::ExitCode;

use crate::asset_oracle::{
    checkout_is_clean, dotnet, fail_if_dirty, pinned_and_checked, reference_root,
};

const PROJECT: &str = "tools/friends-oracle/FriendsOracle.csproj";
const ARTIFACTS: &str = ".scratch/friends-oracle/artifacts";
const DLL: &str = "bin/FriendsOracle/release/FriendsOracle.dll";

/// The three modes and the fixture each writes, with the environment variable
/// that carries the MySQL and PostgreSQL connection strings.
const MODES: [(&str, &str, Option<&str>); 3] = [
    ("service", "service.json", None),
    (
        "service-mysql",
        "service-mysql.json",
        Some("FERROAN_FRIENDS_ADO_MYSQL"),
    ),
    (
        "service-postgres",
        "service-postgres.json",
        Some("FERROAN_FRIENDS_ADO_POSTGRES"),
    ),
];

pub fn friends_service(writing: bool) -> ExitCode {
    run("friends", writing)
}

pub fn mutelist_service(writing: bool) -> ExitCode {
    run("mutelist", writing)
}

/// `cargo xtask friends parse-generate` records the folds the pin's
/// `PGSQLManager.CreateParameterValue` answers for a `bigint` and an `integer`
/// cell into `fixtures/friends/dotnet-parse.json`, under the `cases` and
/// `integer_cases` keys; `parse-verify` re-runs the pin and compares the whole
/// file. The Rust tables that hold those answers —
/// `dotnet::int64_parse_takes_the_range_and_the_same_edges` and the regions
/// store's bind fold, on both of its branches — read the file, so none carries
/// a transcribed value.
pub fn parse(writing: bool) -> ExitCode {
    let label = "friends-parse";
    let root = crate::repo_root();
    let reference = match reference_root().and_then(crate::oracle_reference::prepare) {
        Ok(path) => path,
        Err(error) => {
            eprintln!("{label}: {error}");
            return ExitCode::FAILURE;
        }
    };
    let revision = match pinned_and_checked(&root, &reference) {
        Ok(revision) => revision,
        Err(error) => {
            eprintln!("{label}: {error}");
            return ExitCode::FAILURE;
        }
    };
    let artifacts = root.join(ARTIFACTS);
    if let Err(error) = fs::create_dir_all(&artifacts) {
        eprintln!("{label}: could not create {}: {error}", artifacts.display());
        return ExitCode::FAILURE;
    }
    let project = root.join(PROJECT);
    if !dotnet(
        label,
        &root,
        &reference,
        &artifacts,
        &project,
        "build",
        false,
        &[],
    ) {
        return fail_if_dirty(label, &reference);
    }
    if !checkout_is_clean(label, &reference) {
        return ExitCode::FAILURE;
    }
    let dll = artifacts.join(DLL);
    if !dll.is_file() {
        eprintln!("{label}: missing {}", dll.display());
        return ExitCode::FAILURE;
    }
    let action = if writing {
        "parse-generate"
    } else {
        "parse-verify"
    };
    // The probe takes the action, the fixture directory and the revision, in
    // that order, and the directory travels as a path: the two service tasks
    // below pass theirs the same way, and an `args` array of `&str` cannot
    // hold one.
    let directory = root.join("fixtures").join("friends");
    let status = crate::dotnet_ci::command("dotnet")
        .arg(&dll)
        .arg(action)
        .arg(&directory)
        .args(["--revision", &revision])
        .status();
    if !matches!(status, Ok(status) if status.success()) {
        eprintln!("{label}: {action} failed: {status:?}");
        return ExitCode::FAILURE;
    }
    println!("{label}: {action} passed against {revision}");
    ExitCode::SUCCESS
}

fn run(suite: &str, writing: bool) -> ExitCode {
    let root = crate::repo_root();
    let reference = match reference_root().and_then(crate::oracle_reference::prepare) {
        Ok(path) => path,
        Err(error) => {
            eprintln!("{suite}: {error}");
            return ExitCode::FAILURE;
        }
    };
    let revision = match pinned_and_checked(&root, &reference) {
        Ok(revision) => revision,
        Err(error) => {
            eprintln!("{suite}: {error}");
            return ExitCode::FAILURE;
        }
    };
    let artifacts = root.join(ARTIFACTS);
    if let Err(error) = fs::create_dir_all(&artifacts) {
        eprintln!("{suite}: could not create {}: {error}", artifacts.display());
        return ExitCode::FAILURE;
    }
    let project = root.join(PROJECT);
    if !dotnet(
        suite,
        &root,
        &reference,
        &artifacts,
        &project,
        "build",
        false,
        &[],
    ) {
        return fail_if_dirty(suite, &reference);
    }
    if !checkout_is_clean(suite, &reference) {
        return ExitCode::FAILURE;
    }
    let dll = artifacts.join(DLL);
    if !dll.is_file() {
        eprintln!("{suite}: missing {}", dll.display());
        return ExitCode::FAILURE;
    }
    let port = match crate::ports::alloc(crate::ports::Slot::RobustPrivate) {
        Ok(port) => port,
        Err(error) => {
            eprintln!("{suite}: {error}");
            return ExitCode::FAILURE;
        }
    };
    let action = if writing { "generate" } else { "verify" };
    let fixtures: PathBuf = root.join("fixtures").join(suite);
    let sqlite = root.join("fixtures").join("db").join("sqlite");
    for (mode, file, variable) in MODES {
        if let Some(variable) = variable
            && std::env::var_os(variable).is_none()
        {
            println!("{suite}: {mode} HTTP oracle skipped ({variable} unset)");
            continue;
        }
        let status = crate::dotnet_ci::command("dotnet")
            .arg(&dll)
            // The SQLite run starts from the committed schema fixture, so the
            // Rust replay and the oracle read the same file.
            .env("FERROAN_FRIENDS_SQLITE_DIR", &sqlite)
            .args([suite, mode, action, &revision, &port.to_string()])
            .arg(fixtures.join(file))
            .status();
        if !matches!(status, Ok(status) if status.success()) {
            eprintln!("{suite}: {mode} HTTP oracle failed: {status:?}");
            return ExitCode::FAILURE;
        }
    }
    ExitCode::SUCCESS
}
