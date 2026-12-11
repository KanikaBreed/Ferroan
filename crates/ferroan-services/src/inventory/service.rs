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
//   Source/OpenSim.Services.InventoryService/XInventoryService.cs
//     (GetInventorySkeleton 349, GetRootFolder 369, GetFolderForType 393,
//      GetSystemFolderForType 411, GetFolderContent 435 (the read
//      GetMultipleFoldersContent 480 loops, which http.rs does with the
//      reply-rows bound interleaved), GetFolderItems 490, GetItem 755,
//      GetMultipleItems 765, GetFolder 775, GetActiveGestures 787,
//      GetAssetPermissions 802, ConvertToOpenSim 816 and 842; the writes:
//      CreateUserInventory 121 with its lock stripes 127-144,
//      CreateUserInventoryLocked 146, EnsureSystemFolder 234,
//      WarnOnDuplicateSystemFolders 278, CreateFolder 308,
//      GetSystemFolders 325, AddFolder 508, UpdateFolder 549, MoveFolder
//      586, DeleteFolders 593 and 598, PurgeFolder 619 and 624, AddItem
//      646, UpdateItem 657, MoveItems 712, DeleteItems 724,
//      ConvertFromOpenSim 829 and 870, ParentIsTrashOrLost 925)
//   Source/OpenSim.Framework/InventoryItemBase.cs (CreatorIdentification,
//     Description)
//   Source/OpenSim.Framework/InventoryNodeBase.cs (Name)
//   Source/OpenSim.Framework/InventoryFolderBase.cs (ROOT_FOLDER_NAME)
//   Source/OpenSim.Framework/InventoryCollection.cs
//   OpenSim-NGC/OpenSim-Tranquillity @ 7dbaf74dd6d4c520d31875b7e37a31fade29323a
// Ferroan changes: Copyright (c) 2026 Ferroan contributors,
// SPDX-License-Identifier: MIT

//! `XInventoryService`, over the Q28a SQLite store: the eleven reads the
//! connector encodes (P1.5d) and its writes and their `POST /xinventory`
//! forms (P1.5e). Every operation goes through [`InventoryStore`], whose
//! bounds the reply inherits; the conversions are the pin's
//! `ConvertToOpenSim` and `ConvertFromOpenSim` and the property setters the
//! row passes through on the way, because the connector encodes the converted
//! object and not the row:
//!
//! - `CreatorIdentification` splits the `creatorID` cell: a plain value is the
//!   whole `CreatorId`, and a value with `;` splits into `CreatorId`, the part
//!   before the first `;`, and `CreatorData`, the rest plus `;` and a name the
//!   value did not carry as `Unknown User`. An empty cell leaves both empty.
//! - `Description` is empty when the cell is empty or every character is
//!   whitespace, the rule `string.IsNullOrWhiteSpace` answers — over the whole
//!   BMP on the oracle's .NET 10 that is the same 25 code points Rust's
//!   `char::is_whitespace` takes, so the Rust test stands in for it — and the
//!   cell itself otherwise.
//! - `Name` passes through: the setter stores an empty name as null and the
//!   getter answers the empty string, which is the cell.
//! - The numeric fields take the pin's unchecked casts: `(short)` and
//!   `(ushort)` for a folder, `(uint)` and `(byte)` for an item, and
//!   `groupOwned != 0` is the item's bool.
//!
//! A read that finds nothing answers `None` or an empty list, as the pin's do;
//! the connector turns those into the documents it answers. A store error is
//! the pin's exception here: the connector's `catch` answers Failure for it.
//!
//! The write half (P1.5e) answers the pin's own answers, bugs included, and
//! the kept pin bug and the two bounds Ferroan adds are recorded:
//!
//! - `ParentIsTrashOrLost` (925–950) tests the starting folder, not the
//!   parent, for Lost And Found inside the walk, so a folder under Lost And
//!   Found is never trash-or-lost and cannot be deleted or purged through the
//!   connector's default (TB284). It is ported as written; the fixture
//!   records the pin's rows for it.
//! - The walk has no depth at the pin and loops forever on a parent cycle.
//!   Ferroan bounds it at [`MAX_PARENT_WALK`] parent reads (`inventory.parent-walk`)
//!   and answers the walk's root answer, false, past the bound.
//! - The purge's recursion has no depth or cycle guard at the pin and
//!   overflows its stack on a subfolder cycle the walk does not catch: a
//!   Trash-headed one passes the walk's Trash leg, and `DELETEFOLDERS` with
//!   `ONLYIFTRASH=false` skips the walk entirely (TB286). Ferroan bounds the
//!   descent at [`MAX_PURGE_DEPTH`] nested levels (`inventory.purge-depth`)
//!   and refuses the branch past the bound with false; the callers discard
//!   the refusal and delete the row, as the pin discards the recursion's
//!   answer, so the cycle's rows are removed and the method still answers
//!   true.
//!
//! `CreateUserInventory` runs under one of 64 lock stripes (127–144): which
//! stripe a principal lands on is not observable, so the stripe is a fixed
//! function of the principal's bytes rather than the pin's `GetHashCode`, and
//! the serialization the pin's comment describes — two overlapping calls for
//! one principal cannot both create — is the part that is.
//!
//! The writes carry the request's own object the way the pin carries
//! `InventoryFolderBase` and `InventoryItemBase`: [`FolderBase`] and
//! [`ItemBase`] hold the fields the connector's `BuildFolder` and `BuildItem`
//! set through the property setters, and `UpdateItem`'s invariant repair
//! writes them back the way the pin writes the retrieved
//! `CreatorIdentification` into the request's — a repair that can store a
//! different cell than the one found, because the plain-uuid setter branch
//! leaves `CreatorData` where the request put it.

use uuid::Uuid;

use super::model::{Folder, Item};
use super::store::{InventoryStore, StoreError};

/// `InventoryFolderBase.ROOT_FOLDER_NAME`: the root-level folder `GetRootFolder`
/// prefers, and the first root-level folder when no folder carries that name.
pub const ROOT_FOLDER_NAME: &str = "My Inventory";

/// `FolderType.Root` (8), the one type `GetSystemFolderForType` answers with the
/// root folder itself. The value is the pin's own enum
/// (UtopiaSkye.OpenMetaverse.Types 1.2.9), dumped from its assembly.
pub const FOLDER_TYPE_ROOT: i32 = 8;

/// `FolderType.None` (-1): the type a plain user folder carries, and the one
/// `AddFolder` skips its system-folder check for.
pub const FOLDER_TYPE_NONE: i32 = -1;

/// `FolderType.Trash` (14), the type `ParentIsTrashOrLost` answers true for at
/// the top of the walk and at every parent it reads.
pub const FOLDER_TYPE_TRASH: i32 = 14;

/// `FolderType.LostAndFound` (16): the type whose parent-leg is the TB284 bug
/// — tested on the starting folder inside the walk, so a Lost And Found
/// parent is never seen there.
pub const FOLDER_TYPE_LOST_AND_FOUND: i32 = 16;

/// `FolderType.Outfit` (47): the one type `WarnOnDuplicateSystemFolders` skips,
/// a resident saving any number of them, and the one type whose `UpdateFolder`
/// leg stores the request's own fields.
pub const FOLDER_TYPE_OUTFIT: i32 = 47;

/// `AssetType.Link` (24) and `AssetType.LinkFolder` (25): the two types
/// `UpdateItem` refuses when deletes are off and `DeleteItems` deletes alone
/// when they are.
pub const ASSET_TYPE_LINK: i32 = 24;
pub const ASSET_TYPE_LINK_FOLDER: i32 = 25;

