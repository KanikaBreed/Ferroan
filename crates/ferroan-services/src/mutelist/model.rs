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
//   Source/OpenSim.Data/IMuteListData.cs
//   Source/OpenSim.Data/DBGuids.cs
//   Source/OpenSim.Data.SQLite/SQLiteGenericTableHandler.cs
//   Source/OpenSim.Data.MySQL/MySQLGenericTableHandler.cs
//   Source/OpenSim.Data.PGSQL/PGSQLGenericTableHandler.cs
//   Source/OpenSim.Services.Interfaces/IMuteLIstService.cs
//   OpenSim-NGC/OpenSim-Tranquillity @ 7dbaf74dd6d4c520d31875b7e37a31fade29323a
// Ferroan changes: Copyright (c) 2026 Ferroan contributors,
// SPDX-License-Identifier: GPL-3.0-or-later

//! The `MuteList` row, the object the service stores, and the table the pin's
//! three plugins use.
//!
//! The plugins take no realm: `SQLiteMuteListData`, `MySqlMuteListData` and
//! `PGSQLMuteListData` each pass `"MuteList"` and the store name
//! `"MuteListStore"` to their generic handler, and `MuteListService` loads the
//! plugin with the connection string alone. So unlike the friends table there
//! is no `Realm` key for this one.

use std::collections::BTreeMap;

use uuid::Uuid;

use crate::dotnet::{ConvertError, convert_i32, parse_uuid};

/// The table every one of the three plugins reads and writes.
pub const TABLE: &str = "MuteList";

/// The migration store name, which is what `ferroan-db` checks.
pub const STORE: &str = "MuteListStore";

/// `MuteData`: one mute, as the service stores it and the handler builds it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MuteData {
    pub agent_id: Uuid,
    pub mute_id: Uuid,
    pub mute_name: String,
    pub mute_type: i32,
    pub mute_flags: i32,
    pub stamp: i32,
}

/// How a plugin's row converter fills a `MuteData` UUID field from a column.
///
/// SQLite and PostgreSQL seed `UUID.Zero` and parse into it, so a column that
/// does not parse reads as the zero uuid. MySQL sets the field from
/// `DBGuid.FromDB`, which returns the `out` of `UUID.TryParse` without
/// initialising it, so a column that does not parse leaves the field null and
/// the service throws on it. The fixture shows both: a row whose `MuteID` is
/// not a uuid answers the zero uuid on SQLite and PostgreSQL and Failure on
/// MySQL.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UuidField {
    /// `UUID uuid = UUID.Zero; UUID.TryParse(text, out uuid);`
    Zero,
    /// `DBGuid.FromDB(reader[name])`, which is null for text that does not parse.
    Null,
}

/// One row as a plugin returns it: every column as the text
/// `IDataReader.ToString` gives, before the conversions `DoQuery` applies.
///
/// The three integers go through `Convert.ToInt32`, which throws on text that
/// is not a number; that error reaches the handler, which answers Failure. The
/// two uuid columns go through [`UuidField`], and only `MuteID` is read: the
/// query selects the rows by `AgentID`, so C# never reads that field back.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MuteRow {
    pub data: BTreeMap<String, String>,
    uuid: UuidField,
}

impl MuteRow {
    pub fn new(data: BTreeMap<String, String>, uuid: UuidField) -> Self {
        Self { data, uuid }
    }

    /// `MuteData.MuteID`, which `MuteListRequest` writes into every line of the
    /// answer.
    pub fn mute_id(&self) -> Result<Uuid, MuteRowError> {
        let text = self.text("MuteID").unwrap_or_default();
        match parse_uuid(&text) {
            Some(id) => Ok(id),
            None if self.uuid == UuidField::Zero => Ok(Uuid::nil()),
            None => Err(MuteRowError::NotAUuid("MuteID".to_string())),
        }
    }

    pub fn mute_name(&self) -> String {
        self.text("MuteName").unwrap_or_default()
    }

    pub fn mute_type(&self) -> Result<i32, MuteRowError> {
        self.integer("MuteType")
    }

    pub fn mute_flags(&self) -> Result<i32, MuteRowError> {
        self.integer("MuteFlags")
    }

    pub fn stamp(&self) -> Result<i32, MuteRowError> {
        self.integer("Stamp")
    }

    pub fn text(&self, column: &str) -> Option<String> {
        self.data.get(column).cloned()
    }

    fn integer(&self, column: &str) -> Result<i32, MuteRowError> {
        let text = self
            .data
            .get(column)
            .ok_or_else(|| MuteRowError::Missing(column.to_string()))?;
        convert_i32(text).map_err(|error| match error {
            ConvertError::Format => MuteRowError::NotANumber(column.to_string()),
            ConvertError::Overflow => MuteRowError::OutOfRange(column.to_string()),
        })
    }
}

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum MuteRowError {
    #[error("the mute-list read returned no {0} column")]
    Missing(String),
    #[error("the mute-list {0} column is not a number")]
    NotANumber(String),
    #[error("the mute-list {0} column does not fit an int")]
    OutOfRange(String),
    #[error(
        "the mute-list {0} column is not a uuid, and MySQL's row converter leaves the field null"
    )]
    NotAUuid(String),
}
