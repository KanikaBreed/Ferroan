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
//   Source/OpenSim.Services.Connectors/Inventory/XInventoryServicesConnector.cs
//   Source/OpenSim.Server.Handlers/Inventory/XInventoryInConnector.cs
//   KanikaBreed/OpenSim-Tranquillity @ 40432e0f83d3802434f898a4e28687bd977d5cf5
// and, for GetItem and DeleteItems (Q73), re-read at
//   OpenSim-NGC/OpenSim-Tranquillity @ 7dbaf74dd6d4c520d31875b7e37a31fade29323a
// Ferroan changes: Copyright (c) 2026 Ferroan contributors,
// SPDX-License-Identifier: MIT

//! Robust `xinventory` client. The region keeps no inventory store of its own.
//! A non-success HTTP status is a transport failure. `CheckReturn` false is a
//! null service result. Reply bodies are not copied into errors.

use std::time::Duration;

use ferroan_diag::{self, INVENTORY_CONTENT_ROWS, INVENTORY_REPLY, Kind};
use ferroan_http::{Field, FieldMap, build_query_string, parse_xml_response};
use uuid::Uuid;

const MAX_REPLY: usize = 8 * 1024 * 1024;
/// The rows one `GETFOLDERCONTENT` reply may carry (`inventory.content-rows`):
/// folder rows and item rows together. The same bound as `object.task-items` —
/// a folder holding more rows than any part can hold task items is past the
/// state the pin's own structures reach.
const MAX_CONTENT_ROWS: usize = 10_000;

#[derive(Debug, thiserror::Error)]
pub enum InventoryError {
    #[error("inventory service request failed")]
    Transport,
    #[error("inventory service reply could not be read")]
    Reply,
}

#[derive(Clone, Debug)]
pub struct InvFolder {
    pub id: Uuid,
    pub parent_id: Uuid,
    pub name: String,
    pub type_code: i32,
    pub version: i32,
    pub owner: Uuid,
}

#[derive(Clone, Debug)]
pub struct InvItem {
    pub id: Uuid,
    pub asset_id: Uuid,
    pub folder: Uuid,
    pub name: String,
    pub description: String,
    pub asset_type: i32,
    pub inv_type: i32,
    pub current_permissions: u32,
    pub next_permissions: u32,
    pub everyone_permissions: u32,
    pub base_permissions: u32,
    pub group_permissions: u32,
    pub flags: u32,
    pub creator_id: String,
    /// `CreatorData`, the `home_url;name` form. C#'s default is the empty
    /// string (`SceneObjectPart.cs` 573), never null.
    pub creator_data: String,
    pub owner: Uuid,
    pub group_id: Uuid,
    pub group_owned: bool,
    pub sale_price: i32,
    pub sale_type: i32,
    pub creation_date: i32,
}

#[derive(Clone, Debug)]
pub struct Collection {
    pub folder_id: Uuid,
    pub owner_id: Uuid,
    pub version: i32,
    pub folders: Vec<InvFolder>,
    pub items: Vec<InvItem>,
}

#[derive(Clone)]
pub struct InventoryClient {
    endpoint: String,
    http: reqwest::Client,
}

impl InventoryClient {
    pub fn endpoint(service_uri: &str) -> String {
        let trimmed = service_uri.trim();
        if trimmed.is_empty() {
            return String::new();
        }
        if trimmed.ends_with('/') {
            format!("{trimmed}xinventory")
        } else {
            format!("{trimmed}/xinventory")
        }
    }

    pub fn new(service_uri: &str, http: reqwest::Client) -> Option<Self> {
        let endpoint = Self::endpoint(service_uri);
        if endpoint.is_empty() {
            None
        } else {
            Some(Self { endpoint, http })
        }
    }

