// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT

//! Inventory stores over the `inventoryfolders` and `inventoryitems` tables,
//! on SQLite (`XInventoryStore`) and MySQL (`InventoryStore` version 8).
//!
//! `store.rs` is `IXInventoryData`: folders and items read by a
//! field list, stored, deleted by one field and by a field list, moved, and the
//! two reads a login makes, active gestures and asset permissions. There are no
//! service rules and no HTTP here; those are P1.5d and P1.5e. PostgreSQL is
//! P1.5c.
//!
//! `cargo xtask inventory cross sqlite` and `cargo xtask inventory cross
//! mysql` have the pinned plugin and this store read each other's rows —
//! `tests.rs` on one database file and `mysql_tests.rs` on the shared MySQL
//! server.

pub mod model;
pub mod store;

#[cfg(test)]
mod mysql_tests;
#[cfg(test)]
mod tests;

pub use model::{Folder, Item};
pub use store::{InventoryStore, StoreError};
