// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT

//! Q579: the friends and mute-list reads must not copy an oversized database
//! cell into a Rust `String` before their row-byte bound refuses it.
//!
//! A database row is outside input (AGENTS.md §6), and SQLite does not enforce
//! a column's declared width, so a `Friends` or `MuteList` table can hold a
//! cell far wider than the pin's schema. Both stores carry a `*.row-bytes`
//! bound (1 MiB of column text per read, `docs/LIMITS.md`); before this
//! round the bound fired only after `cell!` had already copied the whole cell
//! into a `String`, so the allocation a bound exists to refuse was the one
//! thing left unbounded. The reads now measure every cell in SQL and answer
//! NULL for a row whose own measured total passes the bound, as the inventory
//! and avatar stores do, and refuse on the measured total.
//!
//! The verdict (a refusal, reported through the limit id) is the same either
//! way, so this file pins the difference that is observable: the process high
//! water mark of a reader that never seeded anything itself. The parent seeds
//! a 64 MiB cell — its own heap takes the hit — then spawns a child of this
//! test binary that opens the database fresh, reads, and asserts both the
//! refusal and that `VmHWM` did not grow by anywhere near the cell. On the
//! unfixed code the child copies the cell and fails; on the fixed code the
//! cell is measured and nulled in SQL and the child passes. The child pattern
//! is the physics crate's bounded observation; the whole file is Linux-only
//! because the high water mark comes from `/proc/self/status`.

#![cfg(target_os = "linux")]
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::LazyLock;
use std::time::{Duration, Instant};

use ferroan_db::{Backend, Pool};
use ferroan_services::friends::FriendsStore;
use ferroan_services::mutelist::MuteListStore;
use tokio::sync::Mutex;
use uuid::Uuid;

/// The cell size the probe seeds. Past every bound the reads carry, and small
/// enough that the seed itself stays quick.
const CELL_BYTES: usize = 64 * 1024 * 1024;

/// A refusal may not grow the high water mark by more than this. SQLite must
/// read the cell to measure it, so even the fixed read grows by about the cell
/// (1x); the unfixed read grows by about twice the cell, because the driver
/// copies the cell into a Rust `String` on top of SQLite's read. The ceiling
/// sits at 1.5x the cell: the fixed read clears it with half the cell to spare,
/// and the unfixed copy passes it by half the cell. The cell is large enough
/// that this window is tens of megabytes wide, so a loaded host cannot blur it.
const GROWTH_CEILING_KIB: u64 = (CELL_BYTES as u64 / 1024 * 3) / 2;

/// The child runs the read named below with these set; the parent sets them
/// on the spawned test binary.
const CHILD_DB: &str = "FERROAN_FUZZ_STORE_CELL_DB";
const CHILD_KEY: &str = "FERROAN_FUZZ_STORE_CELL_KEY";
const CHILD_TABLE: &str = "FERROAN_FUZZ_STORE_CELL_TABLE";

/// The child's wall budget: the read copies megabytes or refuses in
/// milliseconds, so anything past this is a hang, not a slow read.
const CHILD_BUDGET: Duration = Duration::from_secs(120);

/// The two probes share one process, and the high water mark is
/// process-wide, so they take one mutex the way the inventory bound tests do.
static CELLS_SERIAL: LazyLock<Mutex<()>> = LazyLock::new(|| Mutex::new(()));

/// `VmHWM` of this process, in KiB, from `/proc/self/status`.
fn vm_hwm_kib() -> u64 {
    let status = std::fs::read_to_string("/proc/self/status").expect("read /proc/self/status");
    for line in status.lines() {
        if let Some(rest) = line.strip_prefix("VmHWM:") {
            return rest
                .split_whitespace()
                .next()
                .and_then(|value| value.parse().ok())
                .expect("VmHWM in KiB");
        }
    }
    panic!("no VmHWM line");
}

fn fixture_db(name: &str) -> std::path::PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../fixtures/db/sqlite")
        .join(name)
}

/// Copy a fixture database into a fresh folder and hand back the path with
/// the guard that removes it.
fn seeded_fixture(name: &str) -> (std::path::PathBuf, ferroan_testkit::TempDir) {
    let dir = ferroan_testkit::TempDir::new("ferroan-store-cell");
    let path = dir.path().join(name);
    std::fs::copy(fixture_db(name), &path).unwrap();
    (path, dir)
}

