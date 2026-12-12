// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT

//! Build `tools/regionstore-oracle` against a task-owned clone of the pin and
//! compare its object dump with the committed fixture. SQLite is a file.
//! MySQL and PostgreSQL are throwaway containers this command removes. The
//! shared reference checkout is only read.

use std::fs;
use std::path::Path;
use std::process::{Command, ExitCode, Stdio};
use std::thread;
use std::time::Duration;

use crate::asset_oracle::{
    checkout_is_clean, dotnet, fail_if_dirty, git, pinned_and_checked, pinned_revision,
    reference_root,
};
use crate::oracle_reference::prepare;

const LABEL: &str = "regionstore";
const ARTIFACTS: &str = ".scratch/regionstore-oracle/artifacts";
const PROJECT: &str = "tools/regionstore-oracle/RegionStoreOracle.csproj";
const DLL: &str = "bin/RegionStoreOracle/release/RegionStoreOracle.dll";
const FIXTURE: &str = "fixtures/regionstore/objects.db";
const DUMP: &str = "fixtures/regionstore/objects.json";
const SETTINGS_FIXTURE: &str = "fixtures/regionstore/settings.db";
const SETTINGS_DUMP: &str = "fixtures/regionstore/settings.json";
const XML_DUMP: &str = "fixtures/regionstore/objects-xml.json";
const XML_READ_DUMP: &str = "fixtures/regionstore/objects-xml-read.json";
const MYSQL_DUMP: &str = "fixtures/regionstore/objects-mysql.json";
const POSTGRES_DUMP: &str = "fixtures/regionstore/objects-postgres.json";
const UNREADABLE_ROOT_SQL: &str = "fixtures/regionstore/unreadable-root.sql";
const UNREADABLE_ROOT_DUMP: &str = "fixtures/regionstore/objects-unreadable-root.json";
const REGION: &str = "11111111-1111-1111-1111-111111111111";
const SCALE_FIXTURE: &str = "fixtures/prim-scale/pin8-scales.txt";
const INERTIA_FIXTURE: &str = "fixtures/regionstore/inertia.json";
const ENVIRONMENT_CELL_FIXTURE: &str = "fixtures/regionstore/environment-cell.json";
struct RegionstoreRun {
    mysql_name: String,
    mysql_port: u16,
    postgres_name: String,
    postgres_port: u16,
}

/// Names and published ports include the port base, so two runs do not share a container.
fn regionstore_run() -> RegionstoreRun {
    let base = std::env::var(crate::ports::ENV)
        .ok()
        .and_then(|text| text.parse::<u16>().ok())
        .filter(|base| *base >= 1024 && u32::from(*base) < u32::from(u16::MAX))
        .unwrap_or_else(|| 20_000 + (std::process::id() % 10_000) as u16);
    RegionstoreRun {
        mysql_name: format!("ferroan-regionstore-mysql-{base}"),
        mysql_port: base,
        postgres_name: format!("ferroan-regionstore-postgres-{base}"),
        postgres_port: base + 1,
    }
}

pub fn generate() -> ExitCode {
    dispatch(true)
}

#[cfg(target_os = "linux")]
pub(crate) fn seed_prim_load(db: &Path) -> Result<(), String> {
    let dll = build_oracle().map_err(|_| "could not build the pinned region store oracle")?;
    if oracle(
        &dll,
        &[
            "prim-load-seed",
            db.to_str().ok_or("invalid store path")?,
            crate::live::REGION_UUID,
            crate::live::ESTATE_OWNER,
        ],
    ) {
        Ok(())
    } else {
        Err("could not persist the 500-part store".into())
    }
}

/// Seed only the store. The C# grid opens a copy and records the wire fixture.
pub fn prim_seed() -> ExitCode {
    let dll = match build_oracle() {
        Ok(path) => path,
        Err(code) => return code,
    };
    let dir = crate::repo_root().join(".scratch/prim-seed");
    let db = dir.join("scene.db");
    if let Err(error) = fs::create_dir_all(&dir).and_then(|()| {
        if db.exists() {
            fs::remove_file(&db)?;
        }
        Ok(())
    }) {
        eprintln!("prim-seed: {error}");
        return ExitCode::FAILURE;
    }
    if !oracle(
        &dll,
        &[
            "prim-seed",
            &db.to_string_lossy(),
            crate::live::REGION_UUID,
            crate::live::ESTATE_OWNER,
        ],
    ) {
        return ExitCode::FAILURE;
    }
    println!("prim-seed: wrote {}", db.display());
    ExitCode::SUCCESS
}

pub fn verify() -> ExitCode {
    dispatch(false)
}