    /// `None` is a null connector result (`CheckReturn` false). A transport
    /// error is `Err`; the caller treats that as one null collection per id.
    pub async fn folders_content(
        &self,
        principal: Uuid,
        ids: &[Uuid],
    ) -> Result<Option<Vec<Option<Collection>>>, InventoryError> {
        let folders = ids
            .iter()
            .map(Uuid::to_string)
            .collect::<Vec<_>>()
            .join(",");
        let body = format!(
            "METHOD=GETMULTIPLEFOLDERSCONTENT&PRINCIPAL={principal}&FOLDERS={folders}&COUNT={}",
            ids.len()
        );
        let reply = self.post_raw(&body).await?;
        if !check_return(&reply) {
            return Ok(None);
        }
        let mut collections = Vec::with_capacity(ids.len());
        for id in ids {
            collections.push(collection_at(&reply, id));
        }
        Ok(Some(collections))
    }

    /// Aligned with `ids`. A null slot is a missing item. `Ok(None)` means the
    /// connector returned null.
    pub async fn items(
        &self,
        principal: Uuid,
        ids: &[Uuid],
    ) -> Result<Option<Vec<Option<InvItem>>>, InventoryError> {
        if ids.is_empty() {
            return Ok(Some(Vec::new()));
        }
        let listed = ids
            .iter()
            .map(Uuid::to_string)
            .collect::<Vec<_>>()
            .join(",");
        let body = format!(
            "METHOD=GETMULTIPLEITEMS&PRINCIPAL={principal}&ITEMS={listed}&COUNT={}",
            ids.len()
        );
        let reply = self.post_raw(&body).await?;
        if !check_return(&reply) {
            return Ok(None);
        }
        let mut slots = Vec::new();
        for (key, value) in &reply {
            if !key.starts_with("item_") {
                continue;
            }
            slots.push(match value {
                Field::Map(map) => Some(build_item(map)),
                _ => None,
            });
        }
        Ok(Some(slots))
    }

    /// `GetItem` (`XInventoryServicesConnector.cs` 536–560): one item of the
    /// principal. `Ok(None)` is the service answering null, a refusal or an
    /// exception the connector catches; `Err` is a transport failure the
    /// caller treats the same way, as the pin's caught exception does.
    pub async fn get_item(
        &self,
        principal: Uuid,
        id: Uuid,
    ) -> Result<Option<InvItem>, InventoryError> {
        let body = format!("METHOD=GETITEM&ID={id}&PRINCIPAL={principal}");
        let reply = self.post_raw(&body).await?;
        if !check_return(&reply) {
            return Ok(None);
        }
        Ok(match reply.get("item") {
            Some(Field::Map(map)) => Some(build_item(map)),
            _ => None,
        })
    }

    pub async fn folder(
        &self,
        principal: Uuid,
        folder: Uuid,
    ) -> Result<Option<InvFolder>, InventoryError> {
        let body = format!("METHOD=GETFOLDER&ID={folder}&PRINCIPAL={principal}");
        let reply = self.post_raw(&body).await?;
        if !check_return(&reply) {
            return Ok(None);
        }
        Ok(match reply.get("folder") {
            Some(Field::Map(map)) => Some(build_folder(map)),
            _ => None,
        })
    }

    /// `GetFolderForType` (`XInventoryServicesConnector.cs` 190–199): the
    /// principal's folder of a type, or `Ok(None)` when the service has none.
    pub async fn folder_for_type(
        &self,
        principal: Uuid,
        type_code: i32,
    ) -> Result<Option<InvFolder>, InventoryError> {
        let body = format!("METHOD=GETFOLDERFORTYPE&PRINCIPAL={principal}&TYPE={type_code}");
        let reply = self.post_raw(&body).await?;
        if !check_return(&reply) {
            return Ok(None);
        }
        Ok(match reply.get("folder") {
            Some(Field::Map(map)) => Some(build_folder(map)),
            _ => None,
        })
    }

