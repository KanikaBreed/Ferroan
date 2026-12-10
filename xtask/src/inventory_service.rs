// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT

//! Build and run the `service` mode of `tools/inventory-oracle` against the
//! pinned Tranquillity checkout. Build output goes under `.scratch/`, never
//! into the checkout, and the checkout itself is only read.
//!
//! The suite records the pinned `XInventoryService` and
//! `XInventoryConnectorPostHandler` answering `POST /xinventory` over SQLite,
//! the one backend the Q28a store speaks, into `fixtures/inventory/service.json`.
//! The same project and artifacts directory serve `inventory cross sqlite`;
//! the two modes are arguments to one dll.

use std::fs;
use std::path::PathBuf;
use std::process::ExitCode;

use crate::asset_oracle::{
    checkout_is_clean, dotnet, fail_if_dirty, pinned_and_checked, reference_root,
};

const PROJECT: &str = "tools/inventory-oracle/InventoryOracle.csproj";
const ARTIFACTS: &str = ".scratch/inventory-oracle/artifacts";
const DLL: &str = "bin/InventoryOracle/release/InventoryOracle.dll";

pub fn inventory_service(writing: bool) -> ExitCode {
    let root = crate::repo_root();
    let reference = match reference_root().and_then(crate::oracle_reference::prepare) {
        Ok(path) => path,
        Err(error) => {
            eprintln!("inventory: {error}");
            return ExitCode::FAILURE;
        }
    };
    let revision = match pinned_and_checked(&root, &reference) {
        Ok(revision) => revision,
        Err(error) => {
            eprintln!("inventory: {error}");
            return ExitCode::FAILURE;
        }
    };
    let artifacts = root.join(ARTIFACTS);
    if let Err(error) = fs::create_dir_all(&artifacts) {
        eprintln!(
            "inventory: could not create {}: {error}",
            artifacts.display()
        );
        return ExitCode::FAILURE;
    }
    let project = root.join(PROJECT);
    if !dotnet(
        "inventory",
        &root,
        &reference,
        &artifacts,
        &project,
        "build",
        false,
        &[],
    ) {
        return fail_if_dirty("inventory", &reference);
    }
    if !checkout_is_clean("inventory", &reference) {
        return ExitCode::FAILURE;
    }
    let dll = artifacts.join(DLL);
    if !dll.is_file() {
        eprintln!("inventory: missing {}", dll.display());
        return ExitCode::FAILURE;
    }
    let port = match crate::ports::alloc(crate::ports::Slot::RobustPrivate) {
        Ok(port) => port,
        Err(error) => {
            eprintln!("inventory: {error}");
            return ExitCode::FAILURE;
        }
    };
    let action = if writing { "generate" } else { "verify" };
    let fixture: PathBuf = root.join("fixtures").join("inventory").join("service.json");
    // The SQLite run starts from the committed schema fixture, so the Rust
    // replay and the oracle read the same file. The pin's store does not
    // migrate, so the oracle refuses a directory without it.
    let sqlite = root.join("fixtures").join("db").join("sqlite");
    let status = crate::dotnet_ci::command("dotnet")
        .arg(&dll)
        .env("FERROAN_INVENTORY_SQLITE_DIR", &sqlite)
        .args(["service", action, &revision, &port.to_string()])
        .arg(&fixture)
        .status();
    if matches!(status, Ok(status) if status.success()) {
        ExitCode::SUCCESS
    } else {
        eprintln!("inventory: service oracle failed: {status:?}");
        ExitCode::FAILURE
    }
}
