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
//   Source/OpenSim.Region.Framework/Scenes/Scene.Inventory.cs
//     (GiveInventoryItem 1206-1444, AddInventoryItem 614-672)
//   Source/OpenSim.Framework/InventoryItemBase.cs
//     (the creation-date field initialiser 391)
//   OpenSim-NGC/OpenSim-Tranquillity @ 7dbaf74dd6d4c520d31875b7e37a31fade29323a
// Ferroan changes: Copyright (c) 2026 Ferroan contributors,
// SPDX-License-Identifier: MIT

//! The region's give worker for the frame's admitted inventory offers (Q625,
//! P5.32): one task drains the queue the way the pin's packet handler runs
//! `Scene.GiveInventoryItem` to completion, because the frame thread does no
//! I/O (D39). Each job reads the sender's item, builds the copy the frame's
//! own plan describes, resolves the folder the copy lands in, stores it,
//! removes a no-copy source, and posts the answer back through
//! [`TerrainFrame::give_done`], which queues the recipient's bulk-update
//! element and then their instant message. C# runs each give on the packet's
//! own handler thread and unqueued; the queue is Ferroan's bound
//! (`region.give-jobs`), and a job it refuses or this worker drops leaves the
//! item in the sender's folder and the recipient uninformed.
//!
//! The decisions and the two encodings are the frame's
//! (`ferroan_scene::inventory_transfer`); this worker holds the service calls
//! and the order the pin makes them in, which `fixtures/give/cases.json`'s
//! `calls` array records. A refusal the scene records is posted back as
//! [`GiveOutcome::Refused`] and the frame alerts the sender with it
//! (`InventoryTransferModule.cs` 234). A transport failure is the pin's null:
//! the inventory connector catches its own request exceptions
//! (`XInventoryServicesConnector.cs` 536–561) and answers null, so an outage
//! reads as a missing item and the sender is told `Item not found: <id>.`
//!
//! `Scene.AddInventoryItem`'s `ChangePlacement` branch — the alert and the
//! remove-and-re-add a viewer gets when the first `AddItem` was refused and the
//! fallback moved the item (658–662, the method at 674) — is not ported. It needs
//! `RemoveInventoryItem` and the folder bulk-update element, which no ported
//! row has, and it is reachable only when the inventory service refuses a
//! store. `docs/found/Q625.md` records it.

use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use ferroan_scene::TerrainFrame;
use ferroan_scene::inventory_transfer::{
    CopyInput, GiveCopy, GiveJob, GiveOutcome, GiveSource, REFUSE_NO_FOLDER, copy_item,
    folder_type_defined, refuse_item_not_found, removes_source,
};
use uuid::Uuid;

use crate::inventory::{InvItem, InventoryClient};

/// Spawn the one give worker. The inbox comes from
/// [`TerrainFrame::give_inbox`]; `propagate` and `bypass` are the region's
/// `Permissions.PropagatePermissions()` and `Permissions.BypassPermissions()`
/// answers, which the copy's masks (1270) and the no-copy removal (1433) both
/// read. Shutdown aborts the task, as it aborts the rez worker: a give in
/// flight is abandoned the way the pin's handler thread dies with the process.
pub fn spawn(
    frame: Arc<TerrainFrame>,
    inbox: tokio::sync::mpsc::Receiver<GiveJob>,
    inventory: InventoryClient,
    propagate: bool,
    bypass: bool,
) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        run(frame, inbox, inventory, propagate, bypass).await;
    })
}

async fn run(
    frame: Arc<TerrainFrame>,
    mut inbox: tokio::sync::mpsc::Receiver<GiveJob>,
    inventory: InventoryClient,
    propagate: bool,
    bypass: bool,
) {
    while let Some(job) = inbox.recv().await {
        give_job(job, &frame, &inventory, propagate, bypass).await;
    }
}

/// One admitted offer: the service sequence, then the answer posted back.
async fn give_job(
    job: GiveJob,
    frame: &TerrainFrame,
    inventory: &InventoryClient,
    propagate: bool,
    bypass: bool,
) {
    let offer = &job.offer;
    let outcome = give_service(
        job.item_id,
        offer.sender,
        offer.recipient,
        inventory,
        propagate,
        bypass,
    )
    .await;
    if let Err(error) = frame.give_done(job, outcome) {
        tracing::warn!("ferroan-region: the give outcome was not posted: {error}");
    }
}