    /// `GetRootFolder` (180–188): the principal's root folder.
    pub async fn root_folder(&self, principal: Uuid) -> Result<Option<InvFolder>, InventoryError> {
        let body = format!("METHOD=GETROOTFOLDER&PRINCIPAL={principal}");
        let reply = self.post_raw(&body).await?;
        if !check_return(&reply) {
            return Ok(None);
        }
        Ok(match reply.get("folder") {
            Some(Field::Map(map)) => Some(build_folder(map)),
            _ => None,
        })
    }

    /// `GetFolderContent` (`XInventoryServicesConnector.cs` 201–236): the
    /// principal's folder content. The connector reads the `FOLDERS` and
    /// `ITEMS` map values — the `folder_i` and `item_i` keys are ignored — and
    /// answers the reply's `FID` and `VERSION` nothing, so this carries the
    /// same two lists and no more. A refusal is `Ok(None)`, as the connector's
    /// null is; a transport failure is the `Err` the caller reads the pin's
    /// null-dereference from.
    pub async fn folder_content(
        &self,
        principal: Uuid,
        folder: Uuid,
    ) -> Result<Option<(Vec<InvFolder>, Vec<InvItem>)>, InventoryError> {
        let body = format!("METHOD=GETFOLDERCONTENT&PRINCIPAL={principal}&FOLDER={folder}");
        let reply = self.post_raw(&body).await?;
        if !check_return(&reply) {
            return Ok(None);
        }
        content_rows(&reply).map(Some)
    }

    /// `AddFolder` (344–358): the dictionary form `ServerUtils.BuildQueryString`
    /// encodes, so every value rides URL-encoded and an empty one takes no
    /// `=`. The answer is the service's `RESULT`. The buy's move ignores it,
    /// as the pin's `MoveTaskInventoryItems` does (2261).
    pub async fn add_folder(&self, folder: &InvFolder) -> Result<bool, InventoryError> {
        let mut fields = FieldMap::new();
        let mut put = |key: &str, value: String| {
            fields.insert(key.to_owned(), Field::Str(value));
        };
        put("METHOD", "ADDFOLDER".to_owned());
        put("ParentID", folder.parent_id.to_string());
        put("Type", folder.type_code.to_string());
        put("Version", folder.version.to_string());
        put("Name", folder.name.clone());
        put("Owner", folder.owner.to_string());
        put("ID", folder.id.to_string());
        let body = build_query_string(&fields).map_err(|_| InventoryError::Transport)?;
        let reply = self.post_raw(&body).await?;
        Ok(check_return(&reply))
    }

    pub async fn add_item(&self, item: &InvItem) -> Result<bool, InventoryError> {
        let mut fields = FieldMap::new();
        let mut put = |key: &str, value: String| {
            fields.insert(key.to_owned(), Field::Str(value));
        };
        put("METHOD", "ADDITEM".to_owned());
        put("AssetID", item.asset_id.to_string());
        put("AssetType", item.asset_type.to_string());
        put("Name", item.name.clone());
        put("Owner", item.owner.to_string());
        put("ID", item.id.to_string());
        put("InvType", item.inv_type.to_string());
        put("Folder", item.folder.to_string());
        put("CreatorId", item.creator_id.clone());
        put("CreatorData", item.creator_data.clone());
        put("Description", item.description.clone());
        put("NextPermissions", item.next_permissions.to_string());
        put("CurrentPermissions", item.current_permissions.to_string());
        put("BasePermissions", item.base_permissions.to_string());
        put("EveryOnePermissions", item.everyone_permissions.to_string());
        put("GroupPermissions", item.group_permissions.to_string());
        put("GroupID", item.group_id.to_string());
        put(
            "GroupOwned",
            if item.group_owned { "True" } else { "False" }.to_owned(),
        );
        put("SalePrice", item.sale_price.to_string());
        put("SaleType", item.sale_type.to_string());
        put("Flags", item.flags.to_string());
        put("CreationDate", item.creation_date.to_string());
        put("ExperienceID", Uuid::nil().to_string());
        let body = build_query_string(&fields).map_err(|_| InventoryError::Transport)?;
        let reply = self.post_raw(&body).await?;
        Ok(check_return(&reply))
    }