/// The child: open the database the parent seeded, read it, and assert the
/// refusal and the high water mark. Under an ordinary `cargo test` run the
/// marker is unset and this test does nothing.
#[tokio::test]
async fn the_child_refuses_the_huge_cell_without_copying_it() {
    let Some(db) = std::env::var_os(CHILD_DB) else {
        return;
    };
    let key = std::env::var(CHILD_KEY).expect("the read key");
    let table = std::env::var(CHILD_TABLE).expect("the table");
    let connection = format!("Data Source={};Version=3;", db.to_string_lossy());
    let pool = Pool::connect(Backend::Sqlite, &connection).await.unwrap();
    let before = vm_hwm_kib();
    let grown = match table.as_str() {
        "friends" => {
            let store = FriendsStore::new(pool, "Friends").expect("the friends store");
            let outcome = store.get_friends(&key).await;
            let grown = vm_hwm_kib().saturating_sub(before);
            store.close().await;
            // The refusal must be the bound's own, not a database error: an
            // address-space cap that stops SQLite mid-read would answer a
            // `Db` error here and prove nothing about the copy.
            assert!(
                matches!(outcome, Err(ferroan_services::friends::StoreError::Limit)),
                "the friends read refused with {outcome:?}, and not with the bound"
            );
            grown
        }
        "mutelist" => {
            let store = MuteListStore::new(pool);
            let outcome = store.get(Uuid::parse_str(&key).expect("the agent")).await;
            let grown = vm_hwm_kib().saturating_sub(before);
            store.close().await;
            assert!(
                matches!(outcome, Err(ferroan_services::mutelist::StoreError::Limit)),
                "the mute-list read refused with {outcome:?}, and not with the bound"
            );
            grown
        }
        other => panic!("unknown table {other}"),
    };
    assert!(
        grown <= GROWTH_CEILING_KIB,
        "the read copied the cell: VmHWM grew {grown} KiB for a \
         {}-byte cell",
        CELL_BYTES
    );
}

/// Run the child read and fail with the child's own assertion when it does
/// not come back clean inside [`CHILD_BUDGET`].
fn run_child_read(table: &str, key: &str, db: &Path) {
    let exe = std::env::current_exe().expect("the test binary path");
    let mut command = Command::new(exe);
    command
        .arg("--exact")
        .arg("the_child_refuses_the_huge_cell_without_copying_it")
        .arg("--nocapture")
        .arg("--test-threads=1")
        // The child's stdout is its harness; its stderr carries the
        // assertion, which the parent reports on failure. The child writes
        // a few lines, far under the pipe buffer, so the parent may wait
        // before reading.
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .env(CHILD_DB, db)
        .env(CHILD_KEY, key)
        .env(CHILD_TABLE, table);
    let start = Instant::now();
    let mut child = command.spawn().expect("spawn the child read");
    let stderr = child.stderr.take();
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) if start.elapsed() < CHILD_BUDGET => {
                std::thread::sleep(Duration::from_millis(20));
            }
            Ok(None) => {
                let _ = child.kill();
                let _ = child.wait();
                panic!("the child read ran past {CHILD_BUDGET:?} on {table}");
            }
            Err(error) => panic!("waiting on the child read failed: {error}"),
        }
    };
    if !status.success() {
        let mut output = String::new();
        if let Some(mut pipe) = stderr {
            use std::io::Read;
            let _ = pipe.read_to_string(&mut output);
        }
        panic!("the child read did not survive the huge cell (status {status}):\n{output}");
    }
}

async fn seed_cell(path: &Path, sql: &str, binds: &[&str]) {
    let connection = format!("Data Source={};Version=3;", path.display());
    let pool = Pool::connect(Backend::Sqlite, &connection).await.unwrap();
    let cell = "h".repeat(CELL_BYTES);
    let mut query = sqlx::query(sql);
    for bind in binds.iter().copied().chain(std::iter::once(cell.as_str())) {
        query = query.bind(bind);
    }
    query
        .execute(pool.sqlite().expect("a SQLite pool"))
        .await
        .unwrap();
    pool.close().await;
}

#[tokio::test]
async fn a_huge_friends_cell_never_reaches_a_rust_string() {
    let _serial = CELLS_SERIAL.lock().await;
    let principal = "99999999-9999-4999-8999-999999999999";
    let (path, dir) = seeded_fixture("FriendsStore.db");
    // The oversized cell goes in `Offered`, a column the join never compares:
    // a cell in `Friend` or `PrincipalID` is read again to evaluate the join
    // condition, and that re-read — not the Rust copy — would dominate the
    // high water mark and hide the difference this test pins.
    seed_cell(
        &path,
        "insert or replace into Friends (PrincipalID, Friend, Flags, Offered) \
         values (?, '11111111-1111-4111-8111-111111111111', '1', ?)",
        &[principal],
    )
    .await;
    run_child_read("friends", principal, &path);
    dir.assert_removed();
}

#[tokio::test]
async fn a_huge_mutelist_cell_never_reaches_a_rust_string() {
    let _serial = CELLS_SERIAL.lock().await;
    let agent = "eeeeeeee-eeee-4eee-8eee-eeeeeeeeeeee";
    let (path, dir) = seeded_fixture("MuteListStore.db");
    seed_cell(
        &path,
        "insert or replace into MuteList (AgentID, MuteID, MuteName, MuteType, MuteFlags, Stamp) \
         values (?, '11111111-1111-4111-8111-111111111111', ?, '1', '0', '0')",
        &[agent],
    )
    .await;
    run_child_read("mutelist", agent, &path);
    dir.assert_removed();
}
