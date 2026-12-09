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
//   Source/OpenSim.Framework/MuteData.cs
//   Source/OpenSim.Framework/Crc32.cs
//   Source/OpenSim.Data/IMuteListData.cs
//   Source/OpenSim.Services.Interfaces/IMuteLIstService.cs
//   Source/OpenSim.Services.MuteListService/MuteListService.cs
//   Source/OpenSim.Server.Handlers/MuteList/MuteListServerConnector.cs
//   Source/OpenSim.Server.Handlers/MuteList/MuteListServerPostHandler.cs
//   Source/OpenSim.Data.SQLite/SQLiteMuteListData.cs
//   Source/OpenSim.Data.SQLite/SQLiteGenericTableHandler.cs
//   Source/OpenSim.Data.MySQL/MySQLMuteListData.cs
//   Source/OpenSim.Data.MySQL/MySQLGenericTableHandler.cs
//   Source/OpenSim.Data.PGSQL/PGSQLMuteListData.cs
//   Source/OpenSim.Data.PGSQL/PGSQLGenericTableHandler.cs
//   Source/OpenSim.Data.PGSQL/PGSQLManager.cs
//   OpenSim-NGC/OpenSim-Tranquillity @ 7dbaf74dd6d4c520d31875b7e37a31fade29323a
// Ferroan changes: Copyright (c) 2026 Ferroan contributors,
// SPDX-License-Identifier: GPL-3.0-or-later

//! The mute-list service, its three stores and `POST /mutelist`.
//!
//! `MuteListServiceConnector` (`Source/OpenSim.Server.Handlers/MuteList/`)
//! loads the plugin named by `[MuteListService] LocalServiceModule` and mounts
//! `MuteListServerPostHandler` on that route with `ServiceAuth.Create`'s
//! authenticators. The service is `MuteListService`, the stores are the pin's
//! three `IMuteListData` plugins over the `MuteList` table.
//!
//! The plugins take no realm, so there is no `Realm` key for this service and
//! the table is always `MuteList`. SQLite is migration version 1, MySQL version
//! 1 and PostgreSQL version 2. This crate does not run those migrations; a
//! database must already be a Tranquillity `MuteListStore`.
//!
//! TB34 is fixed at this pin: PostgreSQL renames `MuteId` to `MuteID` and keys
//! the table on the mute, not the agent, as MySQL does. SQLite's version 1 still
//! keys on `AgentID` alone, so one agent keeps one mute there, and that
//! difference is ported as it is.

mod http;
mod model;
mod open;
mod service;
mod store;

pub use http::MuteListHttp;
pub use model::{MuteData, MuteRow, MuteRowError, UuidField};
pub use open::MuteListError;
pub use service::{MuteListService, ServiceError};
pub use store::{MuteListStore, StoreError};