    /// `DeleteItems` (`XInventoryServicesConnector.cs` 516–534): the ids are
    /// a list, which `ServerUtils.BuildQueryString` encodes as repeated
    /// `ITEMS[]=` pairs. The answer is the service's `RESULT`; the pin's rez
    /// ignores it, and its only caller here logs a refusal.
    pub async fn delete_items(
        &self,
        principal: Uuid,
        ids: &[Uuid],
    ) -> Result<bool, InventoryError> {
        let mut fields = FieldMap::new();
        fields.insert("METHOD".to_owned(), Field::Str("DELETEITEMS".to_owned()));
        fields.insert("PRINCIPAL".to_owned(), Field::Str(principal.to_string()));
        fields.insert(
            "ITEMS".to_owned(),
            Field::List(ids.iter().map(Uuid::to_string).collect()),
        );
        let body = build_query_string(&fields).map_err(|_| InventoryError::Transport)?;
        let reply = self.post_raw(&body).await?;
        Ok(check_return(&reply))
    }

    async fn post_raw(&self, body: &str) -> Result<FieldMap, InventoryError> {
        let response = self
            .http
            .post(&self.endpoint)
            .timeout(Duration::from_secs(30))
            .header(
                reqwest::header::CONTENT_TYPE,
                "application/x-www-form-urlencoded",
            )
            .body(body.to_owned())
            .send()
            .await
            .map_err(|_| InventoryError::Transport)?;
        if !response.status().is_success() {
            return Err(InventoryError::Transport);
        }
        let bytes = read_limited(response).await?;
        let text = std::str::from_utf8(&bytes).map_err(|_| InventoryError::Reply)?;
        parse_xml_response(text).map_err(|_| InventoryError::Reply)
    }
}

async fn read_limited(mut response: reqwest::Response) -> Result<Vec<u8>, InventoryError> {
    let mut bytes = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(|_| InventoryError::Reply)? {
        let next = bytes.len().saturating_add(chunk.len());
        if next > MAX_REPLY {
            ferroan_diag::refuse(
                INVENTORY_REPLY,
                Kind::Hard,
                MAX_REPLY as u64,
                next as u64,
                "inventory",
            );
            return Err(InventoryError::Reply);
        }
        bytes.extend_from_slice(&chunk);
    }
    Ok(bytes)
}

pub(crate) fn check_return(reply: &FieldMap) -> bool {
    if reply.is_empty() {
        return false;
    }
    match reply.get("RESULT") {
        Some(Field::Str(text)) => matches!(text.to_ascii_lowercase().as_str(), "true"),
        Some(_) => true,
        None => true,
    }
}

fn collection_at(reply: &FieldMap, id: &Uuid) -> Option<Collection> {
    let Field::Map(folder) = reply.get(&format!("F_{id}"))? else {
        return None;
    };
    let folder_id = uuid_field(folder, "FID")?;
    let owner_id = uuid_field(folder, "OWNER")?;
    let version = match folder.get("VERSION") {
        Some(Field::Str(text)) => text.trim().parse().unwrap_or(-1),
        _ => -1,
    };
    let mut folders = Vec::new();
    if let Some(Field::Map(children)) = folder.get("FOLDERS") {
        for value in children.values() {
            if let Field::Map(child) = value {
                folders.push(build_folder(child));
            }
        }
    }
    let mut items = Vec::new();
    if let Some(Field::Map(children)) = folder.get("ITEMS") {
        for value in children.values() {
            if let Field::Map(child) = value {
                items.push(build_item(child));
            }
        }
    }
    Some(Collection {
        folder_id,
        owner_id,
        version,
        folders,
        items,
    })
}

