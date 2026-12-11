// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT

//! `cargo xtask inventory cross postgres`: the PostgreSQL half of the inventory
//! cross-read (Q28c, P1.5c).
//!
//! The command starts a throwaway PostgreSQL 16 container, loads
//! `fixtures/db/postgres/schema.sql` into it — the `InventoryStore` version 11
//! schema `cargo xtask schema servers` produced at the pin — builds
//! `tools/inventory-oracle` against the pinned `PGSQLXInventoryData`, and runs
//! `inventory_plugins_cross_read_postgres`, which has Rust write rows and the
//! pin read them, the pin write rows and Rust read them, and records the four
//! statements PostgreSQL refuses the pin (TB274) beside the rows Ferroan
//! answers for them. The container is removed when the command returns,
//! including when a later step fails.
//!
//! After the cross-read the same command runs the three `inventory_postgres_`
//! tests, which need the database but not the oracle: the parse table for an
//! integer field-list value, and the store paths the cross-read cannot reach — a
//! NULL cell, a delete's version behaviour, a move that succeeds, and the three
//! bounds a read can reach. CI runs those three from `FERROAN_POSTGRES_URL`
//! alone, on the database its "Load Tranquillity schemas" step fills.
//!
//! The container is this command's own, named with the port base, and not the
//! shared `ferroan-q20-postgres` the presence and agent-preferences cross-reads
//! use: the inventory tables are seeded and wiped here, and another lane's run
//! on the shared container would collide with it.

use std::fs::File;
use std::path::Path;
use std::process::{Command, ExitCode, Stdio};
use std::thread;
use std::time::Duration;

use crate::asset_oracle::{INVENTORY_CROSS, build_plugin_oracle};

const LABEL: &str = "inventory postgres";
const SCHEMA: &str = "fixtures/db/postgres/schema.sql";
const TEST: &str = "inventory_plugins_cross_read_postgres";
/// The three tests that do not need the cross-read's own rows: the parse table,
/// and the two that read the database `FERROAN_POSTGRES_URL` names for the paths
/// the cross-read cannot reach. No other test in the crate carries this prefix.
const STORE_TESTS: &str = "inventory_postgres_";

/// Names and the published port include the port base, so two runs do not share
/// a container, as `estate.rs` and `regionstore.rs` do.
struct Run {
    name: String,
    port: u16,
}

fn run() -> Run {
    let base = std::env::var(crate::ports::ENV)
        .ok()
        .and_then(|text| text.parse::<u16>().ok())
        .filter(|base| *base >= 1024 && u32::from(*base) < u32::from(u16::MAX) - 2)
        .unwrap_or_else(|| 20_000 + (std::process::id() % 10_000) as u16);
    Run {
        name: format!("ferroan-inventory-postgres-{base}"),
        port: base,
    }
}

pub fn cross() -> ExitCode {
    let (dll, _pin) = match build_plugin_oracle(&INVENTORY_CROSS) {
        Ok(result) => result,
        Err(code) => return code,
    };
    let run = run();
    let container = match PostgresContainer::start(&run) {
        Ok(container) => container,
        Err(error) => {
            eprintln!("{LABEL}: {error}");
            return ExitCode::FAILURE;
        }
    };
    let loaded = load_schema(&run.name);
    let result = match loaded {
        Ok(()) => cross_read(&dll, &run),
        Err(code) => code,
    };
    // The container goes whether the cross-read passed or not.
    drop(container);
    result
}

/// Load the committed PostgreSQL schema fixture into the container.
fn load_schema(name: &str) -> Result<(), ExitCode> {
    let path = crate::repo_root().join(SCHEMA);
    let file = match File::open(&path) {
        Ok(file) => file,
        Err(error) => {
            eprintln!("{LABEL}: could not open {}: {error}", path.display());
            return Err(ExitCode::FAILURE);
        }
    };
    println!("$ docker exec -i {name} psql -v ON_ERROR_STOP=1 -U ferroan -d ferroan < {SCHEMA}");
    let status = Command::new("docker")
        .args([
            "exec",
            "-i",
            name,
            "psql",
            "-v",
            "ON_ERROR_STOP=1",
            "-U",
            "ferroan",
            "-d",
            "ferroan",
            "-q",
        ])
        .stdin(Stdio::from(file))
        .stdout(Stdio::null())
        .status();
    match status {
        Ok(status) if status.success() => Ok(()),
        other => {
            eprintln!("{LABEL}: the schema did not load: {other:?}");
            Err(ExitCode::FAILURE)
        }
    }
}

