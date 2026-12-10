// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT

//! Inventory stores over the `XInventoryStore` tables.
//!
//! `store.rs` is the SQLite `IXInventoryData`: folders and items read by a
//! field list, stored, deleted by one field and by a field list, moved, and the
//! two reads a login makes, active gestures and asset permissions. `pgsql.rs`
//! is the same thirteen operations over the PostgreSQL `InventoryStore` tables,
//! which bind the schema's own types and quote the four column names the pin
//! leaves unquoted (TB274, D164). `service.rs` is `XInventoryService` over
//! the SQLite store — the eleven reads and the writes — and `http.rs` is the
//! `POST /xinventory` connector that encodes both. MySQL is P1.5b.
//!
//! `cargo xtask inventory cross sqlite` has the pinned plugin and this store
//! read each other's rows on one database file, `cargo xtask inventory cross
//! postgres` does the same on a throwaway PostgreSQL 16 database loaded from
//! `fixtures/db/postgres/schema.sql`, and `cargo xtask inventory service-verify`
//! compares the connector's replies and the rows its writes leave with the
//! pinned handler's over SQLite.

pub mod http;
pub mod model;
pub mod open;
pub mod pgsql;
pub mod service;
pub mod store;

#[cfg(test)]
mod tests;

pub use http::{FAILURE_XML, InventoryHttp, MAX_MULTI_IDS, MAX_REPLY_ROWS, SUCCESS_XML};
pub use model::{Folder, Item};
pub use open::InventoryError;
pub use pgsql::PostgresInventoryStore;
pub use service::{
    CollectionView, FolderBase, FolderView, InventoryService, ItemBase, ItemView, MAX_PARENT_WALK,
    MAX_PURGE_DEPTH,
};
pub use store::{InventoryStore, StoreError};
