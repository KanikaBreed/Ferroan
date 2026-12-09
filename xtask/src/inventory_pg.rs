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

/// Run the cross-read with the oracle, the plugin's connection string and the
/// Rust store's URL.
fn cross_read(dll: &Path, run: &Run) -> ExitCode {
    let (csharp, rust) = urls(run.port);
    let root = crate::repo_root();
    let mut command = Command::new("cargo");
    command
        .current_dir(&root)
        .env("FERROAN_INVENTORY_CROSS", "1")
        .env("FERROAN_INVENTORY_ORACLE", dll)
        .env("FERROAN_INVENTORY_BACKEND", "postgres")
        .env("FERROAN_INVENTORY_ADO", &csharp)
        .env("FERROAN_INVENTORY_POSTGRES_URL", &rust);
    command.args([
        "test",
        "-p",
        "ferroan-services",
        "--lib",
        TEST,
        "--",
        "--nocapture",
        "--test-threads=1",
    ]);
    println!("$ cargo test -p ferroan-services --lib {TEST}");
    match command.status() {
        Ok(status) if status.success() => ExitCode::SUCCESS,
        Ok(status) => {
            eprintln!("{LABEL}: cross-read exited with {status}");
            ExitCode::FAILURE
        }
        Err(error) => {
            eprintln!("{LABEL}: could not run cargo: {error}");
            ExitCode::FAILURE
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
    let rust = format!(
        "postgres://ferroan:ferroan@127.0.0.1:{port}/ferroan?sslmode=disable"
    );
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
        let container = Self {
            name: name.clone(),
        };
        for _ in 0..90 {
            let ready = Command::new("docker")
                .args(["exec", name, "pg_isready", "-U", "ferroan", "-d", "ferroan"])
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