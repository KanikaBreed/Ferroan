// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! Open SQLite databases created by Tranquillity's `Migration.Update`.

// Integration tests are a test crate; the production lints stay on the library.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use std::env;
use std::fs;
use std::path::PathBuf;

use ferroan_db::{Backend, Pool, TRANQUILLITY_REVISION, expected_stores, open_sqlite_file};
use sqlx::sqlite::{SqliteConnectOptions, SqlitePoolOptions};

#[tokio::test]
async fn committed_sqlite_stores_match_tranquillity() {
    let dir = fixture_dir();
    let manifest = fs::read_to_string(dir.join("manifest.txt"))
        .expect("fixtures/db/sqlite/manifest.txt is missing; run cargo xtask schema generate");
    let manifest = manifest.replace("\r\n", "\n");
    let mut lines = manifest.lines();
    assert_eq!(lines.next(), Some("format 1"));
    let revision_line = format!("revision {TRANQUILLITY_REVISION}");
    assert_eq!(lines.next(), Some(revision_line.as_str()));
    let mut seen = Vec::new();
    for line in lines {
        if line.is_empty() {
            continue;
        }
        let mut parts = line.split(' ');
        let name = parts.next().unwrap();
        let version: i32 = parts.next().unwrap().parse().unwrap();
        let file = parts.next().unwrap();
        assert!(parts.next().is_none());
        assert_eq!(file, format!("{name}.db"));
        let expected = expected_stores(Backend::Sqlite)
            .iter()
            .find(|store| store.name == name)
            .unwrap_or_else(|| panic!("manifest store {name} is not in the catalog"));
        assert_eq!(version, expected.version, "{name}");
        open_sqlite_file(&dir.join(file), &[name])
            .await
            .unwrap_or_else(|error| panic!("{name}: {error}"));
        seen.push(name.to_string());
    }
    let catalog: Vec<&str> = expected_stores(Backend::Sqlite)
        .iter()
        .map(|store| store.name)
        .collect();
    let seen_ref: Vec<&str> = seen.iter().map(String::as_str).collect();
    assert_eq!(seen_ref, catalog);
}

#[tokio::test]
async fn a_changed_version_is_refused() {
    let source = fixture_dir().join("AssetStore.db");
    let (dir, _dir) = scratch_dir();
    let path = dir.join("AssetStore.db");
    fs::copy(&source, &path).unwrap();
    let options = SqliteConnectOptions::new()
        .filename(&path)
        .create_if_missing(false);
    let pool = SqlitePoolOptions::new()
        .max_connections(1)
        .connect_with(options)
        .await
        .unwrap();
    sqlx::query("UPDATE migrations SET version = version + 1 WHERE name = 'AssetStore'")
        .execute(&pool)
        .await
        .unwrap();
    pool.close().await;
    let error = open_sqlite_file(&path, &["AssetStore"])
        .await
        .expect_err("a database Tranquillity did not migrate to this version must be refused");
    let text = error.to_string();
    assert!(text.contains("AssetStore"), "{text}");
    assert!(text.contains("expects 6"), "{text}");
}

#[tokio::test]
async fn a_database_without_the_migrations_table_is_refused() {
    let (dir, _dir) = scratch_dir();
    let path = dir.join("empty.db");
    let options = SqliteConnectOptions::new()
        .filename(&path)
        .create_if_missing(true);
    let pool = SqlitePoolOptions::new()
        .max_connections(1)
        .connect_with(options)
        .await
        .unwrap();
    pool.close().await;
    let error = Pool::open(
        Backend::Sqlite,
        &format!("Data Source={};Version=3", path.display()),
        &["AssetStore"],
    )
    .await
    .expect_err("an empty file is not a Tranquillity database");
    let text = error.to_string();
    assert!(text.contains("migrations") || text.contains("-1"), "{text}");
}

#[tokio::test]
async fn mysql_url_is_checked_when_a_server_is_configured() {
    let Ok(url) = env::var("FERROAN_MYSQL_URL") else {
        eprintln!("FERROAN_MYSQL_URL is unset; MySQL schema check was not run");
        return;
    };
    if url.is_empty() {
        eprintln!("FERROAN_MYSQL_URL is empty; MySQL schema check was not run");
        return;
    }
    let pool = Pool::connect_sqlx_url(&url)
        .await
        .unwrap_or_else(|error| panic!("{error}"));
    let names: Vec<&str> = expected_stores(Backend::Mysql)
        .iter()
        .map(|store| store.name)
        .collect();
    pool.require_stores(&names)
        .await
        .unwrap_or_else(|error| panic!("{error}"));
    let _ = pool;
}

