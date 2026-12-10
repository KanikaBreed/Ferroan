// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT

//! Inventory stores over the `XInventoryStore` tables.
//!
//! `store.rs` is the SQLite `IXInventoryData`: folders and items read by a
//! field list, stored, deleted by one field and by a field list, moved, and the
//! two reads a login makes, active gestures and asset permissions.
//! `service.rs` is the read half of `XInventoryService` over that store, and
//! `http.rs` is the `POST /xinventory` connector that encodes its reads; the
//! service writes and their forms are P1.5e. MySQL and PostgreSQL are P1.5b
//! and P1.5c.
//!
//! `cargo xtask inventory cross sqlite` has the pinned plugin and this store
//! read each other's rows on one database file, and
//! `cargo xtask inventory service-verify` compares the connector's replies
//! with the pinned handler's over SQLite.

pub mod http;
pub mod model;
pub mod open;
pub mod service;
pub mod store;

#[cfg(test)]
mod tests;

pub use http::{FAILURE_XML, InventoryHttp, MAX_MULTI_IDS, MAX_REPLY_ROWS};
pub use model::{Folder, Item};
pub use open::InventoryError;
pub use service::{CollectionView, FolderView, InventoryService, ItemView};
pub use store::{InventoryStore, StoreError};
