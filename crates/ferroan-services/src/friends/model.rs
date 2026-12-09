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
//   Source/OpenSim.Data/IFriendsData.cs (FriendsData)
//   Source/OpenSim.Services.Interfaces/IFriendsService.cs (FriendInfo)
//   OpenSim-NGC/OpenSim-Tranquillity @ 7dbaf74dd6d4c520d31875b7e37a31fade29323a
// Ferroan changes: Copyright (c) 2026 Ferroan contributors,
// SPDX-License-Identifier: GPL-3.0-or-later

//! The `Friends` row, the reply object and the realm the pin defaults to.

use std::collections::BTreeMap;

use ferroan_http::{Field, FieldMap};
use uuid::Uuid;

use crate::dotnet::{ConvertError, convert_i32};

/// `[FriendsService] Realm`, the default `FriendsServiceBase` passes to the
/// plugin. The pin's table is `Friends`.
pub const DEFAULT_REALM: &str = "Friends";

/// One row of the `Friends` table as the three plugins return it.
///
/// `FriendsData` carries `PrincipalID` and `Friend` as fields and every other
/// column the query returned in its `Data` dictionary, as the text
/// `IDataReader.ToString` gives. For the pin's join that dictionary is `Flags`,
/// `Offered` and `TheirFlags`. PostgreSQL's `char(16)` keeps its trailing
/// spaces there, and SQLite's `CASE` yields an integer `-1` where the others
/// yield text; [`FriendRow::text`] is the same text either way.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FriendRow {
    pub principal_id: String,
    pub friend: String,
    pub data: BTreeMap<String, String>,
}

impl FriendRow {
    /// `Convert.ToInt32(d.Data["Flags"])`, the principal's own rights.
    pub fn my_flags(&self) -> Result<i32, FriendRowError> {
        self.integer("Flags")
    }

    /// `Convert.ToInt32(d.Data["TheirFlags"])`, the rights the other side
    /// granted. The join answers `-1` when there is no reverse row.
    pub fn their_flags(&self) -> Result<i32, FriendRowError> {
        self.integer("TheirFlags")
    }

    fn integer(&self, column: &str) -> Result<i32, FriendRowError> {
        let text = self
            .data
            .get(column)
            .ok_or(FriendRowError::Missing(column.to_string()))?;
        convert_i32(text).map_err(|error| match error {
            ConvertError::Format => FriendRowError::NotANumber(column.to_string()),
            ConvertError::Overflow => FriendRowError::OutOfRange(column.to_string()),
        })
    }
}

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum FriendRowError {
    #[error("the friends read returned no {0} column")]
    Missing(String),
    #[error("the friends {0} column is not a number")]
    NotANumber(String),
    #[error("the friends {0} column does not fit an int")]
    OutOfRange(String),
}

/// `FriendInfo`, the object `PackageFriends` writes into the reply.
///
/// `ToKeyValuePairs` gives the four keys in this order, each as text: the
/// principal as a canonical uuid, the friend as stored, and the two flag
/// words as decimals.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FriendInfo {
    pub principal_id: Uuid,
    pub friend: String,
    pub my_flags: i32,
    pub their_flags: i32,
}

impl FriendInfo {
    pub fn to_key_value_pairs(&self) -> FieldMap {
        let mut out = FieldMap::new();
        out.insert(
            "PrincipalID".to_string(),
            Field::Str(self.principal_id.to_string()),
        );
        out.insert("Friend".to_string(), Field::Str(self.friend.clone()));
        out.insert("MyFlags".to_string(), Field::Str(self.my_flags.to_string()));
        out.insert(
            "TheirFlags".to_string(),
            Field::Str(self.their_flags.to_string()),
        );
        out
    }
}
