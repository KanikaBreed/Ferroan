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
//   Source/OpenSim.Data/IGroupsData.cs
//   Source/OpenSim.Data.SQLite/SQLiteGroupsData.cs
//   OpenSim-NGC/OpenSim-Tranquillity @ 7dbaf74dd6d4c520d31875b7e37a31fade29323a
// Ferroan changes: Copyright (c) 2026 Ferroan contributors,
// SPDX-License-Identifier: MIT

//! The Groups V2 store on SQLite: the port of `SQLiteGroupsData`, the
//! `IGroupsData` plugin a SQLite standalone runs with the local connector.
//! No service rules and no HTTP live here yet; the store, the pinned oracle
//! and the two-way cross-read are this row (P1.10a, Q33a).
//!
//! `mysql` is the port of `MySQLGroupsData` over `os_groups_Store` version 5
//! (P1.10b, Q33b); PostgreSQL is P1.10c and is not here yet. Each store is
//! its own type over the same `model` rows, because the plugins read the same
//! eight tables with different statements and different readers;
//! `docs/found/Q33b.md` records where the two differ.

mod model;
mod mysql;
#[cfg(test)]
mod mysql_tests;
mod store;
#[cfg(test)]
mod tests;

pub use model::{
    BATCH_SIZE, BanData, DEFAULT_REALM, GroupData, InvitationData, MembershipData, NoticeData,
    OLD_ROWS_SECONDS, PrincipalData, RoleData, RoleMembershipData, TABLES, Table, escape_like,
    omv_uuid, search_pattern,
};
pub use mysql::{LIKE_ESCAPE, MysqlGroupsStore, prefix_pattern};
pub use store::{GroupsStore, StoreError};
