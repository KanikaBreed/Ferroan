// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT

//! A region registered with C# Robust; login remains a grid service.

#![cfg_attr(test, allow(clippy::unwrap_used, clippy::expect_used, clippy::panic))]

pub mod alias;
pub mod avatar;
pub mod caps_policy;
pub mod child_drive;
pub mod children;
pub mod config;
pub mod control_plane;
pub mod email;
pub mod fetch_caps;
pub mod grid;
pub mod groups;
pub mod instant_message;
pub mod inventory;
pub mod land_properties;
pub mod library;
pub mod lsl_http;
pub mod names;
pub mod objects;
mod ordinal_case;
pub mod owners;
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