/// Write `objects-unreadable-root.json`: the pin's load of a copy of the
/// object fixture after `unreadable-root.sql`. `verify` reloads it through the
/// oracle and through Ferroan.
pub fn unreadable_root() -> ExitCode {
    let root = crate::repo_root();
    let dll = match build_oracle() {
        Ok(path) => path,
        Err(code) => return code,
    };
    let pinned = match revision_in_use(&root) {
        Ok(pin) => pin,
        Err(error) => {
            eprintln!("{LABEL}: {error}");
            return ExitCode::FAILURE;
        }
    };
    let scratch = root.join(".scratch/regionstore-oracle/unreadable-root");
    let db = scratch.join("objects.db");
    let prepared = fs::create_dir_all(&scratch)
        .map_err(|error| error.to_string())
        .and_then(|()| {
            fs::copy(root.join(FIXTURE), &db)
                .map(|_| ())
                .map_err(|error| error.to_string())
        })
        .and_then(|()| apply_sql(&db, &root.join(UNREADABLE_ROOT_SQL)));
    if let Err(error) = prepared {
        eprintln!("{LABEL}: {error}");
        return ExitCode::FAILURE;
    }
    let db_arg = db.display().to_string();
    let Some(json) = oracle_stdout(&dll, &["load", &db_arg, REGION, &pinned]) else {
        return ExitCode::FAILURE;
    };
    if let Err(error) = fs::write(root.join(UNREADABLE_ROOT_DUMP), json) {
        eprintln!("{LABEL}: could not write {UNREADABLE_ROOT_DUMP}: {error}");
        return ExitCode::FAILURE;
    }
    println!("{LABEL}: wrote {UNREADABLE_ROOT_DUMP}");
    ExitCode::SUCCESS
}

/// Leave a differing oracle dump under `.scratch/regionstore-oracle`, so a
/// reviewed regeneration is a copy.
fn keep_fresh(root: &Path, name: &str, fresh: &str) {
    let path = root.join(".scratch/regionstore-oracle").join(name);
    match fs::write(&path, fresh) {
        Ok(()) => eprintln!("{LABEL}: the fresh dump is {}", path.display()),
        Err(error) => eprintln!("{LABEL}: could not write {}: {error}", path.display()),
    }
}

fn apply_sql(db: &Path, script: &Path) -> Result<(), String> {
    use sqlx::{Connection, SqliteConnection, sqlite::SqliteConnectOptions};
    let sql =
        fs::read_to_string(script).map_err(|error| format!("{}: {error}", script.display()))?;
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|error| error.to_string())?
        .block_on(async {
            let mut conn =
                SqliteConnection::connect_with(&SqliteConnectOptions::new().filename(db))
                    .await
                    .map_err(|error| error.to_string())?;
            sqlx::raw_sql(&sql)
                .execute(&mut conn)
                .await
                .map_err(|error| format!("{}: {error}", script.display()))?;
            conn.close().await.map_err(|error| error.to_string())
        })
}

/// Write `fixtures/prim-scale/pin8-scales.txt`, or check it against a fresh run.
pub fn scales(writing: bool) -> ExitCode {
    let root = crate::repo_root();
    let dll = match build_oracle() {
        Ok(path) => path,
        Err(code) => return code,
    };
    let pinned = match revision_in_use(&root) {
        Ok(pin) => pin,
        Err(error) => {
            eprintln!("{LABEL}: {error}");
            return ExitCode::FAILURE;
        }
    };
    let text = match oracle_stdout(&dll, &["scales", &pinned]) {
        Some(text) => text,
        None => return ExitCode::FAILURE,
    };
    let path = root.join(SCALE_FIXTURE);
    if writing {
        if let Err(error) = fs::write(&path, &text) {
            eprintln!("{LABEL}: could not write {}: {error}", path.display());
            return ExitCode::FAILURE;
        }
        println!("{LABEL}: wrote {SCALE_FIXTURE}");
        return ExitCode::SUCCESS;
    }
    let committed = match fs::read(&path) {
        Ok(bytes) => bytes,
        Err(error) => {
            eprintln!("{LABEL}: could not read {}: {error}", path.display());
            return ExitCode::FAILURE;
        }
    };
    if committed != text.as_bytes() {
        eprintln!("{LABEL}: {SCALE_FIXTURE} differs from the pin");
        return ExitCode::FAILURE;
    }
    println!("{LABEL}: {SCALE_FIXTURE} matches the pin");
    ExitCode::SUCCESS
}

/// Write `fixtures/regionstore/inertia.json`, or check it against a fresh run.
/// The probe records the group-level inertia set, the stored cell text and the
/// computed `GetInertiaData` of actor-less groups (P3.86, Q573).
pub fn inertia(writing: bool) -> ExitCode {
    let root = crate::repo_root();
    let dll = match build_oracle() {
        Ok(path) => path,
        Err(code) => return code,
    };
    let pinned = match revision_in_use(&root) {
        Ok(pin) => pin,
        Err(error) => {
            eprintln!("{LABEL}: {error}");
            return ExitCode::FAILURE;
        }
    };
    let text = match oracle_stdout(&dll, &["inertia", &pinned]) {
        Some(text) => text,
        None => return ExitCode::FAILURE,
    };
    let path = root.join(INERTIA_FIXTURE);
    if writing {
        if let Err(error) = fs::write(&path, &text) {
            eprintln!("{LABEL}: could not write {}: {error}", path.display());
            return ExitCode::FAILURE;
        }
        println!("{LABEL}: wrote {INERTIA_FIXTURE}");
        return ExitCode::SUCCESS;
    }
    let committed = match fs::read(&path) {
        Ok(bytes) => bytes,
        Err(error) => {
            eprintln!("{LABEL}: could not read {}: {error}", path.display());
            return ExitCode::FAILURE;
        }
    };
    if committed != text.as_bytes() {
        eprintln!("{LABEL}: {INERTIA_FIXTURE} differs from the pin");
        return ExitCode::FAILURE;
    }
    println!("{LABEL}: {INERTIA_FIXTURE} matches the pin");
    ExitCode::SUCCESS
}