/// The folder types `CreateUserInventory` ensures under the root, in the pin's
/// order (166–210): type and name of each `EnsureSystemFolder` call. The
/// Calling Cards entry is the one whose creation populates the
/// `Friends`/`All` chain, which the loop below does.
const SYSTEM_FOLDERS: &[(i32, &str)] = &[
    (20, "Animations"),
    (13, "Body Parts"),
    (2, "Calling Cards"),
    (5, "Clothing"),
    (46, "Current Outfit"),
    (23, "Favorites"),
    (21, "Gestures"),
    (3, "Landmarks"),
    (48, "My Outfits"),
    (16, "Lost And Found"),
    (7, "Notecards"),
    (6, "Objects"),
    (15, "Photo Album"),
    (10, "Scripts"),
    (1, "Sounds"),
    (0, "Textures"),
    (14, "Trash"),
    (56, "Settings"),
    (57, "Materials"),
];

/// The number of lock stripes `CreateUserInventory` runs under
/// (`XInventoryService.cs` 128), a power of two and far more than the
/// concurrent logins one Robust serves.
const CREATE_LOCK_STRIPES: usize = 64;

/// The parent reads [`InventoryService::parent_is_trash_or_lost`] makes before
/// it answers the walk's root answer and reports `inventory.parent-walk`
/// (`docs/LIMITS.md`). The pin's walk is unbounded and loops forever on a
/// parent cycle; the bound is Ferroan's, far above any tree the system
/// folders or a viewer build, and past it the answer is the one the walk
/// gives at the root: false, which is the conservative one — a delete skips
/// the folder and a purge refuses.
pub const MAX_PARENT_WALK: usize = 1024;

/// The nested [`InventoryService::purge`] levels the recursion descends before
/// it refuses the branch and reports `inventory.purge-depth`
/// (`docs/LIMITS.md`). The pin's `PurgeFolder` (624–644, the recursion at 637)
/// carries no depth or cycle guard and overflows its stack on a cyclic tree —
/// TB286 — which `MoveFolder` and `MoveItems` make reachable and the walk gate
/// does not catch: a Trash-headed cycle passes the walk's Trash leg, and
/// `ONLYIFTRASH=false` skips the walk entirely. The bound is Ferroan's, and a
/// smaller number than the walk's because each nested level holds its poll
/// frame on the serving thread's stack: 1025 levels overflow a 2 MiB thread
/// stack in a debug build, where the frames are largest, and 256 keeps the
/// descent comfortable while still far above the tens of levels a tree the
/// system folders or a viewer build reaches. Past it the branch answers false,
/// which its caller discards and deletes the folder's row for, as the pin
/// discards the recursion's answer.
pub const MAX_PURGE_DEPTH: usize = 256;

/// `InventoryFolderBase` as the connector's `EncodeFolder` encodes it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FolderView {
    /// `ParentID`: the `parentFolderID` column.
    pub parent_id: Uuid,
    /// `Type`: the `type` column through the pin's `(short)` cast.
    pub kind: i16,
    /// `Version`: the `version` column through the pin's `(ushort)` cast.
    pub version: u16,
    /// `Name`: the `folderName` column, which the store read has shown to be
    /// present (a null cell throws on both sides).
    pub name: String,
    /// `Owner`: the `agentID` column.
    pub owner: Uuid,
    /// `ID`: the `folderID` column.
    pub id: Uuid,
}

/// `InventoryItemBase` as the connector's `EncodeItem` encodes it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ItemView {
    /// `AssetID`: the `assetID` column.
    pub asset_id: Uuid,
    /// `AssetType`: the `assetType` column. A gesture is 21.
    pub asset_type: i32,
    /// `Name`: the `inventoryName` column, unchanged.
    pub name: String,
    /// `Owner`: the `avatarID` column.
    pub owner: Uuid,
    /// `ID`: the `inventoryID` column.
    pub id: Uuid,
    /// `InvType`: the `invType` column.
    pub inv_type: i32,
    /// `Folder`: the `parentFolderID` column.
    pub folder: Uuid,
    /// `CreatorId`: the head of the `creatorID` cell, or empty when the cell is
    /// empty. The pin's `CreatorIdentification` setter and the connector's
    /// null-to-empty write.
    pub creator_id: String,
    /// `CreatorData`: the tail of the `creatorID` cell, `;` and `Unknown User`
    /// appended when the cell carried no name, or empty when the cell is empty.
    pub creator_data: String,
    /// `NextPermissions`: the `inventoryNextPermissions` column through the
    /// pin's `(uint)` cast.
    pub next_permissions: u32,
    /// `CurrentPermissions`: the `inventoryCurrentPermissions` column through
    /// the `(uint)` cast. `GetAssetPermissions` ORs the column, not this.
    pub current_permissions: u32,
    /// `BasePermissions`: the `inventoryBasePermissions` column, `(uint)` cast.
    pub base_permissions: u32,
    /// `EveryOnePermissions`: the `inventoryEveryOnePermissions` column,
    /// `(uint)` cast.
    pub everyone_permissions: u32,
    /// `GroupPermissions`: the `inventoryGroupPermissions` column, `(uint)`
    /// cast.
    pub group_permissions: u32,
    /// `GroupID`: the `groupID` column.
    pub group_id: Uuid,
    /// `GroupOwned`: the `groupOwned` column through `!= 0`, which the
    /// connector writes as C#'s `True` or `False`.
    pub group_owned: bool,
    /// `SalePrice`: the `salePrice` column.
    pub sale_price: i32,
    /// `SaleType`: the `saleType` column through the pin's `(byte)` cast.
    pub sale_type: u8,
    /// `Flags`: the `flags` column through the `(uint)` cast. An active gesture
    /// is 1.
    pub flags: u32,
    /// `CreationDate`: the `creationDate` column.
    pub creation_date: i32,
    /// `ExperienceID`: the `experienceID` column.
    pub experience_id: Uuid,
    /// `Description`: the `inventoryDescription` column, empty when the cell is
    /// empty or every character is whitespace, and the cell itself otherwise.
    pub description: String,
}

/// `InventoryFolderBase` as the connector's `BuildFolder` (772–784) builds it
/// for `ADDFOLDER` and `UPDATEFOLDER`, and as `HandleMoveFolder` (468–483) and
/// `HandlePurgeFolder` (513–523) build it for the two methods that read fewer
/// of its fields. Every field goes through the pin's own read: the three uuids
/// with the `UUID(string)` constructor, which throws on a value that is not
/// UUID text, and `Type` and `Version` with `short.Parse` and `ushort.Parse`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FolderBase {
    /// `ParentID`.
    pub parent_id: Uuid,
    /// `Type`: the `short` the row stores as `type`.
    pub kind: i16,
    /// `Version`: the `ushort` the row stores as `version`.
    pub version: u16,
    /// `Name`: the `Name` setter's output — an empty name is the empty string.
    pub name: String,
    /// `Owner`.
    pub owner: Uuid,
    /// `ID`.
    pub id: Uuid,
}

impl FolderBase {
    /// `ConvertFromOpenSim(InventoryFolderBase)` (829–840): the row the store
    /// writes, the `short` and `ushort` widened to the `int` columns.
    fn to_row(&self) -> Folder {
        Folder {
            folder_name: self.name.clone(),
            kind: self.kind as i32,
            version: self.version as i32,
            folder_id: self.id,
            agent_id: self.owner,
            parent_folder_id: self.parent_id,
        }
    }
}

