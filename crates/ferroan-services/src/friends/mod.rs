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
//   Source/OpenSim.Data/IFriendsData.cs
//   Source/OpenSim.Data/SqlLike.cs
//   Source/OpenSim.Services.Interfaces/IFriendsService.cs
//   Source/OpenSim.Services.Friends/FriendsService.cs
//   Source/OpenSim.Services.Friends/FriendsServiceBase.cs
//   Source/OpenSim.Server.Handlers/Friends/FriendServerConnector.cs
//   Source/OpenSim.Server.Handlers/Friends/FriendsServerPostHandler.cs
//   Source/OpenSim.Data.SQLite/SQLiteFriendsData.cs
//   Source/OpenSim.Data.SQLite/SQLiteGenericTableHandler.cs
//   Source/OpenSim.Data.MySQL/MySQLFriendsData.cs
//   Source/OpenSim.Data.MySQL/MySQLGenericTableHandler.cs
//   Source/OpenSim.Data.PGSQL/PGSQLFriendsData.cs
//   Source/OpenSim.Data.PGSQL/PGSQLGenericTableHandler.cs
//   Source/OpenSim.Data.PGSQL/PGSQLManager.cs
//   OpenSim-NGC/OpenSim-Tranquillity @ 7dbaf74dd6d4c520d31875b7e37a31fade29323a
// Ferroan changes: Copyright (c) 2026 Ferroan contributors,
// SPDX-License-Identifier: GPL-3.0-or-later

//! The friends service, its three stores and `POST /friends`.
//!
//! `FriendsServiceConnector` (`Source/OpenSim.Server.Handlers/Friends/`) loads
//! the plugin named by `[FriendsService] LocalServiceModule` and mounts
//! `FriendsServerPostHandler` on that route with `ServiceAuth.Create`'s
//! authenticators. The service is `FriendsService`, the stores are the pin's
//! three `IFriendsData` plugins over the `Friends` table.
//!
//! The three plugins are generic table handlers. SQLite is migration version 2,
//! MySQL version 4 and PostgreSQL version 3. This crate does not run those
//! migrations; a database must already be a Tranquillity `FriendsStore`.
//!
//! TB46, TB47 and TB48 are fixed at this pin, so the fixed behavior is what is
//! ported: the text lookup reads the row's principal before its flags, MySQL
//! escapes the prefix it matches, and PostgreSQL's `Guid` overload converts
//! instead of calling itself. The three backends still disagree about the text
//! lookup and about a case-differing principal, and that disagreement is ported
//! as it is.

mod http;
mod model;
mod open;
mod service;
mod store;

pub use http::{FAILURE_XML, FriendsHttp, SUCCESS_XML};
pub use model::{DEFAULT_REALM, FriendInfo, FriendRow, FriendRowError};
pub use open::FriendsError;
pub use service::{FriendsService, ServiceError};
pub use store::{FriendsStore, StoreError};