#[tokio::test]
async fn postgres_url_is_checked_when_a_server_is_configured() {
    let Ok(url) = env::var("FERROAN_POSTGRES_URL") else {
        eprintln!("FERROAN_POSTGRES_URL is unset; PostgreSQL schema check was not run");
        return;
    };
    if url.is_empty() {
        eprintln!("FERROAN_POSTGRES_URL is empty; PostgreSQL schema check was not run");
        return;
    }
    let pool = Pool::connect_sqlx_url(&url)
        .await
        .unwrap_or_else(|error| panic!("{error}"));
    let names: Vec<&str> = expected_stores(Backend::Postgres)
        .iter()
        .map(|store| store.name)
        .collect();
    pool.require_stores(&names)
        .await
        .unwrap_or_else(|error| panic!("{error}"));
}

/// Hand a connection back to the pool and let its return start: the return
/// task passes the pool's `is_closed` check and parks on its release ping, so
/// a close that starts now sees it still checked out. This is the order in
/// which sqlx 0.8's own `close` leaves the connection on the idle queue, open.
///
/// Returns still running from earlier queries (the open's version check) are
/// let finish first, so the one staged here is the only one in flight.
async fn start_a_return(pool: &sqlx::SqlitePool) {
    for _ in 0..200 {
        if usize::try_from(pool.size()).unwrap() == pool.num_idle() {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(5)).await;
    }
    assert_eq!(usize::try_from(pool.size()).unwrap(), pool.num_idle());
    let connection = pool.acquire().await.unwrap();
    drop(connection);
    tokio::task::yield_now().await;
}

#[tokio::test]
async fn closing_a_pool_closes_a_connection_returned_during_the_close() {
    let (dir, guard) = scratch_dir();
    let path = dir.join("AuthStore.db");
    fs::copy(fixture_dir().join("AuthStore.db"), &path).unwrap();
    let pool = SqlitePoolOptions::new()
        .max_connections(ferroan_db::MAX_POOL_CONNECTIONS)
        .connect_with(SqliteConnectOptions::new().filename(&path))
        .await
        .unwrap();
    start_a_return(&pool).await;
    ferroan_db::close_sqlx_pool(&pool).await;
    assert_eq!(pool.size(), 0, "a connection is still open after the close");
    drop(pool);
    guard.assert_removed();
}

#[tokio::test]
async fn closing_a_ferroan_pool_closes_a_connection_returned_during_the_close() {
    let (dir, guard) = scratch_dir();
    let path = dir.join("AuthStore.db");
    fs::copy(fixture_dir().join("AuthStore.db"), &path).unwrap();
    // `connect` skips the version check, so the pool holds one connection:
    // a second idle connection would be closed first, and that close's wait
    // would let the staged return land before the last pass over the queue.
    let source = format!("Data Source={};Version=3", path.to_str().unwrap());
    let pool = Pool::connect(Backend::Sqlite, &source).await.unwrap();
    let handle = pool.sqlite().unwrap().clone();
    start_a_return(&handle).await;
    pool.close().await;
    assert_eq!(
        handle.size(),
        0,
        "a connection is still open after the close"
    );
    drop(handle);
    guard.assert_removed();
}

#[tokio::test]
async fn closing_a_pool_waits_for_a_connection_closing_in_its_return_task() {
    let (dir, guard) = scratch_dir();
    let path = dir.join("AuthStore.db");
    fs::copy(fixture_dir().join("AuthStore.db"), &path).unwrap();
    let pool = SqlitePoolOptions::new()
        .max_connections(ferroan_db::MAX_POOL_CONNECTIONS)
        .connect_with(SqliteConnectOptions::new().filename(&path))
        .await
        .unwrap();
    // One connection idle, one checked out.
    let held = pool.acquire().await.unwrap();
    let idle = pool.acquire().await.unwrap();
    drop(idle);
    for _ in 0..200 {
        if pool.num_idle() == 1 {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(5)).await;
    }
    assert_eq!(pool.num_idle(), 1);
    // The checked-out one goes back through a task that has not run yet. The
    // close closes the idle one first and, in doing so, releases a permit it
    // never held, so its final wait ends while the returned connection is
    // still in that task.
    drop(held);
    ferroan_db::close_sqlx_pool(&pool).await;
    assert_eq!(pool.size(), 0, "a connection is still open after the close");
    drop(pool);
    guard.assert_removed();
}

fn fixture_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/db/sqlite")
}

fn scratch_dir() -> (PathBuf, ferroan_testkit::TempDir) {
    let dir = ferroan_testkit::TempDir::new("ferroan-db");
    (dir.path().to_path_buf(), dir)
}