/// `InventoryItemBase` as the connector's `BuildItem` (786–816) builds it for
/// `ADDITEM` and `UPDATEITEM`. It holds the object's mutable state rather than
/// the row's cells, because `UpdateItem` compares and repairs through the
/// properties: `creator_id` and `creator_data` are `m_creatorId` and
/// `m_creatorData` after the `CreatorId` and `CreatorData` setters, the
/// invariant repair writes `CreatorIdentification` back through its setter,
/// and `description` is what the `Description` setter leaves — empty when the
/// request's value is empty or every character is whitespace, and the value
/// itself otherwise.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ItemBase {
    /// `AssetID`.
    pub asset_id: Uuid,
    /// `AssetType`: the `int.Parse` value; 24 and 25 are the link types.
    pub asset_type: i32,
    /// `Name`: the `Name` setter's output.
    pub name: String,
    /// `Owner`.
    pub owner: Uuid,
    /// `ID`.
    pub id: Uuid,
    /// `InvType`.
    pub inv_type: i32,
    /// `Folder`: the item's parent folder.
    pub folder: Uuid,
    /// `m_creatorId` after the `CreatorId` setter.
    pub creator_id: String,
    /// `m_creatorData` after the `CreatorData` setter.
    pub creator_data: String,
    /// `Description` after the `Description` setter.
    pub description: String,
    /// `NextPermissions`, a `uint.Parse` value.
    pub next_permissions: u32,
    /// `CurrentPermissions`.
    pub current_permissions: u32,
    /// `BasePermissions`.
    pub base_permissions: u32,
    /// `EveryOnePermissions`.
    pub everyone_permissions: u32,
    /// `GroupPermissions`.
    pub group_permissions: u32,
    /// `GroupID`.
    pub group_id: Uuid,
    /// `GroupOwned`: the `bool.Parse` value.
    pub group_owned: bool,
    /// `SalePrice`.
    pub sale_price: i32,
    /// `SaleType`: the `byte.Parse` value.
    pub sale_type: u8,
    /// `Flags`, a `uint.Parse` value; the row's `(int)` cast wraps it.
    pub flags: u32,
    /// `CreationDate`.
    pub creation_date: i32,
    /// `ExperienceID`: the optional `UUID.TryParse` read, zero when the key is
    /// absent or its value does not parse.
    pub experience_id: Uuid,
}

impl ItemBase {
    /// `InventoryItemBase.CreatorIdentification`'s getter (124–132): the data
    /// joined with `;` when it is not empty, and the id alone when it is. The
    /// request object's id is never null — the `CreatorId` setter stores the
    /// text — so this is never the null a retrieved object's getter can
    /// answer for an empty cell.
    fn creator_identification(&self) -> String {
        if self.creator_data.is_empty() {
            self.creator_id.clone()
        } else {
            format!("{};{}", self.creator_id, self.creator_data)
        }
    }

    /// `InventoryItemBase.CreatorIdentification`'s setter (133–158), applied
    /// with what the retrieved item's getter answers. An empty or null value
    /// empties the data and leaves the id where it is; a value with no `;`
    /// replaces the id and leaves the data where it is — the request's own,
    /// which is how a repair can store a cell the retrieved row did not
    /// carry; a value with `;` splits it into the id, the data head, the name
    /// (`Unknown User` when the cell carried only two parts) and the data as
    /// head, `;` and name.
    fn restore_creator_identification(&mut self, retrieved: Option<&str>) {
        let Some(value) = retrieved else {
            self.creator_data.clear();
            return;
        };
        if value.is_empty() {
            self.creator_data.clear();
            return;
        }
        if !value.contains(';') {
            self.creator_id = value.to_string();
            return;
        }
        let parts: Vec<&str> = value.split(';').collect();
        self.creator_id = parts[0].to_string();
        let mut data = String::new();
        if parts.len() >= 2 {
            data = parts[1].to_string();
        }
        let name = if parts.len() >= 3 {
            parts[2]
        } else {
            "Unknown User"
        };
        self.creator_data = format!("{data};{name}");
    }

    /// `ConvertFromOpenSim(InventoryItemBase)` (870–896): the row the store
    /// writes. The `creatorID` cell is the `CreatorIdentification` getter's
    /// answer, and the permissions and flags are the `int` casts of the
    /// `uint` fields, which wrap: 4294967295 stores as -1.
    fn to_row(&self) -> Item {
        Item {
            asset_id: self.asset_id,
            asset_type: self.asset_type,
            inventory_name: self.name.clone(),
            avatar_id: self.owner,
            inventory_id: self.id,
            inv_type: self.inv_type,
            parent_folder_id: self.folder,
            creator_id: self.creator_identification(),
            inventory_description: self.description.clone(),
            inventory_next_permissions: self.next_permissions as i32,
            inventory_current_permissions: self.current_permissions as i32,
            inventory_base_permissions: self.base_permissions as i32,
            inventory_everyone_permissions: self.everyone_permissions as i32,
            inventory_group_permissions: self.group_permissions as i32,
            group_id: self.group_id,
            group_owned: i32::from(self.group_owned),
            sale_price: self.sale_price,
            sale_type: self.sale_type as i32,
            flags: self.flags as i32,
            creation_date: self.creation_date,
            experience_id: self.experience_id,
        }
    }
}

/// `ConvertToOpenSim`'s `CreatorIdentification` write (853) run to the getter
/// the comparison reads: the cell through the setter (133–158) and back out
/// through the getter (124–132). An empty cell leaves the id at the object's
/// null initial and the getter answers null, which is `None` here; every
/// other cell answers the text, a plain cell itself and a `;` cell the id,
/// the data head and the name rejoined.
fn retrieved_creator_identification(cell: &str) -> Option<String> {
    if cell.is_empty() {
        return None;
    }
    if !cell.contains(';') {
        return Some(cell.to_string());
    }
    let parts: Vec<&str> = cell.split(';').collect();
    let id = parts[0];
    let mut data = String::new();
    if parts.len() >= 2 {
        data = parts[1].to_string();
    }
    let name = if parts.len() >= 3 {
        parts[2]
    } else {
        "Unknown User"
    };
    Some(format!("{id};{data};{name}"))
}

/// `InventoryCollection` as `GetFolderContent` fills it and the connector
/// encodes it. `Descendents` stays zero, as the pin leaves it, and the
/// connector does not encode it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CollectionView {
    /// `FolderID`: the folder the read asked for, zero included.
    pub folder_id: Uuid,
    /// `Version`: the folder's version through the `(ushort)` cast widened to
    /// the collection's `int`, or zero when the folder is not there.
    pub version: i32,
    /// `OwnerID`: the folder's owner, or the principal that was asked when the
    /// folder is not there.
    pub owner_id: Uuid,
    /// `Folders`: the folder's child folders, in the store's order.
    pub folders: Vec<FolderView>,
    /// `Items`: the folder's items, in the store's order.
    pub items: Vec<ItemView>,
}

impl FolderView {
    /// `ConvertToOpenSim(XInventoryFolder)` (XInventoryService.cs 816).
    fn from_row(folder: &Folder) -> Self {
        Self {
            parent_id: folder.parent_folder_id,
            kind: folder.kind as i16,
            version: folder.version as u16,
            name: folder.folder_name.clone(),
            owner: folder.agent_id,
            id: folder.folder_id,
        }
    }
}

