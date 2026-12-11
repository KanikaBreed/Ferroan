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
//   Source/OpenSim.Data/IXInventoryData.cs
//   OpenSim-NGC/OpenSim-Tranquillity @ 7dbaf74dd6d4c520d31875b7e37a31fade29323a
// Ferroan changes: Copyright (c) 2026 Ferroan contributors,
// SPDX-License-Identifier: MIT

//! The two rows `IXInventoryData` carries, and the columns of the
//! `XInventoryStore` tables that hold them.
//!
//! The field order of `XInventoryFolder` and `XInventoryItem` is the order the
//! pinned reflection walks, and it is not the order the tables declare their
//! columns: `avatarID` precedes `parentFolderID` in the class
//! (`IXInventoryData.cs` 65-67) and follows it in the table. Both stores name
//! their columns, so neither order is observable.
//! `XInventoryItem.experienceID` is the column `XInventoryStore` version 3 adds.

use uuid::Uuid;

/// `inventoryfolders` columns, in the table's order.
pub const FOLDER_COLUMNS: &[&str] = &[
    "folderName",
    "type",
    "version",
    "folderID",
    "agentID",
    "parentFolderID",
];

/// `inventoryitems` columns, in the table's order. The last is the one
/// `XInventoryStore` version 3 adds.
pub const ITEM_COLUMNS: &[&str] = &[
    "assetID",
    "assetType",
    "inventoryName",
    "inventoryDescription",
    "inventoryNextPermissions",
    "inventoryCurrentPermissions",
    "invType",
    "creatorID",
    "inventoryBasePermissions",
    "inventoryEveryOnePermissions",
    "salePrice",
    "saleType",
    "creationDate",
    "groupID",
    "groupOwned",
    "flags",
    "inventoryID",
    "parentFolderID",
    "avatarID",
    "inventoryGroupPermissions",
    "experienceID",
];

/// One `inventoryfolders` row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Folder {
    /// The `folderName` column. The SQLite store cuts it to 64 UTF-16 code
    /// units with `Substring`, which can leave a lone high surrogate.
    pub folder_name: String,
    /// The `type` column: the inventory folder type, 8 for a plain folder.
    pub kind: i32,
    /// The `version` column. Every store of a child folder, and every move
    /// into or out of this one, adds one to it.
    pub version: i32,
    /// The `folderID` column, the primary key.
    pub folder_id: Uuid,
    /// The `agentID` column, the principal that owns the folder.
    pub agent_id: Uuid,
    /// The `parentFolderID` column.
    pub parent_folder_id: Uuid,
}

/// One `inventoryitems` row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Item {
    /// The `assetID` column.
    pub asset_id: Uuid,
    /// The `assetType` column. A gesture is 21.
    pub asset_type: i32,
    /// The `inventoryName` column. The SQLite store cuts it to 64 UTF-16 code
    /// units with `Util.TruncateUtf16`, which leaves out a character that does
    /// not fit.
    pub inventory_name: String,
    /// The `inventoryDescription` column, cut to 128 UTF-16 code units the
    /// same way.
    pub inventory_description: String,
    /// The `inventoryNextPermissions` column.
    pub inventory_next_permissions: i32,
    /// The `inventoryCurrentPermissions` column. `GetAssetPermissions` ORs this
    /// over the principal's rows for one asset.
    pub inventory_current_permissions: i32,
    /// The `invType` column.
    pub inv_type: i32,
    /// The `creatorID` column. The pin does not cut it.
    pub creator_id: String,
    /// The `inventoryBasePermissions` column.
    pub inventory_base_permissions: i32,
    /// The `inventoryEveryOnePermissions` column.
    pub inventory_everyone_permissions: i32,
    /// The `salePrice` column, default 99.
    pub sale_price: i32,
    /// The `saleType` column, default 0.
    pub sale_type: i32,
    /// The `creationDate` column, default 2000.
    pub creation_date: i32,
    /// The `groupID` column.
    pub group_id: Uuid,
    /// The `groupOwned` column.
    pub group_owned: i32,
    /// The `flags` column. An active gesture is 1.
    pub flags: i32,
    /// The `inventoryID` column, the primary key.
    pub inventory_id: Uuid,
    /// The `parentFolderID` column.
    pub parent_folder_id: Uuid,
    /// The `avatarID` column, the principal that owns the item.
    pub avatar_id: Uuid,
    /// The `inventoryGroupPermissions` column.
    pub inventory_group_permissions: i32,
    /// The `experienceID` column, added by `XInventoryStore` version 3.
    pub experience_id: Uuid,
}