/// One `GETFOLDERCONTENT` reply's rows: the `FOLDERS` and `ITEMS` children in
/// the reply's own order, under the shared cap (`inventory.content-rows`).
/// The pin's connector reads every row the service answers; Ferroan refuses a
/// reply past the cap before the rows grow — the same shape as the reply's
/// byte ceiling, which refuses a larger document (`inventory.reply`) — so no
/// partial folder rides a buy's update and the readout names the count that
/// broke the rule. The buyer's root folder gains one folder per contents buy
/// and never loses one, so without the cap the read and the descendents
/// fan-out it produces grow across the region's life.
fn content_rows(reply: &FieldMap) -> Result<(Vec<InvFolder>, Vec<InvItem>), InventoryError> {
    let folder_count = child_count(reply.get("FOLDERS"));
    let item_count = child_count(reply.get("ITEMS"));
    let total = folder_count.saturating_add(item_count);
    if total > MAX_CONTENT_ROWS {
        ferroan_diag::refuse(
            INVENTORY_CONTENT_ROWS,
            Kind::Hard,
            MAX_CONTENT_ROWS as u64,
            total as u64,
            "inventory",
        );
        return Err(InventoryError::Reply);
    }
    let mut folders = Vec::with_capacity(folder_count);
    if let Some(Field::Map(children)) = reply.get("FOLDERS") {
        for value in children.values() {
            if let Field::Map(child) = value {
                folders.push(build_folder(child));
            }
        }
    }
    let mut items = Vec::with_capacity(item_count);
    if let Some(Field::Map(children)) = reply.get("ITEMS") {
        for value in children.values() {
            if let Field::Map(child) = value {
                items.push(build_item(child));
            }
        }
    }
    Ok((folders, items))
}

/// One reply collection's row count: the children that are maps, the only
/// values the collectors take.
fn child_count(value: Option<&Field>) -> usize {
    match value {
        Some(Field::Map(children)) => children
            .values()
            .filter(|value| matches!(value, Field::Map(_)))
            .count(),
        _ => 0,
    }
}

fn build_folder(data: &FieldMap) -> InvFolder {
    InvFolder {
        parent_id: uuid_field(data, "ParentID").unwrap_or(Uuid::nil()),
        type_code: i32::from(int_field(data, "Type").unwrap_or(0) as i16),
        version: i32::from(int_field(data, "Version").unwrap_or(0) as u16),
        name: text_field(data, "Name").unwrap_or_default().to_owned(),
        owner: uuid_field(data, "Owner").unwrap_or(Uuid::nil()),
        id: uuid_field(data, "ID").unwrap_or(Uuid::nil()),
    }
}

fn build_item(data: &FieldMap) -> InvItem {
    InvItem {
        asset_id: uuid_field(data, "AssetID").unwrap_or(Uuid::nil()),
        asset_type: int_field(data, "AssetType").unwrap_or(0),
        name: text_field(data, "Name").unwrap_or_default().to_owned(),
        owner: uuid_field(data, "Owner").unwrap_or(Uuid::nil()),
        id: uuid_field(data, "ID").unwrap_or(Uuid::nil()),
        inv_type: int_field(data, "InvType").unwrap_or(0),
        folder: uuid_field(data, "Folder").unwrap_or(Uuid::nil()),
        creator_id: text_field(data, "CreatorId").unwrap_or_default().to_owned(),
        creator_data: text_field(data, "CreatorData")
            .unwrap_or_default()
            .to_owned(),
        next_permissions: uint_field(data, "NextPermissions"),
        current_permissions: uint_field(data, "CurrentPermissions"),
        base_permissions: uint_field(data, "BasePermissions"),
        everyone_permissions: uint_field(data, "EveryOnePermissions"),
        group_permissions: uint_field(data, "GroupPermissions"),
        group_id: uuid_field(data, "GroupID").unwrap_or(Uuid::nil()),
        group_owned: matches!(text_field(data, "GroupOwned"), Some(text) if text.eq_ignore_ascii_case("true")),
        sale_price: int_field(data, "SalePrice").unwrap_or(0),
        sale_type: int_field(data, "SaleType").unwrap_or(0),
        flags: uint_field(data, "Flags"),
        creation_date: int_field(data, "CreationDate").unwrap_or(0),
        description: text_field(data, "Description")
            .unwrap_or_default()
            .to_owned(),
    }
}