impl ItemView {
    /// `ConvertToOpenSim(XInventoryItem)` (XInventoryService.cs 842), with the
    /// `CreatorIdentification`, `Description` and `Name` setters the converted
    /// object runs through.
    fn from_row(item: &Item) -> Self {
        let (creator_id, creator_data) = creator_fields(&item.creator_id);
        Self {
            asset_id: item.asset_id,
            asset_type: item.asset_type,
            name: item.inventory_name.clone(),
            owner: item.avatar_id,
            id: item.inventory_id,
            inv_type: item.inv_type,
            folder: item.parent_folder_id,
            creator_id,
            creator_data,
            next_permissions: item.inventory_next_permissions as u32,
            current_permissions: item.inventory_current_permissions as u32,
            base_permissions: item.inventory_base_permissions as u32,
            everyone_permissions: item.inventory_everyone_permissions as u32,
            group_permissions: item.inventory_group_permissions as u32,
            group_id: item.group_id,
            group_owned: item.group_owned != 0,
            sale_price: item.sale_price,
            sale_type: item.sale_type as u8,
            flags: item.flags as u32,
            creation_date: item.creation_date,
            experience_id: item.experience_id,
            description: if item
                .inventory_description
                .chars()
                .all(|ch| ch.is_whitespace())
            {
                String::new()
            } else {
                item.inventory_description.clone()
            },
        }
    }
}

/// `InventoryItemBase.CreatorIdentification`'s setter (InventoryItemBase.cs
/// 124): the `creatorID` cell split into the `CreatorId` and `CreatorData` the
/// connector encodes.
///
/// An empty cell leaves both empty: the setter stores no id and an empty
/// `CreatorData`, and the connector writes the null id as the empty string. A
/// cell without `;` is the whole id and an empty `CreatorData`. A cell with
/// `;` splits on every `;`, keeping empty parts: the first part is the id, the
/// second is the `CreatorData` head, the third is the name, and a fourth and
/// later part are dropped. The data is the head, `;` and the name, the name
/// being `Unknown User` when the cell carried only two parts.
fn creator_fields(creator_id: &str) -> (String, String) {
    // `InventoryItemBase.cs` 124-158, the `CreatorIdentification` setter. An
    // empty cell leaves `m_creatorId` null, which the handler (`XInventoryInConnector.cs`
    // 745-748) answers as the empty string, and `m_creatorData` empty. A cell with
    // no `;` takes the plain-UUID branch (141-144): the id is the whole cell and
    // `m_creatorData` keeps its empty initial (117), so the data is NOT
    // `";Unknown User"`. Only a cell that holds a `;` reaches the split branch.
    if creator_id.is_empty() {
        return (String::new(), String::new());
    }
    if !creator_id.contains(';') {
        return (creator_id.to_string(), String::new());
    }
    // `<uuid>[;<endpoint>[;name]]` (145-157): the id is parts[0], the data is
    // parts[1] then `;` then parts[2] or `"Unknown User"` when there is no
    // third part, and parts 3 and later are dropped. The cell holds a `;`, so
    // `Split` yields at least two parts and the first two `next` calls land.
    let mut parts = creator_id.split(';');
    let head = parts.next().unwrap_or_default();
    let data = parts.next().unwrap_or_default();
    let name = parts.next().unwrap_or("Unknown User");
    (head.to_string(), format!("{data};{name}"))
}

/// The reads and writes of `XInventoryService` the connector reaches.
pub struct InventoryService {
    store: InventoryStore,
    /// `m_AllowDelete` (45, read at 77): false refuses deletes and purges and
    /// restricts item updates and deletes to the link types, as the pin does.
    /// The Hypergrid subclasses do not turn it; they turn the field below.
    allow_delete: bool,
    /// `m_AcceptsExperienceLinks` (52): true in `XInventoryService` itself,
    /// so an item it adds keeps the link it was sent and an item it updates
    /// keeps the link the request sent. The Hypergrid suitcase service turns
    /// it off (P1.14c1); the branches that read it are here so that turn is a
    /// field and not a port.
    accepts_experience_links: bool,
}

impl InventoryService {
    pub fn new(store: InventoryStore, allow_delete: bool) -> Self {
        Self {
            store,
            allow_delete,
            accepts_experience_links: true,
        }
    }

    pub fn store(&self) -> &InventoryStore {
        &self.store
    }

    /// `GetInventorySkeleton` (XInventoryService.cs 349): every folder of the
    /// principal, in the store's order, or `None` when the principal has no
    /// folder at all. The query is the principal's `agentID` alone, so this is
    /// every folder the principal owns, root-level and below.
    pub async fn get_inventory_skeleton(
        &self,
        principal: Uuid,
    ) -> Result<Option<Vec<FolderView>>, StoreError> {
        let principal = principal.to_string();
        let folders = self
            .store
            .get_folders(&["agentID"], &[principal.as_str()])
            .await?;
        if folders.is_empty() {
            return Ok(None);
        }
        Ok(Some(folders.iter().map(FolderView::from_row).collect()))
    }

    /// `GetRootFolder` (XInventoryService.cs 369): the principal's root-level
    /// folder named `My Inventory`, and the first root-level folder when no
    /// folder carries that name. `None` when the principal has no root-level
    /// folder.
    pub async fn get_root_folder(&self, principal: Uuid) -> Result<Option<FolderView>, StoreError> {
        let principal = principal.to_string();
        let zero = Uuid::nil().to_string();
        let folders = self
            .store
            .get_folders(
                &["agentID", "parentFolderID"],
                &[principal.as_str(), zero.as_str()],
            )
            .await?;
        // The pin returns the root-level folder named `My Inventory`, else the
        // first behind its `//oops` comment (`XInventoryService.cs` 380-388),
        // and null when the read answered none. `folders.first()` is None then,
        // so the let-else answers that null and the name preference is the find.
        let Some(root) = folders
            .iter()
            .find(|folder| folder.folder_name == ROOT_FOLDER_NAME)
            .or_else(|| folders.first())
        else {
            return Ok(None);
        };
        Ok(Some(FolderView::from_row(root)))
    }

    /// `GetFolderForType` (XInventoryService.cs 393) and
    /// `GetSystemFolderForType` (411): the principal's root folder for
    /// `FolderType.Root`, and the first folder of the given type under the root
    /// otherwise. `None` when the principal has no root folder, or when no
    /// folder of that type is under it.
    pub async fn get_folder_for_type(
        &self,
        principal: Uuid,
        kind: i32,
    ) -> Result<Option<FolderView>, StoreError> {
        let Some(root) = self.get_root_folder(principal).await? else {
            tracing::warn!(
                "[XINVENTORY]: Found no root folder for {principal} in GetFolderForType() \
                 when looking for {kind}"
            );
            return Ok(None);
        };
        if kind == FOLDER_TYPE_ROOT {
            return Ok(Some(root));
        }
        let owner = root.owner.to_string();
        let id = root.id.to_string();
        let kind = kind.to_string();
        let folders = self
            .store
            .get_folders(
                &["agentID", "parentFolderID", "type"],
                &[owner.as_str(), id.as_str(), kind.as_str()],
            )
            .await?;
        Ok(folders.first().map(FolderView::from_row))
    }

    /// `GetFolderContent` (XInventoryService.cs 435): the folder's child
    /// folders and items, both read by `parentFolderID` alone, as the pin
    /// disregards the principal here. The version and owner come from the
    /// folder itself when it is there, and from the principal and zero
    /// otherwise; `FolderID` is always the folder the read asked for.
    pub async fn get_folder_content(
        &self,
        principal: Uuid,
        folder: Uuid,
    ) -> Result<CollectionView, StoreError> {
        let folder_text = folder.to_string();
        let folders = self
            .store
            .get_folders(&["parentFolderID"], &[folder_text.as_str()])
            .await?;
        let items = self
            .store
            .get_items(&["parentFolderID"], &[folder_text.as_str()])
            .await?;
        let (version, owner_id) = match self.get_folder(principal, folder).await? {
            Some(found) => (found.version as i32, found.owner),
            None => (0, principal),
        };
        Ok(CollectionView {
            folder_id: folder,
            version,
            owner_id,
            folders: folders.iter().map(FolderView::from_row).collect(),
            items: items.iter().map(ItemView::from_row).collect(),
        })
    }

