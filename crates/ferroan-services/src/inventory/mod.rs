// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT

//! Inventory stores over the `inventoryfolders` and `inventoryitems` tables,
//! on SQLite (`XInventoryStore`), MySQL (`InventoryStore` version 8) and
//! PostgreSQL (`InventoryStore` version 11).
//!
//! `store.rs` is `IXInventoryData`: folders and items read by a
//! field list, stored, deleted by one field and by a field list, moved, and the
//! two reads a login makes, active gestures and asset permissions. `pgsql.rs`
//! is the same thirteen operations over the PostgreSQL `InventoryStore` tables,
//! which bind the schema's own types and quote the four column names the pin
//! leaves unquoted (TB274, D164). There are no service rules and no HTTP here;
//! those are P1.5d and P1.5e.
//!
//! `cargo xtask inventory cross sqlite`, `cargo xtask inventory cross mysql`
//! and `cargo xtask inventory cross postgres` have the pinned plugin and this
//! store read each other's rows — `tests.rs` on one database file and on a
//! throwaway PostgreSQL 16 database loaded from
//! `fixtures/db/postgres/schema.sql`, and `mysql_tests.rs` on the shared MySQL
//! server.

pub mod model;
pub mod pgsql;
pub mod store;

#[cfg(test)]
mod mysql_tests;
#[cfg(test)]
mod tests;

/// The mutex every inventory bound test and the MySQL cross-read take for
/// their whole bodies. `ferroan_diag`'s counters are process-global and libtest
/// runs `#[tokio::test]` bodies in parallel, so a refusal from one test landing
/// between another's `before` snapshot and its re-read would satisfy that
/// test's `> before` assertion without its own call having reported anything —
/// and the ids are shared across this module: the SQLite and PostgreSQL bound
/// tests in `tests.rs` and the MySQL one in `mysql_tests.rs` all report
/// `inventory.rows` and `inventory.row-bytes`. The cross-read takes it for the
/// same reason on the tables rather than the counters: it compares both
/// inventory tables' counts around itself, which the MySQL bound test's
/// 45,000 rows would move. Each test holds the guard for its whole body, so
/// every counter delta and every count a test compares is its own.
#[cfg(test)]
pub(crate) static BOUNDS_SERIAL: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

pub use model::{Folder, Item};
pub use pgsql::PostgresInventoryStore;
pub use store::{InventoryStore, StoreError};
