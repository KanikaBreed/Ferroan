// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: GPL-3.0-or-later

//! Inventory stores over the `XInventoryStore` tables.
//!
//! `store.rs` is the SQLite `IXInventoryData`: folders and items read by a
//! field list, stored, deleted by one field and by a field list, moved, and the
//! two reads a login makes, active gestures and asset permissions. There are no
//! service rules and no HTTP here; those are P1.5d and P1.5e. MySQL and
//! PostgreSQL are P1.5b and P1.5c.
//!
//! `cargo xtask inventory cross sqlite` has the pinned plugin and this store
//! read each other's rows on one database file.

pub mod model;
pub mod store;

#[cfg(test)]
mod tests;

pub use model::{Folder, Item};
pub use store::{InventoryStore, StoreError};