    /// `GetFolderItems` (XInventoryService.cs 490): the folder's items, read by
    /// `parentFolderID` alone. Never `None`: an empty folder answers the empty
    /// list, as the pin's does.
    pub async fn get_folder_items(
        &self,
        _principal: Uuid,
        folder: Uuid,
    ) -> Result<Vec<ItemView>, StoreError> {
        let folder_text = folder.to_string();
        let items = self
            .store
            .get_items(&["parentFolderID"], &[folder_text.as_str()])
            .await?;
        Ok(items.iter().map(ItemView::from_row).collect())
    }

    /// `GetItem` (XInventoryService.cs 755): the item with that `inventoryID`,
    /// or `None`. The principal is not read: the pin's query is the item id
    /// alone, so another principal's item is this principal's answer here.
    pub async fn get_item(&self, _user: Uuid, item: Uuid) -> Result<Option<ItemView>, StoreError> {
        let item = item.to_string();
        let items = self
            .store
            .get_items(&["inventoryID"], &[item.as_str()])
            .await?;
        Ok(items.first().map(ItemView::from_row))
    }

    /// `GetMultipleItems` (XInventoryService.cs 765): one
    /// [`get_item`](Self::get_item) per id, in the caller's order. A missing
    /// item is `None` in its place, which the connector answers `NULL`.
    pub async fn get_multiple_items(
        &self,
        user: Uuid,
        items: &[Uuid],
    ) -> Result<Vec<Option<ItemView>>, StoreError> {
        let mut found = Vec::with_capacity(items.len());
        for item in items {
            found.push(self.get_item(user, *item).await?);
        }
        Ok(found)
    }

    /// `GetFolder` (XInventoryService.cs 775): the folder with that
    /// `folderID`, or `None`. The principal is not read, as `GetItem`'s is
    /// not.
    pub async fn get_folder(
        &self,
        _user: Uuid,
        folder: Uuid,
    ) -> Result<Option<FolderView>, StoreError> {
        let folder = folder.to_string();
        let folders = self
            .store
            .get_folders(&["folderID"], &[folder.as_str()])
            .await?;
        Ok(folders.first().map(FolderView::from_row))
    }

    /// `GetActiveGestures` (XInventoryService.cs 787): the principal's gesture
    /// items flagged active, through the store's `assetType = 21 and flags = 1`
    /// query. Never `None`.
    pub async fn get_active_gestures(&self, principal: Uuid) -> Result<Vec<ItemView>, StoreError> {
        let items = self.store.get_active_gestures(principal).await?;
        Ok(items.iter().map(ItemView::from_row).collect())
    }

    /// `GetAssetPermissions` (XInventoryService.cs 802): the OR of the
    /// principal's `inventoryCurrentPermissions` over the items with that
    /// asset, and zero when it has none.
    pub async fn get_asset_permissions(
        &self,
        principal: Uuid,
        asset: Uuid,
    ) -> Result<i32, StoreError> {
        self.store.get_asset_permissions(principal, asset).await
    }

    // ---- the writes (P1.5e) ----

    /// `CreateUserInventory` (121–125): the whole of
    /// `CreateUserInventoryLocked` under one of the 64 static lock stripes,
    /// the pin's AIS-COF-1 serialization of two overlapping calls for one
    /// principal. The stripe is a fixed function of the principal's bytes
    /// rather than the pin's `GetHashCode` — which stripe a principal lands
    /// on is not observable, and any fixed function serializes the same
    /// principal against itself.
    pub async fn create_user_inventory(&self, principal: Uuid) -> Result<bool, StoreError> {
        let _stripe = CREATE_LOCKS[create_stripe(&principal)].lock().await;
        self.create_user_inventory_locked(principal).await
    }

    /// `CreateUserInventoryLocked` (146–213): the root when there is none,
    /// the answer true only then; the system-folder snapshot; the duplicate
    /// warning; the nineteen ensures in the pin's order, the Calling Cards
    /// one's result populating the `Friends` and `All` chain when it created
    /// the folder.
    async fn create_user_inventory_locked(&self, principal: Uuid) -> Result<bool, StoreError> {
        // This is braindeaad. We can't ever communicate that we fixed
        // an existing inventory, as the pin's own comment says: the answer is
        // the root folder's status, and the sanity check runs anyway.
        let mut created = false;
        let root = match self.get_root_folder(principal).await? {
            None => {
                let folder = self
                    .create_folder(principal, Uuid::nil(), FOLDER_TYPE_ROOT, ROOT_FOLDER_NAME)
                    .await?;
                created = true;
                FolderView::from_row(&folder)
            }
            Some(root) => root,
        };

        let sys = self.get_system_folders(principal, root.id).await?;
        self.warn_on_duplicate_system_folders(principal, &sys);

        for (kind, name) in SYSTEM_FOLDERS {
            let created_folder = self
                .ensure_system_folder(principal, root.id, &sys, *kind, name)
                .await?;
            if *kind == FOLDER_TYPE_CALLING_CARD
                && let Some(calling) = created_folder
            {
                let friends = self
                    .create_folder(principal, calling.folder_id, *kind, "Friends")
                    .await?;
                self.create_folder(principal, friends.folder_id, *kind, "All")
                    .await?;
            }
        }
        Ok(created)
    }

    /// `EnsureSystemFolder` (234–252): the folder of `kind` under `root`, but
    /// only when the snapshot read at the top of the call does not already
    /// carry one there. The re-read before the insert narrows the pin's
    /// documented race window from the whole method to a single query and
    /// does not close it; single-threaded it always agrees with the snapshot.
    /// The answer is the folder created, or `None` when one already existed.
    async fn ensure_system_folder(
        &self,
        principal: Uuid,
        root: Uuid,
        sys: &[Folder],
        kind: i32,
        name: &str,
    ) -> Result<Option<Folder>, StoreError> {
        if sys.iter().any(|folder| folder.kind == kind) {
            return Ok(None);
        }
        let principal_text = principal.to_string();
        let root_text = root.to_string();
        let kind_text = kind.to_string();
        let fresh = self
            .store
            .get_folders(
                &["agentID", "parentFolderID", "type"],
                &[
                    principal_text.as_str(),
                    root_text.as_str(),
                    kind_text.as_str(),
                ],
            )
            .await?;
        if !fresh.is_empty() {
            tracing::debug!(
                "[XINVENTORY]: not creating a second {} folder for {principal}: {} appeared \
                 since this call started",
                folder_type_name(kind),
                fresh.len()
            );
            return Ok(None);
        }
        Ok(Some(self.create_folder(principal, root, kind, name).await?))
    }

