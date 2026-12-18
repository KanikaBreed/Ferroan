// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT

//! Grid services. This crate holds the asset service, the user-account
//! service (including user aliases), authentication, the grid-user service,
//! the friends and mute-list services, the Null, MySQL and PostgreSQL Presence
//! stores, the agent preferences service, the raw avatar service, the offline
//! IM service, the viewer
//! bake read, the Groups V2 store on SQLite, the Null, MySQL and PostgreSQL
//! regions stores, the grid service, the SQLite profiles store, and the
//! inventory service reads and their `POST /xinventory` forms on SQLite.
//!
//! `ferroan-robust` serves a service when its ini section is present.
//! The inventory service writes and the other Robust services are later work;
//! the SQLite inventory stores are in. Asset HTTP bodies
//! are compared with `fixtures/asset`. Account HTTP is compared with
//! `cargo xtask live compare accounts`. Authentication HTTP is compared with
//! `cargo xtask live compare auth`. Friends and mute-list HTTP are compared
//! with `fixtures/friends` and `fixtures/mutelist`. Inventory service reads
//! are compared with `fixtures/inventory`.

#![cfg_attr(test, allow(clippy::unwrap_used, clippy::expect_used, clippy::panic))]

pub mod account;
pub mod agentprefs;
pub mod alias;
pub mod appearance;
pub mod asset;
pub mod auth;
pub mod avatar;
pub mod bakes;
mod connector;
pub mod estate;
pub mod experience;
pub mod friends;
pub mod grid;
pub mod griduser;
pub mod groups;
pub mod inventory;
pub mod library;
pub mod login;
pub mod mutelist;
pub mod offlineim;
pub mod presence;
pub mod profiles;
pub mod regions;
mod request_query;

mod dotnet;

#[cfg(test)]
mod shard_header;

pub use account::AccountHttp;
pub use agentprefs::AgentPreferencesHttp;
pub use alias::AliasHttp;
pub use appearance::{AppearanceHttp, AppearanceRoute};
pub use auth::{AuthError, AuthHttp, authorization_router, open_authorization};
pub use avatar::AvatarHttp;
pub use dotnet::parse_i32;
pub use dotnet::parse_u64;
pub use estate::EstateHttp;
pub use experience::ExperienceHttp;
pub use friends::FriendsHttp;
pub use grid::GridHttp;
pub use griduser::GridUserHttp;
pub use groups::{GroupData, GroupsHttp, GroupsStore, GroupsStoreBackend, MysqlGroupsStore};
pub use inventory::{InventoryError, InventoryHttp};
pub use login::{LoginError, LoginHttp, LoginSetup};
pub use mutelist::MuteListHttp;
pub use offlineim::{OfflineImError, OfflineImHttp};
pub use presence::PresenceHttp;
pub use profiles::{ProfilesError, ProfilesHttp};

pub use asset::{
    Asset, AssetClock, AssetError, AssetHttp, AssetMetadata, AssetOptions, AssetStore, DeleteMode,
    StoreError, content_type, decode_asset, decode_metadata_type, decode_strings, encode_asset,
    encode_bool, encode_bools, encode_metadata, encode_string, encode_strings, listen_address,
    network_port,
};

/// A single table identifier accepted by the grid service stores.
pub(crate) fn sql_ident(name: &str) -> bool {
    let mut bytes = name.bytes();
    name.len() <= 64
        && bytes
            .next()
            .is_some_and(|c| c.is_ascii_alphabetic() || c == b'_')
        && bytes.all(|c| c.is_ascii_alphanumeric() || c == b'_')
}
