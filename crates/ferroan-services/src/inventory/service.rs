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
//      GetSystemFolderForType 411, GetFolderContent 435,
//      GetMultipleFoldersContent 480, GetFolderItems 490, GetItem 755,
//      GetMultipleItems 765, GetFolder 775, GetActiveGestures 787,
//      GetAssetPermissions 802, ConvertToOpenSim 816 and 842)
//   Source/OpenSim.Framework/InventoryItemBase.cs (CreatorIdentification,
//     Description)
//   Source/OpenSim.Framework/InventoryNodeBase.cs (Name)
//   Source/OpenSim.Framework/InventoryFolderBase.cs (ROOT_FOLDER_NAME)
//   Source/OpenSim.Framework/InventoryCollection.cs
//   OpenSim-NGC/OpenSim-Tranquillity @ 7dbaf74dd6d4c520d31875b7e37a31fade29323a
// Ferroan changes: Copyright (c) 2026 Ferroan contributors,
// SPDX-License-Identifier: MIT

//! The read half of `XInventoryService`, over the Q28a SQLite store.
//!
//! These are the eleven reads the pin's `XInventoryService` answers and the
//! `POST /xinventory` connector encodes (P1.5d). The writes are P1.5e. Every
//! read goes through [`InventoryStore`], whose bounds the reply inherits; the
//! conversions are the pin's `ConvertToOpenSim` and the property setters the
//! row passes through on the way, because the connector encodes the converted
//! object and not the row:
//!
//! - `CreatorIdentification` splits the `creatorID` cell: a plain value is the
//!   whole `CreatorId`, and a value with `;` splits into `CreatorId`, the part
//!   before the first `;`, and `CreatorData`, the rest plus `;` and a name the
//!   value did not carry as `Unknown User`. An empty cell leaves both empty.
//! - `Description` is empty when the cell is empty or every character is
//!   whitespace, the rule `string.IsNullOrWhiteSpace` answers, and the cell
//!   itself otherwise.
//! - `Name` passes through: the setter stores an empty name as null and the
//!   getter answers the empty string, which is the cell.
//! - The numeric fields take the pin's unchecked casts: `(short)` and
//!   `(ushort)` for a folder, `(uint)` and `(byte)` for an item, and
//!   `groupOwned != 0` is the item's bool.
//!
//! A read that finds nothing answers `None` or an empty list, as the pin's do;
//! the connector turns those into the documents it answers. A store error is
//! the pin's exception here: the connector's `catch` answers Failure for it.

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

/// The eleven reads of `XInventoryService` the connector reaches.
pub struct InventoryService {
    store: InventoryStore,
}

impl InventoryService {
    pub fn new(store: InventoryStore) -> Self {
        Self { store }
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

    /// `GetMultipleFoldersContent` (XInventoryService.cs 480): one
    /// [`get_folder_content`](Self::get_folder_content) per folder id, in the
    /// caller's order, duplicates and the zero id included, as the pin loops
    /// the array it was given.
    pub async fn get_multiple_folders_content(
        &self,
        principal: Uuid,
        folders: &[Uuid],
    ) -> Result<Vec<CollectionView>, StoreError> {
        let mut collections = Vec::with_capacity(folders.len());
        for folder in folders {
            collections.push(self.get_folder_content(principal, *folder).await?);
        }
        Ok(collections)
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