    /// `WarnOnDuplicateSystemFolders` (278–306): one warning per duplicated
    /// type among the folders directly under the root, Outfit (47) skipped —
    /// a resident may save any number of them — and user folders (type -1)
    /// kept out by the snapshot's own `type >= 0` filter. The warning names
    /// the enum the way `string.Format` renders it and lists each folder's id
    /// and version; it is a data fault for the operator, and the method
    /// removes nothing.
    fn warn_on_duplicate_system_folders(&self, principal: Uuid, sys: &[Folder]) {
        if sys.len() < 2 {
            return;
        }
        // The groups are in first-appearance order, the order the pin's
        // Dictionary enumerates its keys in; iterating the groups directly
        // needs no per-kind lookup.
        let mut groups: Vec<(i32, Vec<&Folder>)> = Vec::new();
        for folder in sys {
            if folder.kind == FOLDER_TYPE_OUTFIT {
                continue;
            }
            match groups.iter_mut().find(|(kind, _)| *kind == folder.kind) {
                Some((_, group)) => group.push(folder),
                None => groups.push((folder.kind, vec![folder])),
            }
        }
        for (kind, group) in &groups {
            if group.len() < 2 {
                continue;
            }
            let folders = group
                .iter()
                .map(|folder| format!("{} v{}", folder.folder_id, folder.version))
                .collect::<Vec<_>>()
                .join(", ");
            tracing::warn!(
                "[XINVENTORY]: agent {principal} has {count} folders of type {kind} directly \
                 under the inventory root ({folders}); exactly one is expected. This is a data \
                 fault, not a fault of this login, and wants the folders merged by hand. \
                 Folders of the same type inside My Suitcase are expected and are not counted \
                 here.",
                count = group.len(),
                kind = folder_type_name(*kind),
            );
        }
    }

    /// `CreateFolder` (308–323): a version-1 folder with a random id under
    /// `parent`, stored. The pin discards `StoreFolder`'s answer, and so does
    /// this: a store failure is the exception the connector's `catch` answers
    /// Failure for, and a missing parent leaves the version increment
    /// unrecorded, as the store's own bound says.
    async fn create_folder(
        &self,
        principal: Uuid,
        parent: Uuid,
        kind: i32,
        name: &str,
    ) -> Result<Folder, StoreError> {
        let folder = Folder {
            folder_name: name.to_string(),
            kind,
            version: 1,
            folder_id: Uuid::new_v4(),
            agent_id: principal,
            parent_folder_id: parent,
        };
        let _stored = self.store.store_folder(&folder).await?;
        Ok(folder)
    }

    /// `GetSystemFolders` (325–347): the principal's folders under `root`,
    /// keeping `type >= 0` — the AIS-COF-1 filter, `>=` and not `>`, because
    /// `FolderType.Texture` is zero and the old `> 0` made every call create
    /// another Textures folder.
    async fn get_system_folders(
        &self,
        principal: Uuid,
        root: Uuid,
    ) -> Result<Vec<Folder>, StoreError> {
        let principal_text = principal.to_string();
        let root_text = root.to_string();
        let all = self
            .store
            .get_folders(
                &["agentID", "parentFolderID"],
                &[principal_text.as_str(), root_text.as_str()],
            )
            .await?;
        Ok(all.into_iter().filter(|folder| folder.kind >= 0).collect())
    }

    /// `AddFolder` (508–547): refuses an id the table already carries — the
    /// check is the folder id alone, `GetFolder` not reading the owner — and,
    /// for any type but `None`, refuses a second system folder of a type
    /// under the owner's root. The owner without a root answers false with
    /// the warning, and the type reaches the check through the `(FolderType)`
    /// cast's `sbyte` narrowing, so `Type=264` is `Root` and is refused with
    /// the root folder itself as the existing system folder, exactly as
    /// `GETFOLDERFORTYPE`'s cast is (Q28d).
    pub async fn add_folder(&self, folder: &FolderBase) -> Result<bool, StoreError> {
        let id = folder.id.to_string();
        let existing = self
            .store
            .get_folders(&["folderID"], &[id.as_str()])
            .await?;
        if !existing.is_empty() {
            return Ok(false);
        }
        if folder.kind as i32 != FOLDER_TYPE_NONE {
            let Some(root) = self.get_root_folder(folder.owner).await? else {
                tracing::warn!(
                    "[XINVENTORY]: Found no root folder for {} in AddFolder() when looking \
                     for {}",
                    folder.owner,
                    folder.kind
                );
                return Ok(false);
            };
            if folder.parent_id == root.id {
                let existing_system = self
                    .system_folder_for_type(&root, i32::from(folder.kind as i8))
                    .await?;
                if existing_system.is_some() {
                    tracing::warn!(
                        "[XINVENTORY]: System folder of type {} already exists when tried to \
                         add {} to {} for {}",
                        folder.kind,
                        folder.name,
                        folder.parent_id,
                        folder.owner
                    );
                    return Ok(false);
                }
            }
        }
        self.store.store_folder(&folder.to_row()).await
    }

    /// `GetSystemFolderForType` (411–433) over a root already read: the root
    /// itself for `Root`, and the first folder of the type under it otherwise.
    /// The owner in the query is the root's, not the request's.
    async fn system_folder_for_type(
        &self,
        root: &FolderView,
        kind: i32,
    ) -> Result<Option<FolderView>, StoreError> {
        if kind == FOLDER_TYPE_ROOT {
            return Ok(Some(root.clone()));
        }
        let owner = root.owner.to_string();
        let id = root.id.to_string();
        let kind_text = kind.to_string();
        let folders = self
            .store
            .get_folders(
                &["agentID", "parentFolderID", "type"],
                &[owner.as_str(), id.as_str(), kind_text.as_str()],
            )
            .await?;
        Ok(folders.first().map(FolderView::from_row))
    }

    /// `UpdateFolder` (549–584): a missing folder goes to `AddFolder`, whose
    /// checks run again. For a folder that is there, the two types neither
    /// both `None` nor both `Outfit` take the version leg: a version below
    /// the stored one answers false, and the leg that stores builds the row
    /// from the stored folder with the new version — the request's name,
    /// type, parent and owner are not written. The leg that does write the
    /// request's fields floors the version at the stored one and forces the
    /// stored id, which the folder-id query has already made equal.
    pub async fn update_folder(&self, folder: &FolderBase) -> Result<bool, StoreError> {
        let mut row = folder.to_row();
        let id = folder.id.to_string();
        let found = self
            .store
            .get_folders(&["folderID"], &[id.as_str()])
            .await?;
        let Some(check) = found.first() else {
            return self.add_folder(folder).await;
        };
        let check = FolderView::from_row(check);
        let version_leg = (check.kind as i32 != FOLDER_TYPE_NONE || row.kind != FOLDER_TYPE_NONE)
            && (check.kind as i32 != FOLDER_TYPE_OUTFIT || row.kind != FOLDER_TYPE_OUTFIT);
        if version_leg {
            if row.version < check.version as i32 {
                return Ok(false);
            }
            // `check.Version = xFolder.version; xFolder =
            // ConvertFromOpenSim(check)`: the stored folder's own fields with
            // the request's version.
            let stored = Folder {
                folder_name: check.name.clone(),
                kind: check.kind as i32,
                version: row.version,
                folder_id: check.id,
                agent_id: check.owner,
                parent_folder_id: check.parent_id,
            };
            return self.store.store_folder(&stored).await;
        }
        if row.version < check.version as i32 {
            row.version = check.version as i32;
        }
        row.folder_id = check.id;
        self.store.store_folder(&row).await
    }

    /// `MoveFolder` (586–589): no checks at all — the store's `MoveFolder`,
    /// which answers false for an id that is not there and adds one to the
    /// old and the new parent's version for one that is.
    pub async fn move_folder(&self, folder: &FolderBase) -> Result<bool, StoreError> {
        let id = folder.id.to_string();
        let parent = folder.parent_id.to_string();
        self.store.move_folder(&id, &parent).await
    }

