// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT

//! A region registered with C# Robust; login remains a grid service.

#![cfg_attr(test, allow(clippy::unwrap_used, clippy::expect_used, clippy::panic))]

pub mod alias;
pub mod appearance_save;
pub mod avatar;
pub mod buy_drive;
pub mod caps_policy;
pub mod child_drive;
pub mod children;
pub mod config;
pub mod email;
pub mod fetch_caps;
pub mod grid;
pub mod groups;
pub mod instant_message;
pub mod inventory;
pub mod land_properties;
// Q28f moved the library loader to `ferroan-services`, unchanged, so
// `ferroan-robust` can load the same in-process tree the way Robust's login
// loads `[LoginService] LibraryService`. The region re-exports it; the fetch
// caps keep reading `crate::library`.
pub use ferroan_services::library;
pub mod lsl_http;
pub mod names;
pub mod object_cross;
pub mod object_media;
pub mod objects;
mod ordinal_case;
pub mod owners;
pub mod parcel_id;
pub mod region_info_write;
pub mod region_scripts;
pub mod remote_asset;
pub mod rez_drive;
pub mod script_http;
pub mod settings;
pub mod simulation;
pub mod simulation_client;
pub mod source_hop;
pub mod staff;
pub mod status;
pub mod take_drive;
pub mod viewer_bakes;
pub mod xmlrpc;