/// The service half of one admitted offer, in the pin's order. Split out from
/// [`give_job`] so a test can drive the reads, the store and the removal
/// against a service without a frame; the answer is the one
/// [`TerrainFrame::give_done`] takes.
async fn give_service(
    item_id: Uuid,
    sender: Uuid,
    recipient: Uuid,
    inventory: &InventoryClient,
    propagate: bool,
    bypass: bool,
) -> GiveOutcome {
    // 1217: `InventoryService.GetItem(senderId, itemId)`.
    let item = match inventory.get_item(sender, item_id).await {
        Ok(Some(item)) => item,
        Ok(None) => return GiveOutcome::Refused(refuse_item_not_found(item_id)),
        Err(error) => {
            tracing::warn!(
                "ferroan-region: the inventory service failed for item {item_id}: {error}; the pin's connector answers null"
            );
            return GiveOutcome::Refused(refuse_item_not_found(item_id));
        }
    };

    // 1254-1268 and 1270-1396: the copy and its masks. The folder is left
    // zero here and resolved below, as the pin does at 1398.
    let source = GiveSource {
        asset_id: item.asset_id,
        name: item.name.clone(),
        description: item.description.clone(),
        asset_type: item.asset_type,
        inv_type: item.inv_type,
        current_permissions: item.current_permissions,
        next_permissions: item.next_permissions,
        everyone_permissions: item.everyone_permissions,
        base_permissions: item.base_permissions,
        group_permissions: item.group_permissions,
        flags: item.flags,
        creator_id: item.creator_id.clone(),
        creator_data: item.creator_data.clone(),
        owner: item.owner,
    };
    let input = CopyInput {
        recipient,
        sender,
        folder: Uuid::nil(),
        propagate,
        bypass,
        id: Uuid::new_v4(),
        creation_date: unix_seconds(),
    };
    let mut copy = match copy_item(&source, &input) {
        Ok(copy) => copy,
        Err(text) => return GiveOutcome::Refused(text),
    };

    // 1398-1421: the folder the copy lands in. A type lookup the service
    // answers with nothing, or one the asset type has no folder for, falls
    // through to the root; neither gives the scene's refusal.
    if copy.folder.is_nil() {
        let mut found = None;
        if folder_type_defined(copy.asset_type as i8) {
            found = match inventory.folder_for_type(recipient, copy.asset_type).await {
                Ok(folder) => folder,
                Err(error) => {
                    tracing::warn!(
                        "ferroan-region: the folder-for-type read failed for {recipient}: {error}; the pin's connector answers null"
                    );
                    None
                }
            };
        }
        match found {
            Some(folder) => copy.folder = folder.id,
            None => match inventory.root_folder(recipient).await {
                Ok(Some(root)) => copy.folder = root.id,
                Ok(None) => return GiveOutcome::Refused(REFUSE_NO_FOLDER.to_owned()),
                Err(error) => {
                    tracing::warn!(
                        "ferroan-region: the root-folder read failed for {recipient}: {error}; the pin's connector answers null"
                    );
                    return GiveOutcome::Refused(REFUSE_NO_FOLDER.to_owned());
                }
            },
        }
    }

    // 1429-1431: `TransferInventoryAssets` has no subscriber on a stock region
    // (only the Hypergrid inventory access module takes one), and
    // `AddInventoryItem` stores the copy.
    add_inventory_item(&mut copy, inventory).await;

    // 1433-1440: a source the recipient may not copy is removed after the copy
    // is stored, and kept when permissions are bypassed.
    if removes_source(&source, bypass)
        && let Err(error) = inventory.delete_items(sender, &[item_id]).await
    {
        tracing::warn!(
            "ferroan-region: the no-copy source {item_id} was not removed: {error}; the copy is stored either way"
        );
    }

    // The pin ignores `AddInventoryItem`'s answer at 1431 and returns the copy
    // alike, so a refused store still gives the recipient the bulk update and
    // the message (`fixtures/give/cases.json`, `folder-add-fails`), and the
    // removal above runs whatever the store answered (1433-1440).
    GiveOutcome::Given(copy)
}