    /// `DeleteFolders` (598–617): false at once when deletes are off, and
    /// otherwise one pass over the ids — an id the walk refuses is skipped,
    /// and one it admits is purged and then deleted by its own id.
    /// `ONLYIFTRASH=false` sends no id through the walk at all, leaving the
    /// purge's depth bound the recursion's only refusal. The purge's answer
    /// is discarded, as the pin discards it, and the method answers true for
    /// every id it does not skip, skipped ones included.
    pub async fn delete_folders(
        &self,
        _principal: Uuid,
        ids: &[Uuid],
        only_if_trash: bool,
    ) -> Result<bool, StoreError> {
        if !self.allow_delete {
            return Ok(false);
        }
        for id in ids {
            if only_if_trash && !self.parent_is_trash_or_lost(*id).await? {
                continue;
            }
            let _purged = self.purge(*id, only_if_trash, 0).await?;
            let _deleted = self
                .store
                .delete_folder("folderID", &id.to_string())
                .await?;
        }
        Ok(true)
    }

    /// `PurgeFolder(InventoryFolderBase)` (619–622): the connector's form,
    /// trash-or-lost included.
    pub async fn purge_folder(&self, folder: &FolderBase) -> Result<bool, StoreError> {
        self.purge(folder.id, true, 0).await
    }

    /// `PurgeFolder(InventoryFolderBase, bool)` (624–644): the walk's refusal
    /// answers false and writes nothing; otherwise every subfolder is purged
    /// in turn — its answer discarded, as the pin discards it — and deleted,
    /// and then the folder's own items are deleted by `parentFolderID`. The
    /// recursion is boxed because an `async fn` that awaits itself does not
    /// have a finite future type, and bounded at [`MAX_PURGE_DEPTH`] nested
    /// levels: the pin's recursion has no bound and overflows its stack on a
    /// cyclic tree (TB286), which `MoveFolder` and `MoveItems` make reachable
    /// and the walk does not catch — a Trash-headed cycle passes the walk's
    /// Trash leg, and `ONLYIFTRASH=false` skips the walk entirely. Past the
    /// bound the branch answers false and reports `inventory.purge-depth`;
    /// its caller discards the answer and deletes the folder's row, as the
    /// pin discards the recursion's answer, so a cycle's rows go and the
    /// method still answers true. The per-read `inventory.rows` bound caps
    /// the fan-out of one level, not the depth.
    async fn purge(
        &self,
        folder_id: Uuid,
        only_if_trash: bool,
        depth: usize,
    ) -> Result<bool, StoreError> {
        if !self.allow_delete {
            return Ok(false);
        }
        if depth > MAX_PURGE_DEPTH {
            ferroan_diag::refuse(
                ferroan_diag::INVENTORY_PURGE_DEPTH,
                ferroan_diag::Kind::Hard,
                MAX_PURGE_DEPTH as u64,
                depth as u64,
                "inventory",
            );
            return Ok(false);
        }
        if only_if_trash && !self.parent_is_trash_or_lost(folder_id).await? {
            return Ok(false);
        }
        let id = folder_id.to_string();
        let subfolders = self
            .store
            .get_folders(&["parentFolderID"], &[id.as_str()])
            .await?;
        for sub in &subfolders {
            let _purged = Box::pin(self.purge(sub.folder_id, only_if_trash, depth + 1)).await?;
            let _deleted = self
                .store
                .delete_folder("folderID", &sub.folder_id.to_string())
                .await?;
        }
        let _deleted_items = self.store.delete_item("parentFolderID", &id).await?;
        Ok(true)
    }

    /// `AddItem` (646–655): the store's `StoreItem`, with no existence or
    /// folder check — an item for a missing folder is stored, and its parent's
    /// version increment matches nothing. `m_AcceptsExperienceLinks` is true
    /// here, so the link the request sent is the link stored.
    pub async fn add_item(&self, item: &ItemBase) -> Result<bool, StoreError> {
        if !self.accepts_experience_links {
            // The Hypergrid suitcase's branch (P1.14c1); dead in this service.
            let mut zeroed = item.clone();
            zeroed.experience_id = Uuid::nil();
            return self.store.store_item(&zeroed.to_row()).await;
        }
        self.store.store_item(&item.to_row()).await
    }

    /// `UpdateItem` (657–710): the link types refused at once when deletes
    /// are off; an item that is not there refused with the warning; and the
    /// five invariants — `InvType`, `AssetType`, `Folder`,
    /// `CreatorIdentification` and `Owner` — put back from the stored row
    /// when the request changed any of them, the warning naming both sides.
    /// The repair writes the retrieved `CreatorIdentification` through the
    /// request's setter, which the plain-uuid branch leaves the request's own
    /// `CreatorData` under: a repair can store a cell the stored row did not
    /// carry, and the fixture records it.
    pub async fn update_item(&self, item: &mut ItemBase) -> Result<bool, StoreError> {
        if !self.allow_delete
            && (item.asset_type == ASSET_TYPE_LINK || item.asset_type == ASSET_TYPE_LINK_FOLDER)
        {
            return Ok(false);
        }
        let id = item.id.to_string();
        let found = self
            .store
            .get_items(&["inventoryID"], &[id.as_str()])
            .await?;
        let Some(stored) = found.first() else {
            tracing::warn!(
                "[XINVENTORY SERVICE]: Tried to update item {} {}, owner {} but no existing \
                 item found.",
                item.name,
                item.id,
                item.owner
            );
            return Ok(false);
        };
        let retrieved_ident = retrieved_creator_identification(&stored.creator_id);
        let request_ident = item.creator_identification();
        if item.inv_type != stored.inv_type
            || item.asset_type != stored.asset_type
            || item.folder != stored.parent_folder_id
            || retrieved_ident != Some(request_ident.clone())
            || item.owner != stored.avatar_id
        {
            tracing::warn!(
                "[XINVENTORY SERVICE]: Caller to UpdateItem() for {} {} tried to alter \
                 property(s) that should be invariant, (InvType, AssetType, Folder, \
                 CreatorIdentification, Owner), existing ({}, {}, {}, {}, {}), update ({}, \
                 {}, {}, {}, {})",
                stored.inventory_name,
                stored.inventory_id,
                stored.inv_type,
                stored.asset_type,
                stored.parent_folder_id,
                retrieved_ident.as_deref().unwrap_or(""),
                stored.avatar_id,
                item.inv_type,
                item.asset_type,
                item.folder,
                request_ident,
                item.owner
            );
            item.inv_type = stored.inv_type;
            item.asset_type = stored.asset_type;
            item.folder = stored.parent_folder_id;
            item.restore_creator_identification(retrieved_ident.as_deref());
            item.owner = stored.avatar_id;
        }
        if !self.accepts_experience_links {
            // The Hypergrid suitcase's branch (P1.14c1): the link the grid
            // stored, not the one the request sent. Dead in this service.
            item.experience_id = stored.experience_id;
        }
        self.store.store_item(&item.to_row()).await
    }

    /// `MoveItems` (712–722): one store move per item, no checks — an item
    /// that is not there answers false and the answer is discarded — and true
    /// for the whole call. The principal is not read, as the pin's comment
    /// says it is b0rked.
    pub async fn move_items(
        &self,
        _principal: Uuid,
        items: &[(Uuid, Uuid)],
    ) -> Result<bool, StoreError> {
        for (id, folder) in items {
            let _moved = self
                .store
                .move_item(&id.to_string(), &folder.to_string())
                .await?;
        }
        Ok(true)
    }