fn text_field<'a>(map: &'a FieldMap, key: &str) -> Option<&'a str> {
    match map.get(key) {
        Some(Field::Str(text) | Field::Uuid(text)) => Some(text),
        _ => None,
    }
}

fn uuid_field(map: &FieldMap, key: &str) -> Option<Uuid> {
    text_field(map, key).and_then(|text| Uuid::parse_str(text.trim()).ok())
}

fn int_field(map: &FieldMap, key: &str) -> Option<i32> {
    text_field(map, key).and_then(|text| text.trim().parse().ok())
}

fn uint_field(map: &FieldMap, key: &str) -> u32 {
    text_field(map, key)
        .and_then(|text| text.trim().parse::<u64>().ok())
        .map(|value| value as u32)
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    /// The refusal counter is process-global, so the row-cap test takes this
    /// lock the way the buy bound's test does.
    fn refuse_count(snapshot: &str, limit: &str) -> u64 {
        let prefix = format!("ferroan_limit_hits_total{{limit=\"{limit}\",action=\"refuse\"}} ");
        snapshot
            .lines()
            .find_map(|line| line.strip_prefix(&prefix)?.parse().ok())
            .unwrap_or(0)
    }

    #[test]
    fn check_return_matches_the_connector() {
        let mut empty = FieldMap::new();
        assert!(!check_return(&empty));
        empty.insert("VERSION".into(), Field::Str("1".into()));
        assert!(check_return(&empty));
        empty.insert("RESULT".into(), Field::Str("true".into()));
        assert!(check_return(&empty));
        empty.insert("RESULT".into(), Field::Str("no".into()));
        assert!(!check_return(&empty));
        empty.insert("RESULT".into(), Field::Int(0));
        assert!(check_return(&empty));
    }

    #[test]
    fn folder_content_is_looked_up_by_the_requested_id() {
        let id = Uuid::parse_str("00000000-0000-4000-8000-000000000010").unwrap();
        let xml = format!(
            r#"<?xml version="1.0"?><ServerResponse>
            <RESULT>True</RESULT>
            <F_{id} type="List">
              <FID>{id}</FID>
              <OWNER>00000000-0000-4000-8000-000000000001</OWNER>
              <VERSION>3</VERSION>
              <FOLDERS type="List">
                <folder_0 type="List">
                  <ParentID>{id}</ParentID>
                  <Type>0</Type>
                  <Version>1</Version>
                  <Name>Textures</Name>
                  <Owner>00000000-0000-4000-8000-000000000001</Owner>
                  <ID>00000000-0000-4000-8000-000000000011</ID>
                </folder_0>
              </FOLDERS>
              <ITEMS type="List" />
            </F_{id}>
            </ServerResponse>"#
        );
        let reply = parse_xml_response(&xml).unwrap();
        let collection = collection_at(&reply, &id).unwrap();
        assert_eq!(collection.version, 3);
        assert_eq!(collection.folders.len(), 1);
        assert_eq!(collection.folders[0].name, "Textures");
        assert!(collection.items.is_empty());
    }

    /// The folder-content read's row cap (`inventory.content-rows`): the
    /// folders and the items count together, a reply at the cap collects
    /// whole, and a reply past it — from one list or across the two — is
    /// refused before the rows grow, the same shape as the byte ceiling's
    /// refusal. The readout carries the count that broke the rule: LIMITS.md
    /// promises "the row count the reply carried", so the test reads the
    /// refusal counter and the rendered line, and the mixed reply's observed
    /// — a total neither list carries alone — tells the sum apart from
    /// either count.
    #[test]
    fn the_folder_content_read_refuses_past_its_row_cap() {
        static CONTENT_ROWS_METRICS: Mutex<()> = Mutex::new(());
        let _guard = CONTENT_ROWS_METRICS
            .lock()
            .unwrap_or_else(|poison| poison.into_inner());
        let cell = || Field::Map(FieldMap::new());
        let count = || refuse_count(&ferroan_diag::metrics(), INVENTORY_CONTENT_ROWS);

        let mut at = FieldMap::new();
        let mut folders = FieldMap::new();
        for index in 0..MAX_CONTENT_ROWS / 2 {
            folders.insert(format!("folder_{index}"), cell());
        }
        let mut items = FieldMap::new();
        for index in 0..MAX_CONTENT_ROWS / 2 {
            items.insert(format!("item_{index}"), cell());
        }
        at.insert("FOLDERS".into(), Field::Map(folders));
        at.insert("ITEMS".into(), Field::Map(items));
        let before = count();
        let (built, collected) = content_rows(&at).expect("the cap collects whole");
        assert_eq!(built.len(), MAX_CONTENT_ROWS / 2, "the folders collect");
        assert_eq!(collected.len(), MAX_CONTENT_ROWS / 2, "the items collect");
        assert_eq!(
            count(),
            before,
            "a reply at the cap collects without a report"
        );

        // The mixed reply leads the refusals: the ring holds the first hit
        // for an id in the minute, so the rendered line is this reply's — and
        // its observed, 5,000 folders and 5,002 items counting 10,002
        // together, is a value neither list carries alone, so a readout that
        // took one list's count instead of the sum reddens here.
        let mut mixed = FieldMap::new();
        let mut folders = FieldMap::new();
        for index in 0..MAX_CONTENT_ROWS / 2 {
            folders.insert(format!("folder_{index}"), cell());
        }
        mixed.insert("FOLDERS".into(), Field::Map(folders));
        let mut items = FieldMap::new();
        for index in 0..MAX_CONTENT_ROWS / 2 + 2 {
            items.insert(format!("item_{index}"), cell());
        }
        mixed.insert("ITEMS".into(), Field::Map(items));
        assert!(
            matches!(content_rows(&mixed), Err(InventoryError::Reply)),
            "the mixed reply past the cap is refused"
        );
        assert_eq!(count(), before + 1, "the refusal reports");
        let report = ferroan_diag::render();
        assert!(
            report.contains(
                "limit inventory.content-rows hard refuse configured=10000 observed=10002 route=inventory"
            ),
            "{report}"
        );

        let mut over = FieldMap::new();
        let mut folders = FieldMap::new();
        for index in 0..=MAX_CONTENT_ROWS {
            folders.insert(format!("folder_{index}"), cell());
        }
        over.insert("FOLDERS".into(), Field::Map(folders));
        assert!(
            matches!(content_rows(&over), Err(InventoryError::Reply)),
            "one list past the cap is refused"
        );
        assert_eq!(count(), before + 2, "the single list reports");

        let mut split = FieldMap::new();
        let mut folders = FieldMap::new();
        for index in 0..MAX_CONTENT_ROWS - 1 {
            folders.insert(format!("folder_{index}"), cell());
        }
        split.insert("FOLDERS".into(), Field::Map(folders));
        let mut items = FieldMap::new();
        items.insert("item_0".to_owned(), cell());
        items.insert("item_1".to_owned(), cell());
        split.insert("ITEMS".into(), Field::Map(items));
        assert!(
            matches!(content_rows(&split), Err(InventoryError::Reply)),
            "the two lists count together"
        );
        assert_eq!(count(), before + 3, "each refusal reports");
    }
}