/// `Scene.AddInventoryItem(item, false)` (614-672): store the copy, and when
/// the service refuses, resolve a folder of the asset type or the root and
/// store again. The answer is the pin's own boolean, which `GiveInventoryItem`
/// discards.
///
/// The fallback's `ChangePlacement` (658-662, the method at 674) is not here — see the module
/// note. `originalFolder.IsNotZero()` is true on every path that reaches it,
/// because 1398-1421 has just filled the folder in, so what the pin would do
/// is tell the viewer to remove an item it never received and re-add one it
/// did; Ferroan stores the copy and says nothing.
async fn add_inventory_item(copy: &mut GiveCopy, inventory: &InventoryClient) -> bool {
    let mut item = to_inv_item(copy);
    if !copy.folder.is_nil() && inventory.add_item(&item).await.unwrap_or(false) {
        return true;
    }
    // 625-650: the folder the first store was refused in.
    let mut found = None;
    if folder_type_defined(copy.asset_type as i8) {
        found = match inventory.folder_for_type(copy.owner, copy.asset_type).await {
            Ok(folder) => folder,
            Err(error) => {
                tracing::warn!(
                    "ferroan-region: the folder-for-type read failed for {}: {error}",
                    copy.owner
                );
                None
            }
        };
    }
    let folder = match found {
        Some(folder) => folder,
        None => match inventory.root_folder(copy.owner).await {
            Ok(Some(root)) => root,
            Ok(None) => {
                tracing::warn!(
                    "ferroan-region: agent {} has no root folder, so item {} was not stored",
                    copy.owner,
                    copy.id
                );
                return false;
            }
            Err(error) => {
                tracing::warn!(
                    "ferroan-region: the root-folder read failed for {}: {error}",
                    copy.owner
                );
                return false;
            }
        },
    };
    copy.folder = folder.id;
    item.folder = folder.id;
    inventory.add_item(&item).await.unwrap_or(false)
}

/// The stored row `AddItem` posts (616): every field the connector writes,
/// with the copy's cleared group and sale values and the nil experience id the
/// client's own `add_item` fixes (`InventoryClient::add_item`).
fn to_inv_item(copy: &GiveCopy) -> InvItem {
    InvItem {
        id: copy.id,
        asset_id: copy.asset_id,
        folder: copy.folder,
        name: copy.name.clone(),
        description: copy.description.clone(),
        asset_type: copy.asset_type,
        inv_type: copy.inv_type,
        current_permissions: copy.current_permissions,
        next_permissions: copy.next_permissions,
        everyone_permissions: copy.everyone_permissions,
        base_permissions: copy.base_permissions,
        group_permissions: copy.group_permissions,
        flags: copy.flags,
        creator_id: copy.creator_id.clone(),
        creator_data: copy.creator_data.clone(),
        owner: copy.owner,
        group_id: copy.group_id,
        group_owned: copy.group_owned,
        sale_price: copy.sale_price,
        sale_type: i32::from(copy.sale_type),
        creation_date: copy.creation_date,
    }
}