    /// `DeleteItems` (724–753): with deletes on, one single-field delete per
    /// id, which is the field-list form's dispatch and adds one to each
    /// affected folder's version. With deletes off, the link types alone: the
    /// `Link` delete first and the `LinkFolder` delete only when it matched
    /// nothing. True for the whole call either way.
    pub async fn delete_items(&self, _principal: Uuid, ids: &[Uuid]) -> Result<bool, StoreError> {
        if !self.allow_delete {
            for id in ids {
                let id_text = id.to_string();
                let link = ASSET_TYPE_LINK.to_string();
                let deleted = self
                    .store
                    .delete_items(
                        &["inventoryID", "assetType"],
                        &[id_text.as_str(), link.as_str()],
                    )
                    .await?;
                if !deleted {
                    let link_folder = ASSET_TYPE_LINK_FOLDER.to_string();
                    let _deleted_folder = self
                        .store
                        .delete_items(
                            &["inventoryID", "assetType"],
                            &[id_text.as_str(), link_folder.as_str()],
                        )
                        .await?;
                }
            }
        } else {
            for id in ids {
                let _deleted = self
                    .store
                    .delete_item("inventoryID", &id.to_string())
                    .await?;
            }
        }
        Ok(true)
    }

    /// `ParentIsTrashOrLost` (925–950): the walk `DeleteFolders`, `PurgeFolder`
    /// and the connector's deletes are gated on. The starting folder is read
    /// and answered for itself — Trash or Lost And Found at the top is true —
    /// and then the parent chain is walked, a missing parent answering false
    /// and the root answering false.
    ///
    /// TB284, ported as written: the walk's Trash-or-lost test reads
    /// `folder[0].type == LostAndFound`, the starting folder, where the leg
    /// it sits in means the parent — and the top of the method has already
    /// answered true for a starting folder that is Lost And Found, so the
    /// test is never true inside the walk and a Lost And Found ancestor is
    /// never seen. A folder under Lost And Found is therefore not
    /// trash-or-lost, and the connector's default delete refuses it. The
    /// fixture records the pin's rows for it.
    ///
    /// The bound is Ferroan's: the pin's walk loops forever on a parent
    /// cycle, and past [`MAX_PARENT_WALK`] parent reads this answers the
    /// walk's root answer and reports `inventory.parent-walk`.
    async fn parent_is_trash_or_lost(&self, folder_id: Uuid) -> Result<bool, StoreError> {
        let id = folder_id.to_string();
        let folders = self
            .store
            .get_folders(&["folderID"], &[id.as_str()])
            .await?;
        let Some(start) = folders.first() else {
            return Ok(false);
        };
        if start.kind == FOLDER_TYPE_TRASH || start.kind == FOLDER_TYPE_LOST_AND_FOUND {
            return Ok(true);
        }
        let mut parent = start.parent_folder_id;
        let mut reads = 0usize;
        while !parent.is_nil() {
            reads += 1;
            if reads > MAX_PARENT_WALK {
                ferroan_diag::refuse(
                    ferroan_diag::INVENTORY_PARENT_WALK,
                    ferroan_diag::Kind::Hard,
                    MAX_PARENT_WALK as u64,
                    reads as u64,
                    "inventory",
                );
                return Ok(false);
            }
            let parent_text = parent.to_string();
            let parents = self
                .store
                .get_folders(&["folderID"], &[parent_text.as_str()])
                .await?;
            let Some(parent_folder) = parents.first() else {
                return Ok(false);
            };
            if parent_folder.kind == FOLDER_TYPE_TRASH || start.kind == FOLDER_TYPE_LOST_AND_FOUND {
                return Ok(true);
            }
            if parent_folder.kind == FOLDER_TYPE_ROOT {
                return Ok(false);
            }
            parent = parent_folder.parent_folder_id;
        }
        Ok(false)
    }
}

/// `FolderType`'s member names, for the two log messages that render the enum
/// through `string.Format`: the values are the `UtopiaSkye.OpenMetaverse.Types`
/// 1.2.9 assembly's, dumped from it as Q28d dumped `Root`, and a value the
/// enum does not define renders as its number, as .NET's `Enum.ToString`
/// answers for one.
fn folder_type_name(kind: i32) -> String {
    let name = match kind {
        -1 => "None",
        0 => "Texture",
        1 => "Sound",
        2 => "CallingCard",
        3 => "Landmark",
        5 => "Clothing",
        6 => "Object",
        7 => "Notecard",
        8 => "Root",
        10 => "LSLText",
        13 => "BodyPart",
        14 => "Trash",
        15 => "Snapshot",
        16 => "LostAndFound",
        20 => "Animation",
        21 => "Gesture",
        23 => "Favorites",
        26 => "EnsembleStart",
        45 => "EnsembleEnd",
        46 => "CurrentOutfit",
        47 => "Outfit",
        48 => "MyOutfits",
        49 => "Mesh",
        50 => "Inbox",
        51 => "Outbox",
        52 => "BasicRoot",
        53 => "MarketplaceListings",
        54 => "MarkplaceStock",
        56 => "Settings",
        57 => "Material",
        100 => "Suitcase",
        _ => return kind.to_string(),
    };
    name.to_string()
}

/// The pin's `FolderType.CallingCard` (2), named here for the loop that
/// populates the `Friends`/`All` chain.
const FOLDER_TYPE_CALLING_CARD: i32 = 2;

/// The process-wide stripe locks (134), built once: two `XInventoryService`
/// instances in one process serialize through them, as the pin's static
/// array serializes its two.
static CREATE_LOCKS: std::sync::LazyLock<Vec<tokio::sync::Mutex<()>>> =
    std::sync::LazyLock::new(|| {
        (0..CREATE_LOCK_STRIPES)
            .map(|_| tokio::sync::Mutex::new(()))
            .collect()
    });

/// The stripe a principal runs under: the low eight bytes of its uuid, mod
/// the stripe count. Which stripe is not observable — the serialization two
/// overlapping calls for one principal need is — and the pin's own choice
/// comes from `UUID.GetHashCode`, which is not part of its contract.
fn create_stripe(principal: &Uuid) -> usize {
    let bytes = principal.as_bytes();
    let mut hash: u64 = 0;
    for (index, byte) in bytes.iter().take(8).enumerate() {
        hash |= u64::from(*byte) << (8 * index);
    }
    (hash % CREATE_LOCK_STRIPES as u64) as usize
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `CreatorIdentification`'s setter, cell by cell. The pin's answers are
    /// the ones `InventoryItemBase.cs` 124-160 gives for each spelling; the
    /// fixture in `fixtures/inventory/service.json` records the connector's
    /// reply for the cells it seeds.
    #[test]
    fn creator_fields_split_the_cell_the_way_the_setter_does() {
        let empty = (String::new(), String::new());
        assert_eq!(creator_fields(""), empty);
        assert_eq!(
            creator_fields("plain"),
            ("plain".to_string(), String::new())
        );
        assert_eq!(
            creator_fields("2a4880b6-b7a3-690a-2049-bfbe38eafb9f"),
            (
                "2a4880b6-b7a3-690a-2049-bfbe38eafb9f".to_string(),
                String::new()
            )
        );
        assert_eq!(
            creator_fields("a;b"),
            ("a".to_string(), "b;Unknown User".to_string())
        );
        assert_eq!(
            creator_fields("a;b;c"),
            ("a".to_string(), "b;c".to_string())
        );
        assert_eq!(
            creator_fields("a;"),
            ("a".to_string(), ";Unknown User".to_string())
        );
        assert_eq!(
            creator_fields(";b"),
            (String::new(), "b;Unknown User".to_string())
        );
        assert_eq!(
            creator_fields(";"),
            (String::new(), ";Unknown User".to_string())
        );
        // The fourth and later parts are dropped: the setter reads parts 0, 1
        // and 2 only.
        assert_eq!(
            creator_fields("a;b;c;d"),
            ("a".to_string(), "b;c".to_string())
        );
        assert_eq!(creator_fields("a;b;"), ("a".to_string(), "b;".to_string()));
        assert_eq!(creator_fields("a;;c"), ("a".to_string(), ";c".to_string()));
    }
}