/// Re-run the 5000-rotation cross-check of Q573: the pin's OpenMetaverse
/// package `Vector3 * Quaternion` operator against the matrix-form
/// transcription `crates/ferroan-scene/src/obb.rs`'s `rotate_vec` ports
/// (RotationCrossCheck.cs). The inputs are splitmix64 draws, so every SDK
/// sees the same 5000 rotations. A mismatch fails the command.
pub fn rotation_crosscheck() -> ExitCode {
    let dll = match build_oracle() {
        Ok(path) => path,
        Err(code) => return code,
    };
    let pinned = match revision_in_use(&crate::repo_root()) {
        Ok(pin) => pin,
        Err(error) => {
            eprintln!("{LABEL}: {error}");
            return ExitCode::FAILURE;
        }
    };
    match oracle_stdout(&dll, &["rotation-crosscheck", &pinned]) {
        Some(text) => {
            print!("{text}");
            ExitCode::SUCCESS
        }
        None => ExitCode::FAILURE,
    }
}

/// Record `RegionLoaded`'s parse of a few stored documents. The cell is not rewritten.
pub fn environment_apply() -> ExitCode {
    let root = crate::repo_root();
    let dll = match build_oracle() {
        Ok(path) => path,
        Err(code) => return code,
    };
    let pin = match revision_in_use(&root) {
        Ok(pin) => pin,
        Err(error) => {
            eprintln!("{LABEL}: {error}");
            return ExitCode::FAILURE;
        }
    };
    let Some(json) = oracle_stdout(&dll, &["environment-apply", &pin]) else {
        return ExitCode::FAILURE;
    };
    let path = root.join("fixtures/regionstore/environment-apply.json");
    if let Err(error) = fs::write(&path, json) {
        eprintln!("{LABEL}: could not write {}: {error}", path.display());
        return ExitCode::FAILURE;
    }
    println!("{LABEL}: wrote {}", path.display());
    ExitCode::SUCCESS
}

/// Record the cell's own observations at the pin (Q569b / P5.80b): the stored
/// text and its round trip, the five tracks in `CompareTrackEntries` order,
/// `FindTrack` and `FindSkies` at four altitudes and four day fractions, and
/// the sun and moon direction and rotation at each, every float as raw bits.
/// Five cases share one file: the fixed environment, the missing-frames cell
/// whose geometry rows carry the `FindSkies` arm the pin's branch structure
/// took, the WindLight array, the generic cell whose every sky frame carries
/// four non-zero rotation components so its recorded directions tell a
/// pairwise `Quaternion.Normalize` sum from a left-to-right one, and the
/// orphan-water cell no serializer can write, recorded as the array shape and
/// every serializer's refusal; a top-level `slerp` section records ten vectors
/// OpenMetaverse's `Quaternion.Slerp` answered.
///
/// A second fixture beside `environment-apply.json`, which stays at Pin9: that
/// file's pin is asserted inside `stored_environment_matches_the_pin9_apply_fixture`
/// in `crates/ferroan-scene/src/environment.rs`, so regenerating it would fail
/// the DONE tests in that file. The row records the disposition in
/// `docs/found/Q569.md` and asks the manager only whether the Pin9 file
/// eventually moves.
///
/// The recorded floats are the recording host's and not the pin's alone: the
/// package's `MathF` trigonometry is `InternalCall`, so it answers through the
/// host C library's own `sin` and `acos`, and the file was recorded on linux-x64,
/// the host D150 closes bit-exact C# recordings on. A regeneration on another
/// host writes different bits, which `cargo xtask check` on linux-x64 then
/// rejects, so the recorder runs on the host the recording was made on.
pub fn environment_cell(writing: bool) -> ExitCode {
    let root = crate::repo_root();
    let dll = match build_oracle() {
        Ok(path) => path,
        Err(code) => return code,
    };
    let pin = match revision_in_use(&root) {
        Ok(pin) => pin,
        Err(error) => {
            eprintln!("{LABEL}: {error}");
            return ExitCode::FAILURE;
        }
    };
    let text = match oracle_stdout(&dll, &["environment-cell", &pin]) {
        Some(text) => text,
        None => return ExitCode::FAILURE,
    };
    let path = root.join(ENVIRONMENT_CELL_FIXTURE);
    if writing {
        if let Err(error) = fs::write(&path, &text) {
            eprintln!("{LABEL}: could not write {}: {error}", path.display());
            return ExitCode::FAILURE;
        }
        println!("{LABEL}: wrote {ENVIRONMENT_CELL_FIXTURE}");
        return ExitCode::SUCCESS;
    }
    let committed = match fs::read(&path) {
        Ok(bytes) => bytes,
        Err(error) => {
            eprintln!("{LABEL}: could not read {}: {error}", path.display());
            return ExitCode::FAILURE;
        }
    };
    if committed != text.as_bytes() {
        eprintln!("{LABEL}: {ENVIRONMENT_CELL_FIXTURE} differs from the pin");
        return ExitCode::FAILURE;
    }
    println!("{LABEL}: {ENVIRONMENT_CELL_FIXTURE} matches the pin");
    ExitCode::SUCCESS
}

