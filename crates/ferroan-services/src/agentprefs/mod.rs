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
//   Source/OpenSim.Data/IAgentPreferencesData.cs
//   Source/OpenSim.Services.Interfaces/IAgentPreferencesService.cs
//   Source/OpenSim.Services.UserAccountService/AgentPreferencesService.cs
//   Source/OpenSim.Services.UserAccountService/AgentPreferencesServiceBase.cs
//   Source/OpenSim.Server.Handlers/AgentPreferences/AgentPreferencesServerPostHandler.cs
//   Source/OpenSim.Server.Handlers/AgentPreferences/AgentPreferencesServiceConnector.cs
//   Source/OpenSim.Data.SQLite/SQLiteAgentPreferencesData.cs
//   Source/OpenSim.Data.MySQL/MySQLAgentPreferencesData.cs
//   Source/OpenSim.Data.PGSQL/PGSQLAgentPreferencesData.cs
//   OpenSim-NGC/OpenSim-Tranquillity @ 41f18f983bb2bfc82e033fed410d361ba57d5aa4
// Ferroan changes: Copyright (c) 2026 Ferroan contributors,
// SPDX-License-Identifier: GPL-3.0-or-later

//! Agent preferences stores and `POST /agentprefs`.
//!
//! The three plugins are generic table handlers over `AgentPrefs`. SQLite is
//! migration version 2, MySQL version 1 and PostgreSQL version 1. This crate
//! does not run those migrations.

mod http;
pub(crate) mod model;
mod open;
mod service;
mod store;

pub use http::AgentPreferencesHttp;
pub use model::{AgentPrefs, DEFAULT_REALM};
pub use open::AgentPrefsError;
pub use service::AgentPreferencesService;
pub use store::{AgentPrefsStore, StoreError};

#[cfg(test)]
mod tests;
