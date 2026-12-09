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
//   Source/OpenSim.Server.Handlers/Estate/EstateDataRobustConnector.cs
//   Source/OpenSim.Services.EstateService/EstateDataService.cs
//   Source/OpenSim.Framework/EstateSettings.cs
//   Source/OpenSim.Data.SQLite/SQLiteEstateData.cs
//   Source/OpenSim.Data.MySQL/MySQLEstateData.cs
//   Source/OpenSim.Data.PGSQL/PGSQLEstateData.cs
//   OpenSim-NGC/OpenSim-Tranquillity @ 7dbaf74dd6d4c520d31875b7e37a31fade29323a
// Ferroan changes: Copyright (c) 2026 Ferroan contributors,
// SPDX-License-Identifier: GPL-3.0-or-later

//! The Robust estate service: `GET` and `POST /estates` over the SQLite,
//! MySQL and PostgreSQL `EstateStore` (SQLite version 13, MySQL version 38,
//! PostgreSQL version 16 at the pin). This crate does not run those
//! migrations.
//!
//! The region-side estate writer in `ferroan-scene` reads and writes the same
//! tables for one region; this module is the grid-wide service a region
//! reaches through `EstateDataRemoteConnector`. The shipped `GridServer` ini
//! leaves `EstateDataRobustConnector` commented out.

mod http;
pub(crate) mod model;
mod open;
mod service;
mod store;

pub use http::EstateHttp;
pub use model::{EstateBan, EstateSettings, FormError, MAX_ESTATE_BANS};
pub use open::{CONNECTOR, EstateError, SECTION};
pub use service::EstateDataService;
pub use store::{EstateStore, StoreError};