/// Regenerate the SQLite parcel load from the same schema and seed as the Rust test.
pub fn parcels() -> ExitCode {
    let root = crate::repo_root();
    let dll = match build_oracle() {
        Ok(path) => path,
        Err(code) => return code,
    };
    let result = (|| -> Result<(), String> {
        let pin = revision_in_use(&root)?;
        let db = root.join(".scratch/regionstore-oracle/parcels.db");
        fs::copy(root.join(FIXTURE), &db).map_err(|e| e.to_string())?;
        let json = oracle_stdout(
            &dll,
            &[
                "parcels",
                &db.to_string_lossy(),
                "fixtures/regionstore/parcels.sql",
                REGION,
                &pin,
            ],
        )
        .ok_or("parcel oracle failed")?;
        fs::write(root.join("fixtures/regionstore/parcels.json"), json)
            .map_err(|e| e.to_string())?;
        let status = Command::new(std::env::var_os("CARGO").unwrap_or_else(|| "cargo".into()))
            .current_dir(&root)
            .env("FERROAN_PARCEL_ORACLE_DB", db)
            .args([
                "test",
                "--locked",
                "-p",
                "ferroan-scene",
                "--lib",
                "regionstore_parcels_match_pin8_load_and_access_entries",
            ])
            .status()
            .map_err(|e| e.to_string())?;
        if status.success() {
            Ok(())
        } else {
            Err(format!("SQLite parcel comparison exited with {status}"))
        }
    })();
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("{LABEL}: {error}");
            ExitCode::FAILURE
        }
    }
}

/// Seed a SQLite region store and write the settings dump for one region.
pub fn settings() -> ExitCode {
    let root = crate::repo_root();
    let dll = match build_oracle() {
        Ok(path) => path,
        Err(code) => return code,
    };
    let pinned = match revision_in_use(&root) {
        Ok(pin) => pin,
        Err(error) => {
            eprintln!("{LABEL}: {error}");
            return ExitCode::FAILURE;
        }
    };
    let db = root.join(SETTINGS_FIXTURE);
    let dump = root.join(SETTINGS_DUMP);
    if let Some(parent) = db.parent()
        && let Err(error) = fs::create_dir_all(parent)
    {
        eprintln!("{LABEL}: could not create {}: {error}", parent.display());
        return ExitCode::FAILURE;
    }
    if db.exists()
        && let Err(error) = fs::remove_file(&db)
    {
        eprintln!("{LABEL}: could not replace {}: {error}", db.display());
        return ExitCode::FAILURE;
    }
    let db_arg = db.display().to_string();
    if !oracle(&dll, &["settings-seed", &db_arg]) {
        return ExitCode::FAILURE;
    }
    let json = match oracle_stdout(&dll, &["settings-load", &db_arg, REGION, &pinned]) {
        Some(text) => text,
        None => return ExitCode::FAILURE,
    };
    if let Err(error) = fs::write(&dump, json) {
        eprintln!("{LABEL}: could not write {}: {error}", dump.display());
        return ExitCode::FAILURE;
    }
    println!("{LABEL}: wrote {SETTINGS_FIXTURE} and {SETTINGS_DUMP}");
    ExitCode::SUCCESS
}

/// Load the committed SQLite object fixture and write each group's XML2 and
/// original XML from the pin's serializer.
pub fn serialize() -> ExitCode {
    let root = crate::repo_root();
    let dll = match build_oracle() {
        Ok(path) => path,
        Err(code) => return code,
    };
    let pinned = match revision_in_use(&root) {
        Ok(pin) => pin,
        Err(error) => {
            eprintln!("{LABEL}: {error}");
            return ExitCode::FAILURE;
        }
    };
    let db = root.join(FIXTURE);
    if !db.is_file() {
        eprintln!("{LABEL}: missing {FIXTURE}");
        return ExitCode::FAILURE;
    }
    let db_arg = db.display().to_string();
    let json = match oracle_stdout(&dll, &["serialize", &db_arg, REGION, &pinned]) {
        Some(text) => text,
        None => return ExitCode::FAILURE,
    };
    let dump = root.join(XML_DUMP);
    if let Err(error) = fs::write(&dump, json) {
        eprintln!("{LABEL}: could not write {}: {error}", dump.display());
        return ExitCode::FAILURE;
    }
    println!("{LABEL}: wrote {XML_DUMP}");
    ExitCode::SUCCESS
}

/// Read each group in the serializer fixture and write the XML C# produces
/// from the objects it read. One group also carries an unknown part element
/// and an unknown shape element; both are skipped.
pub fn read() -> ExitCode {
    xml_capture("read", XML_READ_DUMP)
}