/// Run the cross-read and then the store paths it cannot reach, both against the
/// container, the oracle, the plugin's connection string and the store's URL.
fn cross_read(dll: &Path, run: &Run) -> ExitCode {
    let (csharp, rust) = urls(run.port);
    let root = crate::repo_root();
    for filter in [TEST, STORE_TESTS] {
        if !run_selection(dll, &csharp, &rust, &root, filter) {
            return ExitCode::FAILURE;
        }
    }
    ExitCode::SUCCESS
}

/// One selection of the PostgreSQL inventory tests. Both run with a single test
/// thread: the cross-read and the two store tests wipe and seed the same two
/// tables, and libtest would otherwise run them in parallel.
fn run_selection(dll: &Path, csharp: &str, rust: &str, root: &Path, filter: &str) -> bool {
    let mut command = Command::new("cargo");
    command
        .current_dir(root)
        .env("FERROAN_INVENTORY_CROSS", "1")
        .env("FERROAN_INVENTORY_ORACLE", dll)
        .env("FERROAN_INVENTORY_BACKEND", "postgres")
        .env("FERROAN_INVENTORY_ADO", csharp)
        .env("FERROAN_INVENTORY_POSTGRES_URL", rust)
        // The same database under the name the crate's other PostgreSQL tests
        // read, so the three `inventory_postgres_` tests run here on exactly the
        // URL `.github/workflows/ci.yml` gives them there.
        .env("FERROAN_POSTGRES_URL", rust);
    command.args([
        "test",
        "-p",
        "ferroan-services",
        "--lib",
        filter,
        "--",
        "--nocapture",
        "--test-threads=1",
    ]);
    println!("$ cargo test -p ferroan-services --lib {filter}");
    match command.status() {
        Ok(status) if status.success() => true,
        Ok(status) => {
            eprintln!("{LABEL}: {filter} exited with {status}");
            false
        }
        Err(error) => {
            eprintln!("{LABEL}: could not run cargo: {error}");
            false
        }
    }
}

/// The pin's Npgsql connection string and the sqlx URL, on the container's
/// published port. The pooling flag is off for the pin so a row it writes is
/// visible to the next call, and the Rust side keeps the pool.
fn urls(port: u16) -> (String, String) {
    let csharp = format!(
        "Host=127.0.0.1;Port={port};Database=ferroan;Username=ferroan;Password=ferroan;SSL Mode=Disable;Pooling=false"
    );
    let rust = format!("postgres://ferroan:ferroan@127.0.0.1:{port}/ferroan?sslmode=disable");
    (csharp, rust)
}

/// The container, removed when it goes out of scope.
struct PostgresContainer {
    name: String,
}

impl PostgresContainer {
    fn start(run: &Run) -> Result<Self, String> {
        let name = &run.name;
        let _ = Command::new("docker")
            .args(["rm", "-f", name])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
        println!(
            "$ docker run --name {name} -p 127.0.0.1:{}:5432 postgres:16",
            run.port
        );
        let status = Command::new("docker")
            .args([
                "run",
                "-d",
                "--name",
                name,
                "-e",
                "POSTGRES_USER=ferroan",
                "-e",
                "POSTGRES_PASSWORD=ferroan",
                "-e",
                "POSTGRES_DB=ferroan",
                "-p",
                &format!("127.0.0.1:{}:5432", run.port),
                "postgres:16",
            ])
            .stdout(Stdio::null())
            .status()
            .map_err(|error| format!("could not run docker: {error}"))?;
        if !status.success() {
            let _ = Command::new("docker")
                .args(["rm", "-f", name])
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status();
            return Err(format!("docker run exited with {status}"));
        }
        let container = Self { name: name.clone() };
        for _ in 0..90 {
            // `-h 127.0.0.1` puts the probe over TCP, which is the server the
            // published port reaches. Without it `pg_isready` takes the container's
            // socket, and the temporary server `initdb` starts answers that too: a
            // measurement of a cold `postgres:16` container had the socket check
            // succeed at 4 s and the TCP check at 5 s, and a schema load started
            // inside that window fails with "the database system is shutting down",
            // which is what this command did once before the flags were added.
            let ready = Command::new("docker")
                .args([
                    "exec",
                    name,
                    "pg_isready",
                    "-h",
                    "127.0.0.1",
                    "-p",
                    "5432",
                    "-U",
                    "ferroan",
                    "-d",
                    "ferroan",
                ])
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status();
            if matches!(ready, Ok(status) if status.success()) {
                return Ok(container);
            }
            thread::sleep(Duration::from_secs(1));
        }
        Err("PostgreSQL container did not become ready".to_owned())
    }
}

impl Drop for PostgresContainer {
    fn drop(&mut self) {
        let _ = Command::new("docker")
            .args(["rm", "-f", &self.name])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
    }
}