/// `(int)(DateTime.UtcNow - new DateTime(1970, 1, 1)).TotalSeconds`
/// (`InventoryItemBase.cs` 391), the second the copy was built at.
fn unix_seconds() -> i32 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs() as i32
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex};

    use ferroan_scene::inventory_transfer::GiveOutcome;
    use uuid::Uuid;

    use super::{InventoryClient, give_service};

    const SENDER: Uuid = Uuid::from_u128(1);
    const RECIPIENT: Uuid = Uuid::from_u128(2);
    const CREATOR: Uuid = Uuid::from_u128(4);
    const ITEM: Uuid = Uuid::from_u128(0x40);
    const ASSET: Uuid = Uuid::from_u128(0x41);
    const OBJECT_FOLDER: Uuid = Uuid::from_u128(0x10);
    const ROOT_FOLDER: Uuid = Uuid::from_u128(0x12);
    /// `Mask.AllEffective`, the fixture's `FullPerm`.
    const FULL: u32 = 0x0009_e000;
    /// The fixture's `NoCopy`: `Mask.Move | Modify | Transfer | Export`, and so
    /// no `Copy`.
    const NO_COPY: u32 = 0x0009_6000;
    /// The fixture's `ItemNext` default: `Mask.Move | Mask.Transfer`, which is
    /// what `tools/give-oracle/Program.cs` 81 sets. Not `Mask.Copy` — that is the
    /// `0x0000_8000` bit `FULL` has over `NO_COPY`, and `NEXT` does not carry it.
    /// `the_next_permissions_constant_is_the_recording_s_default` below reads both
    /// members back out of the fixture rather than taking this comment's word.
    const NEXT: u32 = 0x0008_2000;

    /// One mock inventory service. Every request body is recorded in order and
    /// every reply is a string the test chose, so the assertion is on the order
    /// the worker made the calls and on what it posted back.
    #[derive(Clone)]
    struct MockGive {
        item: Arc<Mutex<Option<String>>>,
        typed: Arc<Mutex<Option<String>>>,
        root: Arc<Mutex<Option<String>>>,
        /// The `ADDITEM` answers, consumed in order. Empty means every one
        /// answers true.
        adds: Arc<Mutex<Vec<bool>>>,
        recorded: Arc<Mutex<Vec<String>>>,
    }

    impl MockGive {
        fn new() -> Self {
            Self {
                item: Arc::new(Mutex::new(None)),
                typed: Arc::new(Mutex::new(None)),
                root: Arc::new(Mutex::new(None)),
                adds: Arc::new(Mutex::new(Vec::new())),
                recorded: Arc::new(Mutex::new(Vec::new())),
            }
        }
        fn methods(&self) -> Vec<String> {
            self.recorded
                .lock()
                .unwrap_or_else(|poison| poison.into_inner())
                .iter()
                .filter_map(|body| body.split('&').next().map(str::to_owned))
                .collect()
        }
    }

    fn lock<T>(cell: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
        cell.lock().unwrap_or_else(|poison| poison.into_inner())
    }

    /// The three permission constants above are the fixture's own values, and the
    /// fixture records every `Mask` member the assembly the oracle builds against
    /// declares — 19 of them, as decimal strings — so each is checked against the
    /// recording rather than against a literal that could only agree with itself.
    /// A constant that drifts from what the pin sets fails here, and so does the
    /// `ItemNext` comment: it names `Mask.Move | Mask.Transfer`, and the last two
    /// assertions are the difference between that and `Mask.Move | Mask.Copy`.
    #[test]
    fn the_next_permissions_constant_is_the_recording_s_default() {
        let fixture: serde_json::Value =
            serde_json::from_str(include_str!("../../../fixtures/give/cases.json"))
                .expect("the give fixture parses");
        let masks = fixture["enums"]["permissionMask"]
            .as_object()
            .expect("the recording carries the permission mask the oracle builds against");
        let member = |name: &str| -> u32 {
            let raw = masks[name]
                .as_str()
                .unwrap_or_else(|| panic!("the recording gives {name} as a decimal string"));
            raw.parse::<u32>()
                .unwrap_or_else(|_| panic!("the recorded {name} is not a u32: {raw}"))
        };
        let (move_, transfer, copy) = (member("Move"), member("Transfer"), member("Copy"));
        assert_eq!(NEXT, move_ | transfer, "the fixture's `ItemNext` default");
        assert_eq!(FULL, member("AllEffective"), "the fixture's `FullPerm`");
        assert_eq!(
            NO_COPY,
            move_ | member("Modify") | transfer | member("Export"),
            "the fixture's `NoCopy`"
        );
        // The bit `FULL` has over `NO_COPY` is `Copy`'s, and `NEXT` does not
        // carry it, which is what makes `Move | Copy` a different value.
        assert_eq!(FULL & !NO_COPY, copy, "the bit `FULL` has over `NO_COPY`");
        assert_eq!(NEXT & copy, 0, "`NEXT` carries no `Copy`");
        assert_ne!(
            NEXT,
            move_ | copy,
            "`Move | Copy` is not what the fixture sets"
        );
    }

    /// `EncodeItem` (`XInventoryInConnector.cs` 736-770), whose dictionary
    /// `ServerUtils.BuildXmlResponse` serialises, as `take_drive`'s and
    /// `rez_drive`'s mocks write it.
    fn item_reply(current: u32) -> String {
        format!(
            r#"<?xml version="1.0"?><ServerResponse><item type="List"><AssetID>{ASSET}</AssetID><AssetType>6</AssetType><BasePermissions>{FULL}</BasePermissions><CreationDate>1700000000</CreationDate><ExperienceID>00000000-0000-0000-0000-000000000000</ExperienceID><CreatorId>{CREATOR}</CreatorId><CreatorData></CreatorData><CurrentPermissions>{current}</CurrentPermissions><Description>a description</Description><EveryOnePermissions>0</EveryOnePermissions><Flags>0</Flags><Folder>{OBJECT_FOLDER}</Folder><GroupID>00000000-0000-0000-0000-000000000000</GroupID><GroupOwned>False</GroupOwned><GroupPermissions>0</GroupPermissions><ID>{ITEM}</ID><InvType>6</InvType><Name>Given Item</Name><NextPermissions>{NEXT}</NextPermissions><Owner>{SENDER}</Owner><SalePrice>0</SalePrice><SaleType>0</SaleType></item></ServerResponse>"#
        )
    }

    fn folder_reply(id: Uuid) -> String {
        format!(
            r#"<?xml version="1.0"?><ServerResponse><RESULT>True</RESULT><folder type="List"><ParentID>00000000-0000-0000-0000-000000000000</ParentID><Type>6</Type><Version>1</Version><Name>fixture</Name><Owner>{RECIPIENT}</Owner><ID>{id}</ID></folder></ServerResponse>"#
        )
    }

    fn result_reply(success: bool) -> String {
        format!(
            "<?xml version=\"1.0\"?><ServerResponse><RESULT>{}</RESULT></ServerResponse>",
            if success { "True" } else { "False" }
        )
    }

    async fn mock_service(give: MockGive) -> (String, InventoryClient) {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let inventory = {
            let give = give.clone();
            axum::routing::post(move |request: axum::extract::Request| {
                let give = give.clone();
                async move {
                    let bytes = axum::body::to_bytes(request.into_body(), 1024 * 1024)
                        .await
                        .unwrap();
                    let body = String::from_utf8_lossy(&bytes).into_owned();
                    lock(&give.recorded).push(body.clone());
                    let reply = if body.contains("METHOD=GETITEM") {
                        lock(&give.item).clone().unwrap_or_default()
                    } else if body.contains("METHOD=GETFOLDERFORTYPE") {
                        lock(&give.typed).clone().unwrap_or_default()
                    } else if body.contains("METHOD=GETROOTFOLDER") {
                        lock(&give.root).clone().unwrap_or_default()
                    } else if body.contains("METHOD=ADDITEM") {
                        let mut adds = lock(&give.adds);
                        let success = if adds.is_empty() {
                            true
                        } else {
                            adds.remove(0)
                        };
                        result_reply(success)
                    } else {
                        result_reply(true)
                    };
                    (axum::http::StatusCode::OK, reply)
                }
            })
        };
        let app = axum::Router::new().route("/xinventory", inventory);
        tokio::spawn(async move {
            axum::serve(listener, app).await.unwrap();
        });
        let http = reqwest::Client::builder()
            .timeout(std::time::Duration::from_secs(5))
            .build()
            .unwrap();
        let client = InventoryClient::new(&base, http).unwrap();
        (base, client)
    }

    /// A plain give: read the sender's item, resolve the recipient's folder of
    /// the asset type, store the copy. The copy's owner is the recipient and
    /// its masks are the propagated ones the scene's replay compares.
    #[tokio::test]
    async fn a_plain_give_reads_resolves_and_stores_the_copy() {
        let give = MockGive::new();
        *lock(&give.item) = Some(item_reply(FULL));
        *lock(&give.typed) = Some(folder_reply(OBJECT_FOLDER));
        let (_base, client) = mock_service(give.clone()).await;
        let outcome = give_service(ITEM, SENDER, RECIPIENT, &client, true, false).await;
        assert_eq!(
            give.methods(),
            [
                "METHOD=GETITEM",
                "METHOD=GETFOLDERFORTYPE",
                "METHOD=ADDITEM"
            ],
            "the pin's order: the read, the folder, the store"
        );
        let stored = lock(&give.recorded)
            .iter()
            .find(|body| body.contains("METHOD=ADDITEM"))
            .cloned()
            .expect("the store");
        assert!(
            stored.contains(&format!("Owner={RECIPIENT}")),
            "the copy belongs to the recipient: {stored}"
        );
        assert!(
            stored.contains(&format!("Folder={OBJECT_FOLDER}")),
            "the copy lands in the type's folder: {stored}"
        );
        assert!(
            !stored.contains(&format!("ID={ITEM}")),
            "the stored id is the new one, not the source's: {stored}"
        );
        let GiveOutcome::Given(copy) = outcome else {
            panic!("a plain give stores a copy");
        };
        assert_eq!(copy.owner, RECIPIENT);
        assert_eq!(copy.folder, OBJECT_FOLDER);
        assert_eq!(copy.asset_id, ASSET);
        assert_eq!(copy.name, "Given Item");
        assert_eq!(copy.current_permissions, 532480);
        assert_eq!(copy.base_permissions, 532481);
        assert_eq!(copy.flags, 256);
        assert!(copy.group_id.is_nil() && !copy.group_owned);
        assert_eq!(copy.sale_price, 0);
        assert_eq!(copy.sale_type, 0);
    }

    /// A no-copy source is removed after the copy is stored, by the sender's
    /// own principal, and kept when permissions are bypassed.
    #[tokio::test]
    async fn a_no_copy_source_is_removed_after_the_store() {
        let give = MockGive::new();
        *lock(&give.item) = Some(item_reply(NO_COPY));
        *lock(&give.typed) = Some(folder_reply(OBJECT_FOLDER));
        let (_base, client) = mock_service(give.clone()).await;
        let outcome = give_service(ITEM, SENDER, RECIPIENT, &client, true, false).await;
        assert!(
            matches!(outcome, GiveOutcome::Given(_)),
            "the copy is still given"
        );
        assert_eq!(
            give.methods(),
            [
                "METHOD=GETITEM",
                "METHOD=GETFOLDERFORTYPE",
                "METHOD=ADDITEM",
                "METHOD=DELETEITEMS"
            ],
            "the removal follows the store"
        );
        let delete = lock(&give.recorded)
            .iter()
            .find(|body| body.contains("METHOD=DELETEITEMS"))
            .cloned()
            .expect("the removal");
        assert!(delete.contains(&format!("PRINCIPAL={SENDER}")), "{delete}");
        assert!(delete.contains(&format!("ITEMS[]={ITEM}")), "{delete}");

        let give = MockGive::new();
        *lock(&give.item) = Some(item_reply(NO_COPY));
        *lock(&give.typed) = Some(folder_reply(OBJECT_FOLDER));
        let (_base, client) = mock_service(give.clone()).await;
        let _ = give_service(ITEM, SENDER, RECIPIENT, &client, true, true).await;
        assert!(
            !give.methods().contains(&"METHOD=DELETEITEMS".to_owned()),
            "a bypass keeps the source"
        );
    }

    /// A missing item is the pin's null: the connector answers null and the
    /// sender is told the item was not found. No folder is read and nothing is
    /// stored.
    #[tokio::test]
    async fn a_missing_item_is_refused_without_another_call() {
        let give = MockGive::new();
        let (_base, client) = mock_service(give.clone()).await;
        let outcome = give_service(ITEM, SENDER, RECIPIENT, &client, true, false).await;
        assert_eq!(give.methods(), ["METHOD=GETITEM"]);
        let GiveOutcome::Refused(text) = &outcome else {
            panic!("the scene's own text: {outcome:?}");
        };
        assert_eq!(
            text,
            "Item not found: 00000000-0000-0000-0000-000000000040."
        );
    }

    /// A folder of the asset type the service does not have falls through to
    /// the recipient's root folder, and the copy lands there.
    #[tokio::test]
    async fn the_root_folder_takes_what_the_type_has_not() {
        let give = MockGive::new();
        *lock(&give.item) = Some(item_reply(FULL));
        *lock(&give.root) = Some(folder_reply(ROOT_FOLDER));
        let (_base, client) = mock_service(give.clone()).await;
        let outcome = give_service(ITEM, SENDER, RECIPIENT, &client, true, false).await;
        assert_eq!(
            give.methods(),
            [
                "METHOD=GETITEM",
                "METHOD=GETFOLDERFORTYPE",
                "METHOD=GETROOTFOLDER",
                "METHOD=ADDITEM"
            ]
        );
        let GiveOutcome::Given(copy) = outcome else {
            panic!("the root folder still gives");
        };
        assert_eq!(copy.folder, ROOT_FOLDER);
    }

    /// Neither lookup finds a folder: the scene's refusal, and no store.
    #[tokio::test]
    async fn no_folder_anywhere_is_the_scenes_refusal() {
        let give = MockGive::new();
        *lock(&give.item) = Some(item_reply(FULL));
        let (_base, client) = mock_service(give.clone()).await;
        let outcome = give_service(ITEM, SENDER, RECIPIENT, &client, true, false).await;
        assert_eq!(
            give.methods(),
            [
                "METHOD=GETITEM",
                "METHOD=GETFOLDERFORTYPE",
                "METHOD=GETROOTFOLDER"
            ]
        );
        let GiveOutcome::Refused(text) = &outcome else {
            panic!("{outcome:?}");
        };
        assert_eq!(text, "Can't find a folder to add the item to.");
    }

    /// A store the service refuses falls back to the type's folder and stores
    /// again, and the answer is still a copy: the pin discards
    /// `AddInventoryItem`'s boolean (1431).
    #[tokio::test]
    async fn a_refused_store_falls_back_and_still_gives() {
        let give = MockGive::new();
        *lock(&give.item) = Some(item_reply(FULL));
        *lock(&give.typed) = Some(folder_reply(OBJECT_FOLDER));
        *lock(&give.adds) = vec![false, true];
        let (_base, client) = mock_service(give.clone()).await;
        let outcome = give_service(ITEM, SENDER, RECIPIENT, &client, true, false).await;
        assert_eq!(
            give.methods(),
            [
                "METHOD=GETITEM",
                "METHOD=GETFOLDERFORTYPE",
                "METHOD=ADDITEM",
                "METHOD=GETFOLDERFORTYPE",
                "METHOD=ADDITEM"
            ],
            "the fallback resolves the folder again and stores again"
        );
        assert!(matches!(outcome, GiveOutcome::Given(_)), "{outcome:?}");
    }

    /// A store the service refuses twice still removes a no-copy source. The
    /// pin discards `AddInventoryItem`'s boolean at 1431 and then runs the
    /// removal at 1433-1440 whatever the store answered, so gating the removal
    /// on a successful store would diverge from it and would keep an item the
    /// pin destroys. `fixtures/give/cases.json` now carries the combination as
    /// `folder-add-fails-no-copy` (TB325), which records the pin deleting the
    /// source over a store that refused twice; this test drives the same
    /// combination through the worker's own HTTP path.
    #[tokio::test]
    async fn a_refused_store_still_removes_a_no_copy_source() {
        let give = MockGive::new();
        *lock(&give.item) = Some(item_reply(NO_COPY));
        *lock(&give.typed) = Some(folder_reply(OBJECT_FOLDER));
        *lock(&give.adds) = vec![false, false];
        let (_base, client) = mock_service(give.clone()).await;
        let outcome = give_service(ITEM, SENDER, RECIPIENT, &client, true, false).await;
        assert_eq!(
            give.methods(),
            [
                "METHOD=GETITEM",
                "METHOD=GETFOLDERFORTYPE",
                "METHOD=ADDITEM",
                "METHOD=GETFOLDERFORTYPE",
                "METHOD=ADDITEM",
                "METHOD=DELETEITEMS"
            ],
            "the removal runs after both refused stores"
        );
        assert!(matches!(outcome, GiveOutcome::Given(_)), "{outcome:?}");
        let delete = lock(&give.recorded)
            .iter()
            .find(|body| body.contains("METHOD=DELETEITEMS"))
            .cloned()
            .expect("the removal");
        assert!(delete.contains(&format!("PRINCIPAL={SENDER}")), "{delete}");
        assert!(delete.contains(&format!("ITEMS[]={ITEM}")), "{delete}");
    }
}