pub fn coalesced() -> ExitCode {
    xml_capture("coalesced", "fixtures/regionstore/coalesced.json")
}

fn xml_capture(command: &str, output: &str) -> ExitCode {
    let root = crate::repo_root();
    let dll = match build_oracle() {
        Ok(path) => path,
        Err(code) => return code,
    };
    let pinned = match revision_in_use(&root) {
        Ok(pin) => pin,
        Err(error) => {
            eprintln!("{LABEL}: {error}");
            return ExitCode::FAILURE;
        }
    };
    let source = root.join(XML_DUMP);
    if !source.is_file() {
        eprintln!("{LABEL}: missing {XML_DUMP}");
        return ExitCode::FAILURE;
    }
    let source_arg = source.display().to_string();
    let json = match oracle_stdout(&dll, &[command, &source_arg, &pinned]) {
        Some(text) => text,
        None => return ExitCode::FAILURE,
    };
    let dump = root.join(output);
    if let Err(error) = fs::write(&dump, json) {
        eprintln!("{LABEL}: could not write {}: {error}", dump.display());
        return ExitCode::FAILURE;
    }
    println!("{LABEL}: wrote {output}");
    ExitCode::SUCCESS
}

pub fn bulk(db: &str, region: &str, count: &str) -> ExitCode {
    let dll = match build_oracle() {
        Ok(path) => path,
        Err(code) => return code,
    };
    if oracle(&dll, &["bulk", db, region, count]) {
        println!("{LABEL}: wrote {count} prims for {region} to {db}");
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}

/// Bulk stores for the memory run, one per count, built by one oracle
/// build. Each file is written through the pin's `SQLiteSimulationData`.
/// `live memory` runs on Linux only.
#[cfg(target_os = "linux")]
pub(crate) fn bulk_stores(
    stores: &[(std::path::PathBuf, u32)],
    region: &str,
) -> Result<(), String> {
    let dll = build_oracle().map_err(|_| "could not build the region store oracle".to_string())?;
    for (db, count) in stores {
        let path = db.to_str().ok_or("the bulk store path is not UTF-8")?;
        if !oracle(&dll, &["bulk", path, region, &count.to_string()]) {
            return Err(format!("the oracle did not write {count} prims to {path}"));
        }
    }
    Ok(())
}

/// SQLite fixture compare, then the same groups from throwaway MySQL and
/// PostgreSQL containers. Both containers are removed when this returns.
pub fn cross() -> ExitCode {
    let root = crate::repo_root();
    let dll = match build_oracle() {
        Ok(path) => path,
        Err(code) => return code,
    };
    if verify_fixture(&root, &dll) != ExitCode::SUCCESS {
        return ExitCode::FAILURE;
    }
    let pinned = match revision_in_use(&root) {
        Ok(pin) => pin,
        Err(error) => {
            eprintln!("{LABEL}: {error}");
            return ExitCode::FAILURE;
        }
    };
    let ports = regionstore_run();
    let mysql = match start_mysql(&ports) {
        Ok(container) => container,
        Err(error) => {
            eprintln!("{LABEL}: {error}");
            return ExitCode::FAILURE;
        }
    };
    let mysql_code = mysql_cross(&root, &dll, &pinned, &ports);
    drop(mysql);
    if mysql_code != ExitCode::SUCCESS {
        return mysql_code;
    }
    let postgres = match start_postgres(&ports) {
        Ok(container) => container,
        Err(error) => {
            eprintln!("{LABEL}: {error}");
            return ExitCode::FAILURE;
        }
    };
    let code = postgres_cross(&root, &dll, &pinned, &ports);
    drop(postgres);
    code
}

struct MysqlContainer {
    name: String,
}

impl Drop for MysqlContainer {
    fn drop(&mut self) {
        let _ = Command::new("docker")
            .args(["rm", "-f", &self.name])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
    }
}

fn start_mysql(ports: &RegionstoreRun) -> Result<MysqlContainer, String> {
    let name = &ports.mysql_name;
    let _ = Command::new("docker")
        .args(["rm", "-f", name])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status();
    println!(
        "$ docker run --name {name} -p 127.0.0.1:{}:3306 mysql:8.4",
        ports.mysql_port
    );
    let status = Command::new("docker")
        .args([
            "run",
            "-d",
            "--name",
            name,
            "-e",
            "MYSQL_ROOT_PASSWORD=ferroan",
            "-e",
            "MYSQL_DATABASE=ferroan",
            "-e",
            "MYSQL_USER=ferroan",
            "-e",
            "MYSQL_PASSWORD=ferroan",
            "-p",
            &format!("127.0.0.1:{}:3306", ports.mysql_port),
            "mysql:8.4",
            "--character-set-server=utf8mb3",
            "--collation-server=utf8mb3_general_ci",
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
    let container = MysqlContainer { name: name.clone() };
    // Over TCP: the image's first-start server answers on its socket only
    // (`--skip-networking`) and then restarts, so a socket ping can pass
    // before the published port accepts the seed.
    for _ in 0..60 {
        let ready = Command::new("docker")
            .args([
                "exec",
                name,
                "mysqladmin",
                "ping",
                "--protocol=TCP",
                "-h127.0.0.1",
                "-uroot",
                "-pferroan",
                "--silent",
            ])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
        if matches!(ready, Ok(status) if status.success()) {
            return Ok(container);
        }
        thread::sleep(Duration::from_secs(1));
    }
    Err("MySQL container did not become ready".to_owned())
}

struct PostgresContainer {
    name: String,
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

fn start_postgres(ports: &RegionstoreRun) -> Result<PostgresContainer, String> {
    let name = &ports.postgres_name;
    let _ = Command::new("docker")
        .args(["rm", "-f", name])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status();
    println!(
        "$ docker run --name {name} -p 127.0.0.1:{}:5432 postgres:16",
        ports.postgres_port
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
            &format!("127.0.0.1:{}:5432", ports.postgres_port),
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
    let container = PostgresContainer { name: name.clone() };
    for _ in 0..60 {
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

fn postgres_urls(port: u16) -> (String, String) {
    let csharp = format!(
        "Host=127.0.0.1;Port={port};Database=ferroan;Username=ferroan;Password=ferroan;SSL Mode=Disable;Pooling=false"
    );
    let rust = format!(
        "Host=127.0.0.1;Port={port};Database=ferroan;Username=ferroan;Password=ferroan;SSL Mode=Disable"
    );
    (csharp, rust)
}

fn postgres_cross(root: &Path, dll: &Path, pin: &str, ports: &RegionstoreRun) -> ExitCode {
    let (csharp, rust_url) = postgres_urls(ports.postgres_port);
    if run_oracle(dll, "postgres-seed", &["postgres-seed", &csharp]).is_none() {
        return ExitCode::FAILURE;
    }
    let fresh = match run_oracle(
        dll,
        "postgres-load",
        &["postgres-load", &csharp, REGION, pin],
    ) {
        Some(text) => text,
        None => return ExitCode::FAILURE,
    };
    let dump = root.join(POSTGRES_DUMP);
    let committed = match fs::read_to_string(&dump) {
        Ok(text) => text,
        Err(error) => {
            eprintln!("{LABEL}: could not read {}: {error}", dump.display());
            return ExitCode::FAILURE;
        }
    };
    if fresh != committed {
        eprintln!(
            "{LABEL}: PostgreSQL oracle dump differs from {}",
            POSTGRES_DUMP
        );
        keep_fresh(root, "objects-postgres.fresh.json", &fresh);
        return ExitCode::FAILURE;
    }
    println!("{LABEL}: PostgreSQL oracle dump matches {POSTGRES_DUMP}");
    if postgres_tests(root, dll, &rust_url, &csharp) {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}

/// `ado` is the C# connection string the terrain tests hand the oracle.
fn postgres_tests(root: &Path, dll: &Path, connection: &str, ado: &str) -> bool {
    let mut command = Command::new("cargo");
    command
        .current_dir(root)
        .env("FERROAN_REGIONSTORE", "1")
        .env("FERROAN_REGIONSTORE_ORACLE", dll)
        .env("FERROAN_REGIONSTORE_CROSS", "1")
        .env("FERROAN_REGIONSTORE_POSTGRES", connection)
        .env("FERROAN_REGIONSTORE_POSTGRES_ADO", ado)
        .args([
            "test",
            "-p",
            "ferroan-scene",
            "--lib",
            "regionstore_postgres",
            "--",
            "--nocapture",
        ]);
    println!("$ cargo test -p ferroan-scene --lib regionstore_postgres");
    match command.status() {
        Ok(status) if status.success() => true,
        Ok(status) => {
            eprintln!("{LABEL}: PostgreSQL fixture tests exited with {status}");
            false
        }
        Err(error) => {
            eprintln!("{LABEL}: could not run cargo: {error}");
            false
        }
    }
}

fn mysql_urls(port: u16) -> (String, String) {
    let csharp = format!(
        "Server=127.0.0.1;Port={port};Database=ferroan;User ID=ferroan;Password=ferroan;SslMode=None;Pooling=false"
    );
    let rust = format!(
        "Server=127.0.0.1;Port={port};Database=ferroan;User ID=ferroan;Password=ferroan;SslMode=None"
    );
    (csharp, rust)
}

fn mysql_cross(root: &Path, dll: &Path, pin: &str, ports: &RegionstoreRun) -> ExitCode {
    let (csharp, rust_url) = mysql_urls(ports.mysql_port);
    if run_oracle(dll, "mysql-seed", &["mysql-seed", &csharp]).is_none() {
        return ExitCode::FAILURE;
    }
    let fresh = match run_oracle(dll, "mysql-load", &["mysql-load", &csharp, REGION, pin]) {
        Some(text) => text,
        None => return ExitCode::FAILURE,
    };
    let dump = root.join(MYSQL_DUMP);
    let committed = match fs::read_to_string(&dump) {
        Ok(text) => text,
        Err(error) => {
            eprintln!("{LABEL}: could not read {}: {error}", dump.display());
            return ExitCode::FAILURE;
        }
    };
    if fresh != committed {
        eprintln!("{LABEL}: MySQL oracle dump differs from {}", MYSQL_DUMP);
        keep_fresh(root, "objects-mysql.fresh.json", &fresh);
        return ExitCode::FAILURE;
    }
    println!("{LABEL}: MySQL oracle dump matches {MYSQL_DUMP}");
    if mysql_tests(root, dll, &rust_url, &csharp) {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}

/// `ado` is the C# connection string the terrain tests hand the oracle.
fn mysql_tests(root: &Path, dll: &Path, connection: &str, ado: &str) -> bool {
    let mut command = Command::new("cargo");
    command
        .current_dir(root)
        .env("FERROAN_REGIONSTORE", "1")
        .env("FERROAN_REGIONSTORE_ORACLE", dll)
        .env("FERROAN_REGIONSTORE_CROSS", "1")
        .env("FERROAN_REGIONSTORE_MYSQL", connection)
        .env("FERROAN_REGIONSTORE_MYSQL_ADO", ado)
        .args([
            "test",
            "-p",
            "ferroan-scene",
            "--lib",
            "regionstore_",
            "--",
            "--nocapture",
        ]);
    println!("$ cargo test -p ferroan-scene --lib regionstore_");
    match command.status() {
        Ok(status) if status.success() => true,
        Ok(status) => {
            eprintln!("{LABEL}: MySQL fixture tests exited with {status}");
            false
        }
        Err(error) => {
            eprintln!("{LABEL}: could not run cargo: {error}");
            false
        }
    }
}

fn run_oracle(dll: &Path, label: &str, args: &[&str]) -> Option<String> {
    println!("$ dotnet {} {label}", dll.display());
    let mut command = crate::dotnet_ci::command("dotnet");
    command.arg(dll).args(args);
    match command.output() {
        Ok(output) if output.status.success() => {
            let stderr = String::from_utf8_lossy(&output.stderr);
            if !stderr.trim().is_empty() {
                eprint!("{stderr}");
            }
            Some(String::from_utf8_lossy(&output.stdout).into_owned())
        }
        Ok(output) => {
            eprintln!(
                "{LABEL}: {label} exited with {}\n{}",
                output.status,
                String::from_utf8_lossy(&output.stderr).trim()
            );
            None
        }
        Err(error) => {
            eprintln!("{LABEL}: could not run dotnet: {error}");
            None
        }
    }
}

fn dispatch(writing: bool) -> ExitCode {
    let root = crate::repo_root();
    let dll = match build_oracle() {
        Ok(path) => path,
        Err(code) => return code,
    };
    let pinned = match revision_in_use(&root) {
        Ok(pin) => pin,
        Err(error) => {
            eprintln!("{LABEL}: {error}");
            return ExitCode::FAILURE;
        }
    };
    if writing {
        return write_fixture(&root, &dll, &pinned);
    }
    verify_fixture(&root, &dll)
}

fn build_oracle() -> Result<std::path::PathBuf, ExitCode> {
    let root = crate::repo_root();
    let source = match reference_root() {
        Ok(path) => path.join("OpenSim-Tranquillity"),
        Err(error) => {
            eprintln!("{LABEL}: {error}");
            return Err(ExitCode::FAILURE);
        }
    };
    let source_head = match git(&source, &["rev-parse", "HEAD"]) {
        Ok(head) => head,
        Err(error) => {
            eprintln!("{LABEL}: {error}");
            return Err(ExitCode::FAILURE);
        }
    };
    let reference = match prepare(source.parent().unwrap_or(&source).to_path_buf()) {
        Ok(path) => path,
        Err(error) => {
            eprintln!("{LABEL}: {error}");
            return Err(ExitCode::FAILURE);
        }
    };
    let pinned = match fs::read_to_string(root.join("docs/REFERENCES.md"))
        .map_err(|error| error.to_string())
        .and_then(|text| pinned_revision(&text))
    {
        Ok(pin) => pin,
        Err(error) => {
            eprintln!("{LABEL}: {error}");
            return Err(ExitCode::FAILURE);
        }
    };
    let clone = reference.join("OpenSim-Tranquillity");
    if let Err(error) = detach_at_pin(&clone, &source, &pinned) {
        eprintln!("{LABEL}: {error}");
        return Err(ExitCode::FAILURE);
    }
    if let Err(error) = pinned_and_checked(&root, &reference) {
        eprintln!("{LABEL}: {error}");
        return Err(ExitCode::FAILURE);
    }
    let artifacts = root.join(ARTIFACTS);
    if let Err(error) = fs::create_dir_all(&artifacts) {
        eprintln!("{LABEL}: could not create {}: {error}", artifacts.display());
        return Err(ExitCode::FAILURE);
    }
    let project = root.join(PROJECT);
    if !dotnet(
        LABEL,
        &root,
        &reference,
        &artifacts,
        &project,
        "build",
        false,
        &[],
    ) {
        return Err(fail_if_dirty(LABEL, &reference));
    }
    if !checkout_is_clean(LABEL, &reference) {
        return Err(ExitCode::FAILURE);
    }
    if !source_unchanged(&source, &source_head) {
        return Err(ExitCode::FAILURE);
    }
    let dll = artifacts.join(DLL);
    if !dll.is_file() {
        eprintln!("{LABEL}: missing {}", dll.display());
        return Err(ExitCode::FAILURE);
    }
    Ok(dll)
}

/// The clone's `git rev-parse HEAD`, which is the revision a fixture records.
fn revision_in_use(root: &Path) -> Result<String, String> {
    let text =
        fs::read_to_string(root.join("docs/REFERENCES.md")).map_err(|error| error.to_string())?;
    let pinned = pinned_revision(&text)?;
    let clone = root.join(".scratch/oracle-sources/OpenSim-Tranquillity");
    crate::oracle_reference::require_head(&clone, "OpenSim-Tranquillity", &pinned)
}

fn detach_at_pin(clone: &Path, source: &Path, pin: &str) -> Result<(), String> {
    if git(clone, &["cat-file", "-e", &format!("{pin}^{{commit}}")]).is_err() {
        let remote = source.to_str().ok_or("reference path is not UTF-8")?;
        git(clone, &["fetch", remote, pin])?;
    }
    git(clone, &["checkout", "--detach", pin])?;
    Ok(())
}

fn source_unchanged(source: &Path, head: &str) -> bool {
    match git(source, &["rev-parse", "HEAD"]) {
        Ok(now) if now == head => {}
        Ok(now) => {
            eprintln!("{LABEL}: the reference checkout moved from {head} to {now}");
            return false;
        }
        Err(error) => {
            eprintln!("{LABEL}: {error}");
            return false;
        }
    }
    match git(source, &["status", "--porcelain"]) {
        Ok(status) if status.is_empty() => true,
        Ok(status) => {
            eprintln!("{LABEL}: the reference checkout is no longer clean:\n{status}");
            false
        }
        Err(error) => {
            eprintln!("{LABEL}: {error}");
            false
        }
    }
}

fn write_fixture(root: &Path, dll: &Path, pin: &str) -> ExitCode {
    let db = root.join(FIXTURE);
    let dump = root.join(DUMP);
    if let Some(parent) = db.parent()
        && let Err(error) = fs::create_dir_all(parent)
    {
        eprintln!("{LABEL}: could not create {}: {error}", parent.display());
        return ExitCode::FAILURE;
    }
    if db.exists()
        && let Err(error) = fs::remove_file(&db)
    {
        eprintln!("{LABEL}: could not replace {}: {error}", db.display());
        return ExitCode::FAILURE;
    }
    let db_arg = db.display().to_string();
    if !oracle(dll, &["seed", &db_arg]) {
        return ExitCode::FAILURE;
    }
    let json = match oracle_stdout(dll, &["load", &db_arg, REGION, pin]) {
        Some(text) => text,
        None => return ExitCode::FAILURE,
    };
    if let Err(error) = fs::write(&dump, json) {
        eprintln!("{LABEL}: could not write {}: {error}", dump.display());
        return ExitCode::FAILURE;
    }
    println!("{LABEL}: wrote {} and {}", FIXTURE, DUMP);
    ExitCode::SUCCESS
}

fn verify_fixture(root: &Path, dll: &Path) -> ExitCode {
    let mut command = Command::new("cargo");
    command
        .current_dir(root)
        .env("FERROAN_REGIONSTORE", "1")
        .env("FERROAN_REGIONSTORE_ORACLE", dll)
        .args([
            "test",
            "-p",
            "ferroan-scene",
            "--lib",
            "regionstore_",
            "--",
            "--nocapture",
        ]);
    println!("$ cargo test -p ferroan-scene --lib regionstore_");
    match command.status() {
        Ok(status) if status.success() => ExitCode::SUCCESS,
        Ok(status) => {
            eprintln!("{LABEL}: fixture tests exited with {status}");
            ExitCode::FAILURE
        }
        Err(error) => {
            eprintln!("{LABEL}: could not run cargo: {error}");
            ExitCode::FAILURE
        }
    }
}

fn oracle(dll: &Path, args: &[&str]) -> bool {
    oracle_stdout(dll, args).is_some()
}

fn oracle_stdout(dll: &Path, args: &[&str]) -> Option<String> {
    let mut command = crate::dotnet_ci::command("dotnet");
    command.arg(dll).args(args);
    println!("$ dotnet {} {}", dll.display(), args.join(" "));
    match command.output() {
        Ok(output) if output.status.success() => {
            let stderr = String::from_utf8_lossy(&output.stderr);
            if !stderr.trim().is_empty() {
                eprint!("{stderr}");
            }
            Some(String::from_utf8_lossy(&output.stdout).into_owned())
        }
        Ok(output) => {
            eprintln!(
                "{LABEL}: oracle exited with {}\n{}",
                output.status,
                String::from_utf8_lossy(&output.stderr).trim()
            );
            None
        }
        Err(error) => {
            eprintln!("{LABEL}: could not run dotnet: {error}");
            None
        }
    }
}
