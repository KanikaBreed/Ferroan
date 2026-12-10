// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT

//! Inventory stores over the `XInventoryStore` tables.
//!
//! `store.rs` is the SQLite `IXInventoryData`: folders and items read by a
//! field list, stored, deleted by one field and by a field list, moved, and the
//! two reads a login makes, active gestures and asset permissions. `pgsql.rs`
//! is the same thirteen operations over the PostgreSQL `InventoryStore` tables,
//! which bind the schema's own types and quote the four column names the pin
//! leaves unquoted (TB274, D164). There are no service rules and no HTTP here;
//! those are P1.5d and P1.5e. MySQL is P1.5b.
//!
//! `cargo xtask inventory cross sqlite` has the pinned plugin and this store
//! read each other's rows on one database file, and `cargo xtask inventory cross
//! postgres` does the same on a throwaway PostgreSQL 16 database loaded from
//! `fixtures/db/postgres/schema.sql`.

pub mod model;
pub mod pgsql;
pub mod store;

#[cfg(test)]
mod tests;

pub use model::{Folder, Item};
pub use pgsql::PostgresInventoryStore;
pub use store::{InventoryStore, StoreError};
