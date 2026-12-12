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

//! The profiles store: `IProfilesData` on SQLite and MySQL, over the six
//! `UserProfiles` tables.
//!
//! This is P1.11a and P1.11b. The JSON-RPC wire layer is P1.11d, the service
//! and its eighteen handlers are P1.11e, and the PostgreSQL store is P1.11c.
//! The evidence for the SQLite part is
//! [docs/found/Q34a.md](../../../../docs/found/Q34a.md) and
//! `cargo xtask profiles cross sqlite`; the MySQL part is
//! [docs/found/Q34b.md](../../../../docs/found/Q34b.md) and
//! `cargo xtask profiles cross mysql`.

mod convert;
mod model;
mod store;
mod store_mysql;

pub use convert::{Cast, Convert};
pub use model::{
    ClassifiedRecord, PickRecord, UserAppData, UserClassifiedAdd, UserPreferences,
    UserProfileNotes, UserProfilePick, UserProfileProperties,
};
pub use store::{MAX_LIST_BYTES, MAX_LIST_ROWS, ProfilesStore, StoreError};

#[cfg(test)]
mod mysql_tests;
#[cfg(test)]
mod tests;
