// Copyright (c) Contributors, http://opensimulator.org/
// See CONTRIBUTORS.TXT for a full list of copyright holders.
//
// Redistribution and use in source and binary forms, with or without
// modification, are permitted provided that the following conditions are met:
//     * Redistributions of source code must retain the above copyright
//       notice, this list of conditions and the following disclaimer.
//     * Redistributions in binary form must reproduce the above copyright
//       notice, this list of conditions and the following disclaimer in the
//       documentation and/or other materials provided with the distribution.
//     * Neither the name of the OpenSimulator Project nor the
//       names of its contributors may be used to endorse or promote products
//       derived from this software without specific prior written permission.
//
// THIS SOFTWARE IS PROVIDED BY THE DEVELOPERS ``AS IS'' AND ANY
// EXPRESS OR IMPLIED WARRANTIES, INCLUDING, BUT NOT LIMITED TO, THE IMPLIED
// WARRANTIES OF MERCHANTABILITY AND FITNESS FOR A PARTICULAR PURPOSE ARE
// DISCLAIMED. IN NO EVENT SHALL THE CONTRIBUTORS BE LIABLE FOR ANY
// DIRECT, INDIRECT, INCIDENTAL, SPECIAL, EXEMPLARY, OR CONSEQUENTIAL DAMAGES
// (INCLUDING, BUT NOT LIMITED TO, PROCUREMENT OF SUBSTITUTE GOODS OR SERVICES;
// LOSS OF USE, DATA, OR PROFITS; OR BUSINESS INTERRUPTION) HOWEVER CAUSED AND
// ON ANY THEORY OF LIABILITY, WHETHER IN CONTRACT, STRICT LIABILITY, OR TORT
// (INCLUDING NEGLIGENCE OR OTHERWISE) ARISING IN ANY WAY OUT OF THE USE OF THIS
// SOFTWARE, EVEN IF ADVISED OF THE POSSIBILITY OF SUCH DAMAGE.
//
// Ported to Rust for Ferroan from
//   Source/OpenSim.Data/IProfilesData.cs
//   Source/OpenSim.Data.SQLite/SQLiteUserProfilesData.cs
//   Source/OpenSim.Framework/UserProfiles.cs
//   OpenSim-NGC/OpenSim-Tranquillity @ 7dbaf74dd6d4c520d31875b7e37a31fade29323a
// Ferroan changes: Copyright (c) 2026 Ferroan contributors,
// SPDX-License-Identifier: MIT

//! The profiles store: `IProfilesData` on SQLite, MySQL and PostgreSQL, over
//! the six `UserProfiles` tables; the JSON-RPC wire layer the service runs on;
//! and the service, its eighteen handlers and the connector that assembles
//! them.
//!
//! This is P1.11a, P1.11b, P1.11c, P1.11d and P1.11e. The evidence for the
//! SQLite part is
//! [docs/found/Q34a.md](../../../../docs/found/Q34a.md) and
//! `cargo xtask profiles cross sqlite`; the MySQL part is
//! [docs/found/Q34b.md](../../../../docs/found/Q34b.md) and
//! `cargo xtask profiles cross mysql`; the PostgreSQL part is
//! [docs/found/Q34c.md](../../../../docs/found/Q34c.md) and
//! `cargo xtask profiles cross postgres`; the wire layer is
//! [docs/found/Q34d.md](../../../../docs/found/Q34d.md); the service, its
//! handlers and the 61-step replay are [docs/found/Q34e.md](../../../../docs/found/Q34e.md).

mod convert;
mod handlers;
mod http;
mod model;
mod service;
mod store;
mod store_mysql;
mod store_pgsql;
pub mod wire;

pub use convert::{Cast, Convert};
pub use handlers::JsonRpcProfileHandlers;
pub use http::{ProfilesError, ProfilesHttp};
pub use model::{
    ClassifiedRecord, PickRecord, UserAppData, UserClassifiedAdd, UserPreferences,
    UserProfileNotes, UserProfilePick, UserProfileProperties,
};
pub use service::{ACCOUNT_SETTINGS_ERROR, ProfilesService};
pub use store::{MAX_LIST_BYTES, MAX_LIST_ROWS, ProfilesStore, StoreError};
pub use wire::{
    ERROR_INTERNAL, ERROR_INVALID_REQUEST, ERROR_METHOD_NOT_FOUND, ERROR_PARSE_ERROR, Osd,
    OsdMembers, WireReply, deserialize_members, handle_post_root, handler_error,
    refuse_oversize_body,
};

#[cfg(test)]
mod mysql_tests;
#[cfg(test)]
mod pgsql_tests;
#[cfg(test)]
mod tests;
