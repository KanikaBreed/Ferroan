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
//   Source/OpenSim.Region.CoreModules/Avatar/Inventory/Transfer/InventoryTransferModule.cs
//     (the InventoryOffered arm 161-271, and OnNewClient 125-129)
//   Source/OpenSim.Region.Framework/Scenes/Scene.Inventory.cs
//     (GiveInventoryItem 1188-1191 and 1206-1444, AddInventoryItem 614-672)
//   Source/OpenSim.Region.ClientStack.LindenUDP/LLClientView.cs
//     (SendInstantMessage 1167-1256, SendBulkUpdateInventoryItem 2855-2859)
//   Source/OpenSim.Region.ClientStack.LindenCaps/EventQueue/EventQueueGetHandlers.cs
//     (SendBulkUpdateInventoryItem 466-516)
//   OpenSim-NGC/OpenSim-Tranquillity @ 7dbaf74dd6d4c520d31875b7e37a31fade29323a
// Ferroan changes: Copyright (c) 2026 Ferroan contributors,
// SPDX-License-Identifier: MIT

//! One inventory item given to a recipient in the region (Q625, P5.32).
//!
//! A viewer offers an item with an `ImprovedInstantMessage` whose dialog is
//! `InventoryOffered` (4) and whose binary bucket is the asset type byte
//! followed by the 16 bytes of the item id. The module reads the bucket,
//! refuses a link, asks the scene for a copy of the item into the recipient's
//! inventory, tells the recipient's viewer with a bulk inventory update, and
//! then sends the recipient the same instant message with a rewritten bucket
//! and session id naming that copy. The copy is in the recipient's inventory
//! before the message goes out, so it is not lost when they are offline.
//!
//! This module holds the decisions and the two encodings. The inventory
//! service calls are the region's give worker's (`give_drive.rs`), because the
//! frame thread does no I/O: [`plan_offer`] is pure, [`copy_item`] is pure
//! once the worker has the item, and [`bulk_update_element`] and
//! [`instant_message`] turn the result into the bytes the recipient's viewer
//! reads.
//!
//! The folder branch of the same arm (178-215, `GiveInventoryFolder`) is
//! P5.33 (Q626) and is not here: a folder bucket plans [`Offer::Folder`] and
//! this row sends nothing for it. A recipient outside the region needs the
//! region instant-message sender (P4.30, P5.35); this row logs and sends
//! nothing, as the pin does when it has no transfer module.

use ferroan_diag::{
    Action, Hit, IM_VIEWER_MESSAGE_BYTES, IM_VIEWER_NAME_BYTES, INVENTORY_GIVE_ELEMENT_TEXT, Kind,
    hit,
};
use ferroan_protocol::msgs::ImprovedInstantMessage;
use ferroan_protocol::msgs::improved_instant_message::{AgentData, MessageBlock};
use ferroan_types::{
    PERM_COPY, PERM_EXPORT, PERM_FOLDED_EXPORT, PERM_FOLDED_MASK, PERM_FOLDING_SHIFT, PERM_MODIFY,
    PERM_MOVE, PERM_TRANSFER,
};
use uuid::Uuid;

/// `InstantMessageDialog.InventoryOffered`, read from the OpenMetaverse build
/// Tranquillity ships (`fixtures/give/cases.json`, the `enums` block).
pub const DIALOG_INVENTORY_OFFERED: u8 = 4;

/// `im.binaryBucket.Length < 17` (163): a shorter bucket returns and sends
/// nothing.
pub const BUCKET_MIN: usize = 17;

/// The rewritten bucket `im.binaryBucket = new byte[17]` (250-252) holds: the
/// asset type byte and the copy id.
pub const BUCKET_REWRITTEN: usize = 17;

/// `AssetType.Folder`.
pub const ASSET_TYPE_FOLDER: i8 = 8;
/// `AssetType.Link`.
pub const ASSET_TYPE_LINK: i8 = 24;
/// `AssetType.LinkFolder`.
pub const ASSET_TYPE_LINK_FOLDER: i8 = 25;

/// The module's own refusal, `SendAgentAlertMessage` at 174.
pub const REFUSE_LINK: &str = "Can't give a link. Nothing given.";
/// The module's own refusal, at 221.
pub const REFUSE_NO_ITEM: &str = "Can't find item to give. Nothing given.";
/// `CanTransferUserInventory`'s refusal, `Scene.Inventory.cs` 1213.
pub const REFUSE_NOT_ALLOWED: &str = "Not allowed to transfer this item.";
/// `Scene.Inventory.cs` 1228.
pub const REFUSE_LINKS: &str = "inventory links not supported.";
/// `Scene.Inventory.cs` 1237.
pub const REFUSE_OWNER: &str = "Sender did not match item owner.";
/// `Scene.Inventory.cs` 1248.
pub const REFUSE_TRANSFER: &str = "Item doesn't have the Transfer permission.";
/// `Scene.Inventory.cs` 1418.
pub const REFUSE_NO_FOLDER: &str = "Can't find a folder to add the item to.";

/// `string.Format("Item not found: {0}.", itemId)` (`Scene.Inventory.cs`
/// 1222): the uuid's hyphenated text, as `UUID.ToString()` writes it.
pub fn refuse_item_not_found(item_id: Uuid) -> String {
    format!("Item not found: {item_id}.")
}

/// `FolderType`'s defined members, as the `sbyte` an `AssetType` casts to.
/// `Enum.IsDefined(typeof(FolderType), (sbyte)item.AssetType)` (1401) admits
/// only these, and a type outside the set skips the folder lookup and goes
/// straight to the root.
const FOLDER_TYPES: [i8; 31] = [
    0, 1, 2, 3, 5, 6, 7, 8, 10, 13, 14, 15, 16, 20, 21, 23, 26, 45, 46, 47, 48, 49, 50, 51, 52, 53,
    54, 56, 57, 100, -1,
];

/// Whether `Scene.Inventory.cs` 1401 asks for a folder of this asset type.
pub fn folder_type_defined(asset_type: i8) -> bool {
    FOLDER_TYPES.contains(&asset_type)
}

/// What the module's `InventoryOffered` arm decides before it reads the
/// inventory service (161-244).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Offer {
    /// `im.binaryBucket.Length < 17` (163-164): the module returns. Nothing
    /// is sent and nothing is copied.
    Short,
    /// A link or a link folder asset type (172-176): the alert, nothing
    /// copied.
    Link,
    /// A folder asset type (178-215). P5.33 (Q626) owns that branch; this row
    /// sends nothing for it.
    Folder,
    /// A zero item id (219-223): the alert, nothing copied.
    ZeroItem,
    /// An item, with the id the bucket names at offset 1.
    Item(Uuid),
}

/// The bucket's decision, `InventoryTransferModule.cs` 163-223.
///
/// `(AssetType)im.binaryBucket[0]` casts the byte to the `sbyte`-backed enum,
/// so a byte above 127 reads as a negative type and matches none of the three
/// the arm names.
pub fn plan_offer(bucket: &[u8]) -> Offer {
    if bucket.len() < BUCKET_MIN {
        return Offer::Short;
    }
    let asset_type = bucket[0] as i8;
    if asset_type == ASSET_TYPE_LINK || asset_type == ASSET_TYPE_LINK_FOLDER {
        return Offer::Link;
    }
    if asset_type == ASSET_TYPE_FOLDER {
        return Offer::Folder;
    }
    // `new UUID(im.binaryBucket, 1)` reads the sixteen bytes at offset 1, in
    // the hyphenated text's own order.
    let mut raw = [0u8; 16];
    raw.copy_from_slice(&bucket[1..BUCKET_MIN]);
    let item_id = Uuid::from_bytes(raw);
    if item_id.is_nil() {
        Offer::ZeroItem
    } else {
        Offer::Item(item_id)
    }
}

/// The item `GiveInventoryItem` reads (`Scene.Inventory.cs` 1217-1268): the
/// fields the copy carries over and the five masks it propagates.
///
/// The source's own creation date is not one of them. The copy is a
/// `new InventoryItemBase` object initialiser (1254-1268) that never assigns
/// `CreationDate`, so it keeps the field initialiser's value, `(int)(DateTime.UtcNow
/// - new DateTime(1970, 1, 1)).TotalSeconds` (`InventoryItemBase.cs` 391) — the second the copy was
/// built. `fixtures/give/cases.json` records `creationDateIsNow` true and
/// `creationDateFromSource` false for every giving case, which is what pins
/// that reading; [`CopyInput::creation_date`] is the worker's stamp.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GiveSource {
    pub asset_id: Uuid,
    pub name: String,
    pub description: String,
    /// `item.AssetType`, as the service stores it.
    pub asset_type: i32,
    /// `item.InvType`.
    pub inv_type: i32,
    pub current_permissions: u32,
    pub next_permissions: u32,
    pub everyone_permissions: u32,
    pub base_permissions: u32,
    pub group_permissions: u32,
    pub flags: u32,
    pub creator_id: String,
    pub creator_data: String,
    pub owner: Uuid,
}

/// The copy `GiveInventoryItem` writes (1254-1268) and the service stores.
/// `folder` is the zero uuid until the worker resolves it, and `group_id`,
/// `group_owned`, `sale_price` and `sale_type` are the cleared values of
/// 1424-1427.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GiveCopy {
    pub id: Uuid,
    pub owner: Uuid,
    pub asset_id: Uuid,
    pub name: String,
    pub description: String,
    pub asset_type: i32,
    pub inv_type: i32,
    pub folder: Uuid,
    pub flags: u32,
    pub creator_id: String,
    pub creator_data: String,
    pub base_permissions: u32,
    pub current_permissions: u32,
    pub next_permissions: u32,
    pub everyone_permissions: u32,
    pub group_permissions: u32,
    pub group_id: Uuid,
    pub group_owned: bool,
    pub sale_price: i32,
    /// `InventoryItemBase.SaleType` is a `byte` (`InventoryItemBase.cs` 345).
    pub sale_type: u8,
    pub creation_date: i32,
}

/// `Permissions.PropagatePermissions() && recipient != senderId` (1270).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CopyInput {
    pub recipient: Uuid,
    pub sender: Uuid,
    /// `recipientFolderId`, zero for this row: the module calls the four
    /// argument overload (1188-1191).
    pub folder: Uuid,
    pub propagate: bool,
    pub bypass: bool,
    /// The new id, `UUID.Random()` (1259). The worker draws it so a refused
    /// copy never consumes one.
    pub id: Uuid,
    /// The copy's creation date, the unix second the worker built it at —
    /// `InventoryItemBase.cs` 391's field initialiser, which the object
    /// initialiser at 1254-1268 never overwrites.
    pub creation_date: i32,
}

/// The checks of 1211-1251 and the masks of 1270-1396, with the sale and
/// group fields of 1424-1427. The folder is left as [`CopyInput::folder`];
/// the worker resolves it and then stores the copy.
///
/// `Err(text)` is one of the refusal strings the module alerts to the sender.
pub fn copy_item(item: &GiveSource, input: &CopyInput) -> Result<GiveCopy, String> {
    // 1211: CanTransferUserInventory. No module on a stock region subscribes
    // OnTransferUserInventory (only the Hypergrid inventory access module
    // does), so the check admits; Ferroan has no Hypergrid module either.
    // 1217-1224 and 1232-1239 are the worker's: it holds the item and the
    // sender.
    // 1226: `item.AssetType == (int)AssetType.Link || item.AssetType ==
    // (int)AssetType.LinkFolder`. The item's own `int` against the enum's, with
    // no cast of the item's value, so the comparison is over the whole `i32` and
    // an asset type outside the enum's range — the service's column is an int and
    // nothing validates it — is copied rather than refused. Narrowing to `i8`
    // belongs only where the pin casts: `(sbyte)item.AssetType` at 1401 for the
    // folder type and at `EventQueueGetHandlers.cs` 501 and 507 for the element's
    // Type and its CRC, which [`bulk_update_element`] does below.
    if item.asset_type == i32::from(ASSET_TYPE_LINK)
        || item.asset_type == i32::from(ASSET_TYPE_LINK_FOLDER)
    {
        return Err(REFUSE_LINKS.to_owned());
    }
    if item.owner != input.sender {
        return Err(REFUSE_OWNER.to_owned());
    }
    if !input.bypass && item.current_permissions & PERM_TRANSFER == 0 {
        return Err(REFUSE_TRANSFER.to_owned());
    }

    let mut copy = GiveCopy {
        id: input.id,
        owner: input.recipient,
        asset_id: item.asset_id,
        name: item.name.clone(),
        description: item.description.clone(),
        asset_type: item.asset_type,
        inv_type: item.inv_type,
        folder: input.folder,
        flags: item.flags,
        creator_id: item.creator_id.clone(),
        creator_data: item.creator_data.clone(),
        base_permissions: 0,
        current_permissions: 0,
        next_permissions: 0,
        everyone_permissions: 0,
        group_permissions: 0,
        group_id: Uuid::nil(),
        group_owned: false,
        sale_price: 0,
        sale_type: 0,
        creation_date: input.creation_date,
    };

    if input.propagate && input.recipient != input.sender {
        // 1286-1289: the bits the mask does not touch.
        let perms_mask = !(PERM_COPY | PERM_TRANSFER | PERM_MODIFY | PERM_EXPORT);
        // 1293-1296: the next perms reduced to the three relevant bits.
        let mut next_perms =
            perms_mask | (item.next_permissions & (PERM_COPY | PERM_TRANSFER | PERM_MODIFY));
        // 1304-1305: no mod, no copy, no trans is an error or a messed up
        // item; assume transfer, as SL does.
        if next_perms == perms_mask {
            next_perms |= PERM_TRANSFER;
        }
        // 1315-1317.
        let mut base_perms = item.base_permissions | PERM_MOVE;
        let mut owner_perms = item.current_permissions;
        // 1339-1361: an object whose folded perms are set takes the folded
        // mask, and a mod root stays mod.
        let mut folded = (item.current_permissions & PERM_FOLDED_MASK) << PERM_FOLDING_SHIFT;
        if folded != 0 && item.inv_type == crate::take::INV_TYPE_OBJECT {
            folded |= perms_mask;
            let is_root_mod = item.current_permissions & PERM_MODIFY != 0;
            owner_perms &= folded;
            base_perms &= folded;
            if is_root_mod {
                owner_perms |= PERM_MODIFY;
                base_perms |= PERM_MODIFY;
            }
        }
        // 1364-1367.
        owner_perms &= next_perms;
        base_perms &= next_perms;
        base_perms &= !PERM_FOLDED_MASK;
        base_perms |= ((base_perms >> PERM_FOLDING_SHIFT) & 7)
            | if base_perms & PERM_EXPORT != 0 {
                PERM_FOLDED_EXPORT
            } else {
                0
            };
        copy.base_permissions = base_perms;
        copy.current_permissions = owner_perms;
        // 1372-1376: the slam bit is set and the five overwrite options are
        // cleared, so a recipient who changes them before rezzing is not
        // overridden. `ObjectSlamPerm` is the bit the element carries; nothing
        // mirrors it beside that.
        copy.flags |= crate::take::ITEM_FLAG_SLAM_PERM;
        copy.flags &= !OVERWRITE_FLAGS;
        // 1378-1387.
        copy.next_permissions = item.next_permissions;
        copy.everyone_permissions = item.everyone_permissions & next_perms;
        copy.group_permissions = 0;
    } else {
        // 1391-1395.
        copy.current_permissions = item.current_permissions;
        copy.next_permissions = item.next_permissions;
        copy.everyone_permissions = item.everyone_permissions & item.next_permissions;
        copy.group_permissions = item.group_permissions & item.next_permissions;
        copy.base_permissions = item.base_permissions;
    }

    // 1424-1427.
    copy.group_id = Uuid::nil();
    copy.group_owned = false;
    copy.sale_price = 0;
    copy.sale_type = 0;
    Ok(copy)
}

/// `InventoryItemFlags.ObjectOverwriteBase | ObjectOverwriteOwner |
/// ObjectOverwriteGroup | ObjectOverwriteEveryone |
/// ObjectOverwriteNextOwner` (1376): 65536 | 131072 | 262144 | 524288 |
/// 1048576, each read from the pin's own enum in `fixtures/give/cases.json`'s
/// `enums.inventoryItemFlags` block.
const OVERWRITE_FLAGS: u32 = 0x001f_0000;

/// Whether `GiveInventoryItem` removes the source after the copy is stored
/// (1433-1440): a source whose current permissions lack `Copy`, and
/// permissions not bypassed. The pin reads the **source** item's masks, not
/// the copy's, and deletes by the sender's own principal.
pub fn removes_source(item: &GiveSource, bypass: bool) -> bool {
    !bypass && item.current_permissions & PERM_COPY == 0
}

/// `EventQueueGetHandlers.cs` 477's raw folder element. The pin appends a
/// literal here instead of the encoder's own calls, so the spaces before its
/// two closing brackets and its `-1` type are part of what the recipient's
/// viewer reads, and the zero folder id is written out in full — which is not
/// what [`uuid_element`] writes for a nil id. `fixtures/give/cases.json`'s
/// recorded element carries it verbatim.
const FOLDER_DATA_ELEMENT: &str = concat!(
    "<key>FolderData</key><array><map>",
    "<key>FolderID</key><uuid>00000000-0000-0000-0000-000000000000</uuid>",
    "<key>Name</key><string></string>",
    "<key>ParentID</key><uuid>00000000-0000-0000-0000-000000000000</uuid >",
    "<key>Type</key ><integer>-1</integer>",
    "</map ></array>",
);

/// `SendBulkUpdateInventoryItem` (`EventQueueGetHandlers.cs` 466-516): the
/// element the recipient's viewer is queued, byte for byte as the pin writes
/// it. `agent` is the recipient's own agent id, because
/// `LLClientView.SendBulkUpdateInventoryItem` (2855-2859) hands the item to the
/// queue with `m_agentId` — the viewer this packet belongs to — and a null
/// transaction id, which 474 replaces with `UUID.Random()`. The envelope is
/// `StartEvent` (48-56) and `EndEventToBytes` (68-73), two closed maps.
///
/// The element is appended text and never parsed or re-encoded, but its two
/// text fields are escaped by the encoder ([`escaped`]) and cut by the holder
/// ([`element_text`]); the item keeps the full text, and so does the copy the
/// service stores.
pub fn bulk_update_element(agent: Uuid, transaction: Uuid, copy: &GiveCopy) -> String {
    let creator = creator_uuid(&copy.creator_id);
    let crc = crate::create_update::inventory_crc(
        copy.inv_type as i8,
        copy.asset_type as i8,
        copy.asset_id,
        copy.group_id,
        copy.owner,
        creator,
        copy.id,
        copy.folder,
        crate::create_update::BULK_FULL_MASK_PERMISSIONS,
    );
    let mut element = String::new();
    element.push_str("<map><key>message</key><string>BulkUpdateInventory</string>");
    element.push_str("<key>body</key><map>");
    element.push_str("<key>AgentData</key><array><map>");
    element.push_str(&uuid_element("AgentID", agent));
    element.push_str(&uuid_element("TransactionID", transaction));
    element.push_str("</map></array>");
    element.push_str(FOLDER_DATA_ELEMENT);
    element.push_str("<key>ItemData</key><array><map>");
    element.push_str(&uuid_element("ItemID", copy.id));
    element.push_str(&uuid_element("AssetID", copy.asset_id));
    element.push_str(&uuid_element("CreatorID", creator));
    element.push_str(&binary_element("BaseMask", copy.base_permissions));
    element.push_str(&integer_element(
        "CreationDate",
        i64::from(copy.creation_date),
    ));
    element.push_str(&string_element(
        "Description",
        &element_text(&copy.description),
    ));
    element.push_str(&binary_element("EveryoneMask", copy.everyone_permissions));
    element.push_str(&uuid_element("FolderID", copy.folder));
    element.push_str(&integer_element("InvType", i64::from(copy.inv_type as i8)));
    element.push_str(&string_element("Name", &element_text(&copy.name)));
    element.push_str(&binary_element("NextOwnerMask", copy.next_permissions));
    element.push_str(&uuid_element("GroupID", copy.group_id));
    element.push_str(&binary_element("GroupMask", copy.group_permissions));
    element.push_str(&boolean_element("GroupOwned", copy.group_owned));
    element.push_str(&uuid_element("OwnerID", copy.owner));
    element.push_str(&binary_element("OwnerMask", copy.current_permissions));
    element.push_str(&integer_element("SalePrice", i64::from(copy.sale_price)));
    element.push_str(&integer_element("SaleType", i64::from(copy.sale_type)));
    element.push_str(&integer_element("Type", i64::from(copy.asset_type as i8)));
    element.push_str(&binary_element("CallbackID", 0));
    element.push_str(&binary_element(
        "Flags",
        copy.flags & crate::create_update::WIRE_FLAGS_MASK,
    ));
    element.push_str(&binary_element("CRC", crc));
    element.push_str("</map></array></map></map>");
    element
}

/// `item.CreatorIdAsUuid` (`InventoryItemBase.cs` 95-104): `UUID.TryParse` of
/// the creator id text, which leaves the zero uuid when the text does not
/// parse. The inventory client keeps the same text the service stored.
///
/// `viewer_environment::parse_uuid` is that `TryParse`, and it is used rather
/// than `Uuid::parse_str` because the two do not accept the same strings. The
/// pinned `OpenMetaverse.Types` was probed over 22 candidate texts: it takes
/// the hyphenated and the 32-digit form, in either case, with spaces trimmed
/// from either end, and refuses braces, a `urn:uuid:` prefix, a tab, a
/// 33- or 35-character run and a non-hex digit — `UUID.Zero` for each.
/// `Uuid::parse_str` alone takes the braced and `urn:uuid:`-wrapped hyphenated
/// form — the one place the two part, the compact forms being refused by both —
/// and the creator id is text the service supplies (`crates/ferroan-region/src/inventory.rs`
/// 423 reads the `CreatorId` field), so the difference is reachable and lands
/// in the element's `CreatorID` field and in the CRC over it.
fn creator_uuid(creator_id: &str) -> Uuid {
    crate::viewer_environment::parse_uuid(creator_id).unwrap_or_default()
}

/// `LLSDxmlEncode2.AddElem(string, UUID, osUTF8)`: a nil id writes an empty
/// element and any other writes its hyphenated text. The recording carries
/// both — `GroupID` as `<uuid />` and `OwnerID` in full.
fn uuid_element(name: &str, id: Uuid) -> String {
    if id.is_nil() {
        format!("<key>{name}</key><uuid />")
    } else {
        format!("<key>{name}</key><uuid>{id}</uuid>")
    }
}

/// `AddElem(string, uint, osUTF8)`: four bytes, most significant first, in
/// base64. `CallbackID` at zero is `AAAAAA==`, four zero bytes and not one, and
/// the recorded `CRC` is its own value's four bytes.
fn binary_element(name: &str, value: u32) -> String {
    use base64::{Engine as _, engine::general_purpose::STANDARD};
    format!(
        "<key>{name}</key><binary>{}</binary>",
        STANDARD.encode(value.to_be_bytes())
    )
}

/// `AddElem` over the integer overloads (`int` for `CreationDate` and
/// `SalePrice`, `byte` for `SaleType`, `sbyte` for `InvType` and `Type`): zero
/// writes an empty element and any other value its decimal text. The recording
/// carries both — `SalePrice` and `SaleType` as `<integer />` and `Type` as
/// `<integer>6</integer>`. A negative `Type` or `InvType` is reachable and is
/// written as C# writes it: the digits of the negative number. The item's type
/// arrives as an `int` nothing validates and the element narrows it with an
/// `as i8` cast, so a type whose low byte has its high bit set narrows to a
/// negative sbyte; `given-negative-type` offers 255 and the pin's own element
/// records `<integer>-1</integer>`, which is the case that keeps this honest.
fn integer_element(name: &str, value: i64) -> String {
    if value == 0 {
        format!("<key>{name}</key><integer />")
    } else {
        format!("<key>{name}</key><integer>{value}</integer>")
    }
}

/// `AddElem(string, bool, osUTF8)`. `GroupOwned` is always false here — 1425
/// clears it before the element is built — so the recording carries only the
/// zero form, `<boolean>0</boolean>`.
fn boolean_element(name: &str, value: bool) -> String {
    format!(
        "<key>{name}</key><boolean>{}</boolean>",
        if value { 1 } else { 0 }
    )
}

/// `AddElem(string, string, osUTF8)`, and the two `osUTF8` holders passed as
/// the value. The text is escaped by the encoder, and the cut of
/// [`element_text`] happens before the escaping, so a character that would
/// widen past the maximum is gone before `&amp;` is written for it.
fn string_element(name: &str, text: &str) -> String {
    format!("<key>{name}</key><string>{}</string>", escaped(text))
}

/// The five XML pre-defined entities and nothing else.
/// `fixtures/give/cases.json`'s `given-xml-text` and `given-escape-text`
/// record `&`, `<`, `>`, `"` and `'` replaced, and a tab, a line feed, a
/// carriage return, the control character U+0001 and a CDATA end written as
/// they are — `]]>` becomes `]]&gt;`, the `]]` untouched. A raw carriage
/// return and a raw control byte are not valid XML and are not repaired here,
/// because the pin hands them to the viewer as they are.
fn escaped(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for ch in text.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            _ => out.push(ch),
        }
    }
    out
}

/// `new osUTF8(item.Name, 255)` and `new osUTF8(item.Description, 255)`
/// (478-479): the text cut to 255 bytes of UTF-8 and no further, with no
/// terminator. A character that does not fit ends the cut, so a two-byte
/// character leaves 254 bytes and a three-byte one leaves exactly 255
/// (`fixtures/give/cases.json`, `given-wide-name`). `given-mixed-name` puts a
/// three-byte character after 127 two-byte ones and a run of one-byte ones
/// behind it, and the recording stops at 254: the cut ends at the character
/// that does not fit and does not carry on to a narrower one.
fn element_text(text: &str) -> String {
    if text.len() <= ELEMENT_TEXT_MAX {
        return text.to_owned();
    }
    let mut out = String::with_capacity(ELEMENT_TEXT_MAX);
    for ch in text.chars() {
        let mut buf = [0u8; 4];
        let encoded = ch.encode_utf8(&mut buf);
        if out.len() + encoded.len() > ELEMENT_TEXT_MAX {
            hit(&Hit {
                id: INVENTORY_GIVE_ELEMENT_TEXT,
                kind: Kind::Hard,
                configured: ELEMENT_TEXT_MAX as u64,
                observed: u64::try_from(text.len()).unwrap_or(u64::MAX),
                action: Action::Truncate,
                route: "give",
                agent_id: None,
            });
            break;
        }
        out.push_str(encoded);
    }
    out
}

/// `new osUTF8(text, 255)`'s byte maximum (477-478).
const ELEMENT_TEXT_MAX: usize = 255;

/// One admitted offer, as the region's give worker takes it.
#[derive(Clone, Debug)]
pub struct GiveJob {
    pub offer: InventoryOffer,
    /// `(AssetType)im.binaryBucket[0]` — the byte the packet carried, which
    /// 251 writes back into the rewritten bucket. The frame reads it where
    /// [`plan_offer`] has admitted the bucket, so it is always at least
    /// [`BUCKET_REWRITTEN`] bytes long there, and [`instant_message`] takes the
    /// byte from here rather than from the bucket, which the offer does not
    /// carry.
    pub asset_type: u8,
    /// The id the bucket names, which the worker reads from the service.
    pub item_id: Uuid,
    /// `GridInstantMessage`'s `addTimestamp` stamp, the unix second the frame
    /// took when it admitted the offer (`GridInstantMessage.cs` 101-102). The
    /// packet's own `MessageBlock.Timestamp` is never read, so this is the only
    /// timestamp the recipient's message carries.
    pub timestamp: u32,
}

/// The worker's answer, posted back to the frame.
#[derive(Clone, Debug)]
pub enum GiveOutcome {
    /// A refusal text the module alerts to the sender (232-236).
    Refused(String),
    /// The copy the service stored, with the folder it landed in.
    Given(GiveCopy),
}

/// The packet-derived half of [`InventoryOffer`], as the circuit decoded it.
///
/// The frame adds the three fields a viewer's packet cannot carry: the
/// authenticated agent the circuit already checked, and the region's own
/// `ParentEstateID` and `RegionID`. The packet's `MessageBlock` also carries
/// both of those, and the pin never reads them — `HandlerImprovedInstantMessage`
/// builds the message from the scene (`LLClientView.cs` 9135-9147) — so they
/// are not here either.
///
/// `bucket` is the packet's `BinaryBucket` as decoded. Its size is bounded by
/// `MAX_ZERO_EXPANSION`, the 256 KiB cap `ferroan-protocol` puts on a decoded
/// packet, and not by the 4096-byte datagram bound: `parse_packet` checks the
/// datagram's own length and then expands zero runs, so one 4096-byte packet can
/// decode to sixty-four times that and any field inside it can be that large.
/// This row reads at most [`BUCKET_MIN`] bytes of it; the folder branch of the
/// same arm (P5.33, Q626) walks the rest, so nothing here cuts it shorter.
#[derive(Clone, Debug)]
pub struct OfferPacket {
    pub recipient: Uuid,
    pub from_name: String,
    pub message: String,
    pub position: [f32; 3],
    pub from_group: bool,
    pub bucket: Vec<u8>,
}

/// What the frame planned from the bucket, and the offer the worker answers.
///
/// Three fields the packet carries are dropped, because the pin drops them too.
/// `MessageBlock.ID` is the viewer's own session id, and
/// `InventoryTransferModule.cs` 243 replaces `im.imSessionID` with the copy's
/// before anything reads it. `MessageBlock.Offline` is a boolean the module
/// overwrites with 0 at 256 and 262 in both branches. `MessageBlock.Timestamp`
/// is never read: `HandlerImprovedInstantMessage` builds the message with
/// `addTimestamp` true (`LLClientView.cs` 9135-9148), so
/// `GridInstantMessage.cs` 101-102 stamps it with the current second —
/// [`GiveJob::timestamp`], which the frame takes when it admits the offer.
///
/// A fourth, the packet's `BinaryBucket`, is dropped for a different reason:
/// the frame reads it on the frame thread and nowhere else. `plan_offer`
/// decides from it there, and [`GiveJob::asset_type`] and [`GiveJob::item_id`]
/// record what the decision was, so nothing downstream reads the bucket —
/// `instant_message` rebuilds it from the copy's id and the asset type at
/// 251-252. An offer then waits in a queue bounded by `crate::frame::GIVE_JOBS`,
/// sixteen jobs, and a decoded packet can carry up to 256 KiB, so keeping a
/// field no reader has would keep up to a whole packet per queued offer for
/// nothing. [`OfferPacket`] holds the bucket for the frame thread's own use.
#[derive(Clone, Debug)]
pub struct InventoryOffer {
    /// The circuit's authenticated agent. `HandlerImprovedInstantMessage`
    /// (`LLClientView.cs` 9126-9149) builds the message from the packet's own
    /// `AgentData.AgentID`, and the circuit's `NeedValidateIDs` check has
    /// already refused a packet whose id is not the session's, so the two are
    /// one value here.
    pub sender: Uuid,
    pub recipient: Uuid,
    pub from_name: String,
    pub message: String,
    pub position: [f32; 3],
    pub from_group: bool,
}

/// `SendInstantMessage` (1167-1256) for the recipient: the message the module
/// rewrote at 243-257, with the session id and the bucket naming the copy.
///
/// `region_id` and `parent_estate_id` are the region's own, which the pin's
/// `GridInstantMessage` constructor reads off the scene (96-99). The frame
/// hands them over when it builds the message, not when it admits the offer:
/// the two cannot change between, and the frame thread that admits an offer
/// does not hold the scene's copy.
///
/// `EstateSettings.m_ParentEstateID`'s field initialiser
/// (`EstateSettings.cs` 80): 1. Nothing on the region side assigns it — no
/// estate read carries a parent column, and no module writes the field — so a
/// stock region's outgoing instant message carries 1 and not 0. Ferroan's
/// estate access (`EstateAccess`) carries no parent id either, so this is the
/// value the frame installs and the only one it can.
pub const DEFAULT_PARENT_ESTATE_ID: u32 = 1;

/// `im.imSessionID == UUID.Zero` is not reachable here — the module has just
/// assigned the copy id — so the written session id is always the copy's.
///
/// The rewritten bucket's first byte is [`GiveJob::asset_type`], read at the
/// gate, so no caller can hand this function a bucket too short to index on
/// the frame thread.
pub fn instant_message(
    job: &GiveJob,
    copy: &GiveCopy,
    region_id: Uuid,
    parent_estate_id: u32,
) -> ImprovedInstantMessage {
    let offer = &job.offer;
    let mut bucket = vec![0u8; BUCKET_REWRITTEN];
    // 251: `(byte)assetType`, the byte the packet carried back.
    bucket[0] = job.asset_type;
    // 252: `copyID.ToBytes(im.binaryBucket, 1)`.
    bucket[1..].copy_from_slice(copy.id.as_bytes());

    ImprovedInstantMessage {
        agent_data: AgentData {
            agent_id: offer.sender,
            // `LLClientView.cs` 1183: `UUID.Zero.ToBytes(data, 26)`, the session id of the
            // agent block is always zero on this packet.
            session_id: Uuid::nil(),
        },
        message_block: MessageBlock {
            from_group: offer.from_group,
            to_agent_id: offer.recipient,
            parent_estate_id,
            region_id,
            position: glam::Vec3::from(offer.position),
            // 256 and 262: the module writes 0 in both branches, so a message
            // the viewer marked offline still arrives as online.
            offline: 0,
            dialog: DIALOG_INVENTORY_OFFERED,
            id: copy.id,
            timestamp: job.timestamp,
            from_agent_name: text_field(&offer.from_name, NAME_MAX, IM_VIEWER_NAME_BYTES),
            message: text_field(&offer.message, MESSAGE_MAX, IM_VIEWER_MESSAGE_BYTES),
            binary_bucket: bucket,
        },
        estate_block: Default::default(),
        omitted_trailing_blocks: 0,
    }
}

/// `Util.osUTF8Getbytes` destination for the sender name, terminator
/// included (`LLClientView.cs` 1206).
const NAME_MAX: usize = 255;
/// The same for the message, at 1024 (1211).
const MESSAGE_MAX: usize = 1024;

/// `Util.osUTF8Getbytes(text, dst, max, true)`: the text cut to `max - 1` bytes
/// of UTF-8, a character that does not fit ending the cut, and one NUL appended
/// to a non-empty field whose last written byte is not already a NUL. The
/// length the packet carries counts that NUL, and an empty text writes nothing
/// at all.
///
/// The two call sites are `LLClientView.cs` 1206 (name, 255) and 1211
/// (message, 1024). Both take the position overload (`Util.cs` 2974), which
/// returns 0 for an empty source and otherwise reaches the `char*` body at
/// 2991-3070 through the plain overload at 2958; `dstlen = maxdstlen - 1` at
/// 2993 is the `max - 1` above and 3063-3067 the terminator rule.
/// `fixtures/give/cases.json`'s `text` block records what that body returns for
/// eleven inputs at both destinations, and
/// `replay::the_recorded_text_cuts_are_the_pinned_encoders` compares this
/// function against it byte for byte.
///
/// A NUL inside the text is not the end of it: the encoder copies a `\0`
/// character as the byte it is, and only skips the extra terminator when the
/// last byte copied is already one. A lone surrogate, which C#'s `string` can
/// hold and Rust's cannot, is skipped by the encoder's own pair handling; the
/// inventory client's text is already valid UTF-8 by the time it reaches here.
fn text_field(text: &str, max: usize, limit: &'static str) -> Vec<u8> {
    if text.is_empty() || max == 0 {
        return Vec::new();
    }
    let room = max - 1;
    let mut out = Vec::new();
    let mut cut = false;
    for ch in text.chars() {
        let mut buf = [0u8; 4];
        let encoded = ch.encode_utf8(&mut buf);
        if out.len() + encoded.len() > room {
            cut = true;
            break;
        }
        out.extend_from_slice(encoded.as_bytes());
    }
    if cut {
        hit(&Hit {
            id: limit,
            kind: Kind::Hard,
            configured: max as u64,
            observed: u64::try_from(text.len()).unwrap_or(u64::MAX),
            action: Action::Truncate,
            route: "give",
            agent_id: None,
        });
    }
    if out.is_empty() || out.last() == Some(&0) {
        return out;
    }
    out.push(0);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn source() -> GiveSource {
        GiveSource {
            asset_id: Uuid::from_u128(0x41),
            name: "Given Item".to_owned(),
            description: "a description".to_owned(),
            asset_type: 6,
            inv_type: 6,
            current_permissions: 0x0009_e000,
            next_permissions: PERM_MOVE | PERM_TRANSFER,
            everyone_permissions: 0,
            base_permissions: 0x0009_e000,
            group_permissions: 0,
            flags: 0,
            creator_id: Uuid::from_u128(4).to_string(),
            creator_data: String::new(),
            owner: Uuid::from_u128(1),
        }
    }

    fn input() -> CopyInput {
        CopyInput {
            recipient: Uuid::from_u128(2),
            sender: Uuid::from_u128(1),
            folder: Uuid::nil(),
            propagate: true,
            bypass: false,
            id: Uuid::from_u128(0x100),
            creation_date: 1_700_000_000,
        }
    }

    #[test]
    fn a_short_bucket_returns_and_a_link_is_refused() {
        assert_eq!(plan_offer(&[]), Offer::Short);
        assert_eq!(plan_offer(&[0; 16]), Offer::Short);
        let mut bucket = vec![0u8; BUCKET_MIN];
        bucket[0] = ASSET_TYPE_LINK as u8;
        assert_eq!(plan_offer(&bucket), Offer::Link);
        bucket[0] = ASSET_TYPE_LINK_FOLDER as u8;
        assert_eq!(plan_offer(&bucket), Offer::Link);
        bucket[0] = ASSET_TYPE_FOLDER as u8;
        assert_eq!(plan_offer(&bucket), Offer::Folder);
    }

    #[test]
    fn the_item_id_is_the_sixteen_bytes_at_offset_one() {
        let id = Uuid::from_u128(0x40);
        let mut bucket = vec![0u8; BUCKET_MIN];
        bucket[0] = 6;
        bucket[1..].copy_from_slice(id.as_bytes());
        assert_eq!(plan_offer(&bucket), Offer::Item(id));
        bucket[1..].copy_from_slice(Uuid::nil().as_bytes());
        assert_eq!(plan_offer(&bucket), Offer::ZeroItem);
    }

    #[test]
    fn a_byte_above_one_twenty_seven_is_not_a_link() {
        let mut bucket = vec![0u8; BUCKET_MIN];
        bucket[0] = 200;
        // (AssetType)200 is -56, which matches none of the three the arm
        // names, so the item branch reads the id: a zero id is the refusal.
        assert_eq!(plan_offer(&bucket), Offer::ZeroItem);
        bucket[1..].copy_from_slice(Uuid::from_u128(7).as_bytes());
        assert_eq!(plan_offer(&bucket), Offer::Item(Uuid::from_u128(7)));
    }

    #[test]
    fn the_copy_carries_the_source_and_a_new_id() {
        let copy = copy_item(&source(), &input()).expect("a copyable item is given");
        assert_eq!(copy.id, Uuid::from_u128(0x100));
        assert_eq!(copy.owner, Uuid::from_u128(2));
        assert_eq!(copy.asset_id, source().asset_id);
        assert_eq!(copy.name, "Given Item");
        assert_eq!(copy.asset_type, 6);
        assert_eq!(copy.inv_type, 6);
        assert_eq!(copy.group_id, Uuid::nil());
        assert!(!copy.group_owned);
        assert_eq!(copy.sale_price, 0);
        assert_eq!(copy.sale_type, 0);
    }

    #[test]
    fn a_link_item_and_another_owner_are_refused() {
        let mut item = source();
        item.asset_type = ASSET_TYPE_LINK as i32;
        assert_eq!(copy_item(&item, &input()), Err(REFUSE_LINKS.to_owned()));
        let mut item = source();
        item.owner = Uuid::from_u128(3);
        assert_eq!(copy_item(&item, &input()), Err(REFUSE_OWNER.to_owned()));
    }

    /// 1226 compares the item's own `int` against the enum's with no cast of the
    /// item's value, so an asset type outside the enum's range is copied and not
    /// refused. The pin's `AssetType` runs from -2 to 59 — 28 entries in the
    /// fixture's `enums.assetType`, the two the comparison names among them — and
    /// the service's column is an int nothing validates on the way in.
    ///
    /// 280 and -232 are the two the narrowing to `i8` would have refused: both
    /// have 24 in their low byte, and -231 and 281 have 25.
    #[test]
    fn an_asset_type_outside_the_enum_is_copied_not_refused() {
        for (asset_type, low_byte) in [(280i32, 24i8), (-232, 24), (281, 25), (-231, 25)] {
            let mut item = source();
            item.asset_type = asset_type;
            let copy = copy_item(&item, &input())
                .unwrap_or_else(|error| panic!("{asset_type} was refused: {error}"));
            // The copy keeps the service's own value; the narrowing happens where
            // the pin casts, and not here.
            assert_eq!(
                copy.asset_type, asset_type,
                "the copy keeps what the service sent"
            );
            assert!(
                asset_type > i8::MAX as i32 || asset_type < i8::MIN as i32,
                "{asset_type} fits an i8, so it is not the case this test is about"
            );
            // The element's Type is `EventQueueGetHandlers.cs` 501's
            // `(sbyte)item.AssetType`, so the viewer is told the low byte.
            let element = bulk_update_element(Uuid::from_u128(2), Uuid::from_u128(0x200), &copy);
            assert!(
                element.contains(&format!("<key>Type</key><integer>{low_byte}</integer>")),
                "{asset_type}: the element's Type is not the pin's cast of it: {element}"
            );
        }
        // 24 and 25 themselves are still refused, at both widths.
        for asset_type in [
            i32::from(ASSET_TYPE_LINK),
            i32::from(ASSET_TYPE_LINK_FOLDER),
        ] {
            let mut item = source();
            item.asset_type = asset_type;
            assert_eq!(copy_item(&item, &input()), Err(REFUSE_LINKS.to_owned()));
        }
    }

    #[test]
    fn the_transfer_permission_is_refused_and_bypass_admits() {
        let mut item = source();
        item.current_permissions = PERM_MOVE | PERM_MODIFY;
        assert_eq!(copy_item(&item, &input()), Err(REFUSE_TRANSFER.to_owned()));
        let mut input = input();
        input.bypass = true;
        assert!(copy_item(&item, &input).is_ok());
    }

    /// The rules [`text_field`] implements, written in literals of its own.
    ///
    /// The pinned encoder's bytes for the same eleven inputs are in
    /// `the_recorded_text_cuts_are_the_pinned_encoders`, which compares against
    /// the oracle's `text` block; this is the unit-level statement of the rules
    /// and reads nothing from the constants it exercises, so a wrong
    /// destination fails here as well as there.
    #[test]
    fn the_text_field_cuts_at_the_destination_and_terminates() {
        // The cuts below raise `im.viewer-name-bytes` twice and
        // `im.viewer-message-bytes` once. The lock keeps those raises out of
        // `the_three_text_bounds_report_their_cuts`'s counting window, which
        // reads the same two counters.
        let _limits = crate::parcels::limits_lock();
        // 255 and 1024 are the destinations `LLClientView.cs` 1206 and 1211
        // pass, written as literals so the assertion does not read the constant
        // it is checking.
        assert!(text_field("", NAME_MAX, IM_VIEWER_NAME_BYTES).is_empty());
        assert_eq!(text_field("abc", NAME_MAX, IM_VIEWER_NAME_BYTES), b"abc\0");
        let long = "a".repeat(300);
        let field = text_field(&long, NAME_MAX, IM_VIEWER_NAME_BYTES);
        assert_eq!(field.len(), 255);
        assert_eq!(field[254], 0);
        // A character that does not fit ends the cut, so a two-byte character
        // leaves the field one byte short of the maximum before the NUL.
        let wide = "é".repeat(200);
        let field = text_field(&wide, NAME_MAX, IM_VIEWER_NAME_BYTES);
        assert_eq!(field.len(), 255);
        assert_eq!(&field[..254], "é".repeat(127).as_bytes());
        assert_eq!(field[254], 0);
        // The message's destination, where 300 bytes are not a cut at all.
        assert_eq!(
            text_field(&long, MESSAGE_MAX, IM_VIEWER_MESSAGE_BYTES).len(),
            301
        );
        let over = "a".repeat(1025);
        let field = text_field(&over, MESSAGE_MAX, IM_VIEWER_MESSAGE_BYTES);
        assert_eq!(field.len(), 1024);
        assert_eq!(field[1023], 0);
        // A NUL inside the text is a byte, not the end of it, and a field whose
        // last byte is already one takes no second.
        assert_eq!(
            text_field("ab\0cd", NAME_MAX, IM_VIEWER_NAME_BYTES),
            b"ab\0cd\0"
        );
        assert_eq!(text_field("ab\0", NAME_MAX, IM_VIEWER_NAME_BYTES), b"ab\0");
        assert_eq!(text_field("\0", NAME_MAX, IM_VIEWER_NAME_BYTES), b"\0");
    }

    #[test]
    fn the_five_overwrite_options_are_the_ones_cleared() {
        // 0x1f0000 is the sum of the five the pin clears at 1376, and not the
        // six-bit span around them: bit 21 is ObjectHasMultipleItems, which
        // survives. `fixtures/give/cases.json`, `masks-flag-keep`, sets that
        // flag beside ObjectOverwriteBase and records the copy's flags.
        assert_eq!(OVERWRITE_FLAGS, 0x001f_0000);
        let mut item = source();
        item.flags = 0x0020_0000 | 0x0001_0000 | 0x0010_0000;
        let copy = copy_item(&item, &input()).expect("a copyable item is given");
        assert_eq!(copy.flags, 0x0020_0100);
        // 1372: the bit is named beside the literal, so a change to
        // `ITEM_FLAG_SLAM_PERM` fails here and not only in the element.
        assert_ne!(copy.flags & crate::take::ITEM_FLAG_SLAM_PERM, 0);
    }

    /// `creator_uuid` takes `UUID.TryParse`'s acceptance and nothing wider,
    /// measured against the pinned `OpenMetaverse.Types` over 22 candidate
    /// texts rather than read off the diff: the hyphenated and the 32-digit
    /// form in either case, with spaces trimmed from either end, and braces, a
    /// `urn:uuid:` prefix, a tab, a 33-character tail, a 35-character run and
    /// a non-hex digit all `UUID.Zero`. The last three assertions are what make
    /// the first block non-vacuous — `Uuid::parse_str` gives a real id for the
    /// braced and `urn:uuid:`-wrapped hyphenated form and refuses the same two
    /// wrapped in the compact form, so the expression this replaced fails here
    /// on exactly those two and not on all four.
    #[test]
    fn creator_uuid_takes_try_parse_and_nothing_wider() {
        let dashed = "3c59f7fe-9dc8-47f9-8aaf-a9dd1fbc3bef";
        let compact = "3c59f7fe9dc847f98aafa9dd1fbc3bef";
        let expected = Uuid::parse_str(dashed).expect("the dashed form is a uuid");
        for accepted in [
            dashed.to_owned(),
            compact.to_owned(),
            dashed.to_uppercase(),
            format!(" {dashed} "),
            format!("  {dashed}"),
            format!("{compact} "),
            format!(" {compact}"),
        ] {
            assert_eq!(creator_uuid(&accepted), expected, "accepted: {accepted}");
        }
        for refused in [
            format!("{{{dashed}}}"),
            format!("urn:uuid:{dashed}"),
            format!("{{{compact}}}"),
            format!("urn:uuid:{compact}"),
            format!("\t{dashed}"),
            format!("{dashed}\t"),
            format!("{compact}1"),
            dashed[..35].to_owned(),
            String::new(),
        ] {
            assert_eq!(creator_uuid(&refused), Uuid::nil(), "refused: {refused}");
        }
        // The divergence, measured on both sides: `parse_str` takes the braced
        // and `urn:uuid:`-wrapped **hyphenated** form, which is where the two
        // implementations part. It refuses the same two wrapped in the compact
        // form, as `ParseGroupCount`, so on those four the old expression and
        // the pin meet and only the first two are a divergence.
        assert_eq!(
            Uuid::parse_str(&format!("{{{dashed}}}")).ok(),
            Some(expected)
        );
        assert_eq!(
            Uuid::parse_str(&format!("urn:uuid:{dashed}")).ok(),
            Some(expected)
        );
        assert_eq!(Uuid::parse_str(&format!("{{{compact}}}")).ok(), None);
        assert_eq!(Uuid::parse_str(&format!("urn:uuid:{compact}")).ok(), None);
    }

    /// The same acceptance seen end to end, through `bulk_update_element` and
    /// not through the helper alone: a copy whose creator id text the pin
    /// refuses writes `CreatorID` as the empty `<uuid />` and a CRC over the
    /// zero creator, and the same copy with the hyphenated text writes the id
    /// in full and a different CRC, the creator being one of the ids
    /// `inventory_crc` folds into its sum.
    #[test]
    fn the_element_writes_the_creator_id_the_pin_would_parse() {
        let dashed = "3c59f7fe-9dc8-47f9-8aaf-a9dd1fbc3bef";
        fn crc_field(element: &str) -> &str {
            let head = "<key>CRC</key><binary>";
            let start = element.find(head).expect("the element carries a CRC");
            element[start + head.len()..]
                .split('<')
                .next()
                .expect("the CRC has bytes")
        }
        let build = |creator_id: &str| {
            let mut copy = copy_item(&source(), &input()).expect("a copyable item is given");
            copy.creator_id = creator_id.to_owned();
            (
                bulk_update_element(Uuid::from_u128(7), Uuid::from_u128(8), &copy),
                copy,
            )
        };
        let (refused, refused_copy) = build(&format!("{{{dashed}}}"));
        assert!(
            refused.contains("<key>CreatorID</key><uuid />"),
            "a braced creator id is UUID.Zero to the pin, and the element says so: {refused}"
        );
        let (taken, taken_copy) = build(dashed);
        assert!(
            taken.contains(&format!("<key>CreatorID</key><uuid>{dashed}</uuid>")),
            "the hyphenated form is written in full: {taken}"
        );
        assert_eq!(
            refused_copy.id, taken_copy.id,
            "only the creator id text differs"
        );
        assert_eq!(refused_copy.asset_id, taken_copy.asset_id);
        assert_ne!(refused_copy.creator_id, taken_copy.creator_id);
        assert_ne!(
            crc_field(&refused),
            crc_field(&taken),
            "the CRC folds the creator id, so the two elements differ"
        );
    }

    /// Q625: the three text bounds this row added report, read back out of
    /// `ferroan_limit_hits_total`. The cuts themselves are pinned by recorded
    /// bytes — `the_recorded_text_cuts_are_the_pinned_encoders` for the two
    /// `text_field` destinations, and the fixture's `given-long-name`,
    /// `given-wide-name` and `given-mixed-name` elements for `element_text` —
    /// so deleting a `hit` call, or passing another id as its `limit`, would
    /// leave every one of those green while the bound stops reporting. This is
    /// the shape `the_give_queue_binds_at_sixteen_and_reports_the_bound` uses
    /// for `region.give-jobs`: snapshot, cut, count the rise, and show a field
    /// inside its bound leaves the three counters alone. The two `im.viewer-*`
    /// ids are driven twice, once through `text_field` directly and once
    /// through `instant_message`, whose two call sites are where the id is
    /// chosen; `inventory.give-element-text` through `bulk_update_element`.
    ///
    /// The lock is what makes the equalities below this test's own.
    /// `ferroan_limit_hits_total` is process-global and cargo runs one binary's
    /// tests in parallel, so the three other tests in this crate that raise
    /// these ids hold the same lock: `the_text_field_cuts_at_the_destination_and_terminates`
    /// and `the_recorded_text_cuts_are_the_pinned_encoders`, which cut both
    /// `im.viewer-*` fields, and `every_recorded_offer_replays`, whose long,
    /// wide and mixed cases cut the element's text. Each assertion is an
    /// equality and not a `>`, for the reason the `region.info-text` one in
    /// `region_info.rs` gives: a second raiser arriving inside the window, or
    /// one cut reported twice, fails here loudly instead of letting someone
    /// else's count satisfy a lower bound.
    #[test]
    fn the_three_text_bounds_report_their_cuts() {
        let _limits = crate::parcels::limits_lock();
        let name = crate::parcels::limit_hits(IM_VIEWER_NAME_BYTES, "truncate");
        let message = crate::parcels::limit_hits(IM_VIEWER_MESSAGE_BYTES, "truncate");
        let element = crate::parcels::limit_hits(INVENTORY_GIVE_ELEMENT_TEXT, "truncate");

        // One cut at each bound and one hit each: 300 bytes into the 255-byte
        // name, 1,025 into the 1,024-byte message, and a 300-byte element name
        // over an empty description, so the element raises once and not twice.
        assert_eq!(
            text_field(&"a".repeat(300), NAME_MAX, IM_VIEWER_NAME_BYTES).len(),
            255
        );
        assert_eq!(
            text_field(&"a".repeat(1025), MESSAGE_MAX, IM_VIEWER_MESSAGE_BYTES).len(),
            1024
        );
        let mut copy = copy_item(&source(), &input()).expect("a copyable item is given");
        copy.name = "n".repeat(300);
        copy.description = String::new();
        let cut = bulk_update_element(Uuid::from_u128(2), Uuid::from_u128(0x200), &copy);
        assert!(
            cut.contains(&format!(
                "<key>Name</key><string>{}</string>",
                "n".repeat(255)
            )),
            "the element carries the 255 bytes `new osUTF8(item.Name, 255)` leaves"
        );
        assert_eq!(
            crate::parcels::limit_hits(IM_VIEWER_NAME_BYTES, "truncate"),
            name + 1,
            "the name cut reports im.viewer-name-bytes once and once only"
        );
        assert_eq!(
            crate::parcels::limit_hits(IM_VIEWER_MESSAGE_BYTES, "truncate"),
            message + 1,
            "the message cut reports im.viewer-message-bytes once and once only"
        );
        assert_eq!(
            crate::parcels::limit_hits(INVENTORY_GIVE_ELEMENT_TEXT, "truncate"),
            element + 1,
            "the element cut reports inventory.give-element-text once and once only"
        );

        // The same two fields through the packet's own call sites, which are
        // where the two ids are chosen: a wrong `limit` argument at 756 or 757
        // moves a count onto another id and fails here, where the direct calls
        // above cannot see it.
        let mut job = GiveJob {
            offer: InventoryOffer {
                sender: Uuid::from_u128(1),
                recipient: Uuid::from_u128(2),
                from_name: "a".repeat(300),
                message: "a".repeat(1025),
                position: [0.0, 0.0, 0.0],
                from_group: false,
            },
            asset_type: 6,
            item_id: input().id,
            timestamp: 1_700_000_456,
        };
        let sent = instant_message(&job, &copy, Uuid::nil(), DEFAULT_PARENT_ESTATE_ID);
        assert_eq!(sent.message_block.from_agent_name.len(), 255);
        assert_eq!(sent.message_block.message.len(), 1024);
        assert_eq!(
            crate::parcels::limit_hits(IM_VIEWER_NAME_BYTES, "truncate"),
            name + 2,
            "the packet's name cut reports im.viewer-name-bytes through 756"
        );
        assert_eq!(
            crate::parcels::limit_hits(IM_VIEWER_MESSAGE_BYTES, "truncate"),
            message + 2,
            "the packet's message cut reports im.viewer-message-bytes through 757"
        );
        assert_eq!(
            crate::parcels::limit_hits(INVENTORY_GIVE_ELEMENT_TEXT, "truncate"),
            element + 1,
            "the packet carries no element text, so the element count stands"
        );

        // The same three fields at their bounds and not past them: 254 bytes
        // plus the terminator, 1,023 plus the terminator, a 255-byte element
        // name, which is the bound `element_text` returns early on, and a packet
        // whose two texts fit. Nothing cuts, so nothing reports and the three
        // counters stand where the cuts above left them.
        assert_eq!(
            text_field(&"a".repeat(254), NAME_MAX, IM_VIEWER_NAME_BYTES).len(),
            255
        );
        assert_eq!(
            text_field(&"a".repeat(1023), MESSAGE_MAX, IM_VIEWER_MESSAGE_BYTES).len(),
            1024
        );
        copy.name = "n".repeat(255);
        let whole = bulk_update_element(Uuid::from_u128(2), Uuid::from_u128(0x200), &copy);
        assert!(
            whole.contains(&format!(
                "<key>Name</key><string>{}</string>",
                "n".repeat(255)
            )),
            "the element carries all 255 bytes when the name fits"
        );
        job.offer.from_name = "Giver Resident".to_owned();
        job.offer.message = "here you go".to_owned();
        let whole_message = instant_message(&job, &copy, Uuid::nil(), DEFAULT_PARENT_ESTATE_ID);
        assert_eq!(
            whole_message.message_block.from_agent_name,
            b"Giver Resident\0"
        );
        assert_eq!(whole_message.message_block.message, b"here you go\0");
        assert_eq!(
            crate::parcels::limit_hits(IM_VIEWER_NAME_BYTES, "truncate"),
            name + 2,
            "a name inside its bound reports nothing"
        );
        assert_eq!(
            crate::parcels::limit_hits(IM_VIEWER_MESSAGE_BYTES, "truncate"),
            message + 2,
            "a message inside its bound reports nothing"
        );
        assert_eq!(
            crate::parcels::limit_hits(INVENTORY_GIVE_ELEMENT_TEXT, "truncate"),
            element + 1,
            "an element name at its bound reports nothing"
        );
    }
}
/// The replay of `fixtures/give/cases.json`, written by `tools/give-oracle`
/// against the pin's own `InventoryTransferModule`, `Scene.GiveInventoryItem`
/// and `EventQueueGetModule.SendBulkUpdateInventoryItem`.
///
/// Four values in the recording are not storable and are checked here rather
/// than compared: the copy's id, which the pin draws with `UUID.Random()`, the
/// transaction id the queue draws for it, the CRC over both, and the creation
/// stamp. Each is asserted against what Ferroan built and then replaced with
/// the recording's own token, so every other byte of the element compares
/// literally. The CRC's *formula* is pinned separately, against the fixture's
/// fixed-id block, and the copy's id is asserted to be the one the worker drew.
#[cfg(test)]
mod replay {
    use super::*;
    use serde::Deserialize;
    use std::collections::{BTreeMap, BTreeSet};

    const ID: &str = "«id»";
    const ID_HEX: &str = "«id-hex»";
    const TRANSACTION: &str = "«transaction»";
    const CRC: &str = "«crc»";
    const DATE: &str = "«date»";

    /// The oracle's fixed uuids, each with the pin's `00000000-0000-4000-8000-`
    /// prefix so the byte order the bucket reads is the one the recording used.
    const PREFIX: &str = "00000000-0000-4000-8000-";
    fn pinned(tail: &str) -> Uuid {
        Uuid::parse_str(&format!("{PREFIX}{tail}")).expect("the fixture's own uuid")
    }
    fn sender() -> Uuid {
        pinned("000000000001")
    }
    fn recipient() -> Uuid {
        pinned("000000000002")
    }
    fn creator() -> Uuid {
        pinned("000000000004")
    }
    fn source_item() -> Uuid {
        pinned("000000000040")
    }
    fn source_asset() -> Uuid {
        pinned("000000000041")
    }
    fn object_folder() -> Uuid {
        pinned("000000000010")
    }
    fn root_folder() -> Uuid {
        pinned("000000000012")
    }
    fn fixed_id() -> Uuid {
        pinned("000000000077")
    }

    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct Fixture {
        /// The pin's own `EstateSettings.m_ParentEstateID` field initialiser,
        /// read off a default `EstateSettings` by the oracle. Every case sets
        /// the field to the oracle's own `EstateId` before the run, so this is
        /// the only place the recording observes what a stock region carries.
        default_parent_estate_id: u32,
        enums: Enums,
        /// The two byte conversions the bucket reads and writes, over the
        /// fixture's fixed id: what `FixedId.ToBytes(bucket, 1)` wrote at offset
        /// 1, what `new UUID(bucket, 1)` read back out of those bytes, and the
        /// zero id's pair beside them. `the_recorded_uuid_block_is_the_pins_bucket_byte_order`
        /// is the only reader; until it existed nothing did, and the replay's own
        /// bucket comparison substitutes Rust's bytes into the pin's template.
        uuid: FixtureUuid,
        crc: FixtureCrc,
        text: TextCuts,
        field_to_string: FieldToStringCuts,
        cases: Vec<Case>,
    }

    /// The recording's `uuid` block, written by `tools/give-oracle/Program.cs`'s
    /// `UuidBytes()` (884-901) over the fixture's fixed id.
    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct FixtureUuid {
        /// The seventeen bytes the pin wrote: the asset type at 0 and
        /// `FixedId.ToBytes(bucket, 1)`'s sixteen at 1 (886-888).
        write: String,
        /// `bucket.Length` (895), seventeen.
        write_length: usize,
        /// The text `new UUID(bucket, 1)` read back out of them (889, 896).
        parse: String,
        /// The oracle's own `round == FixedId` (897).
        parse_round_trip: bool,
        /// `UUID.Zero.ToBytes(zero, 1)` over seventeen zeroes (890-891, 899).
        zero_write: String,
        /// `new UUID(zero, 1).ToString()` (900).
        zero_parse: String,
    }

    /// The two text fields the rewritten message carries, cut by the pin's own
    /// `Util.osUTF8Getbytes` at the parameters `LLClientView.cs` 1206 and 1211
    /// pass. [`text_field`] is the port and the recorded fields are what it has
    /// to reproduce, so the cut is pinned by the pinned encoder and not by a
    /// literal written beside the function.
    #[derive(Deserialize)]
    struct TextCuts {
        name: NameCuts,
        message: MessageCuts,
    }

    #[derive(Deserialize)]
    struct NameCuts {
        max: usize,
        fields: Vec<NameCut>,
    }

    /// One recorded name field. The bytes are recorded whole: at most 255 of
    /// them, and a mismatch here says which byte moved.
    #[derive(Deserialize)]
    struct NameCut {
        text: String,
        length: usize,
        hex: String,
    }

    #[derive(Deserialize)]
    struct MessageCuts {
        max: usize,
        fields: Vec<MessageCut>,
    }

    /// One recorded message field, as a digest beside its length. At most 1,024
    /// bytes and a run of one or two values in every recorded case, so the
    /// digest carries the bytes and the length carries the cut.
    #[derive(Deserialize)]
    struct MessageCut {
        text: String,
        length: usize,
        sha256: String,
    }

    /// What the pin's own `Util.FieldToString` returns for the byte arrays a
    /// viewer's `FromAgentName` field can carry. `ferroan_protocol`'s
    /// `field_to_string` is the port and the recorded outputs are what it has
    /// to reproduce, so the decode is pinned by the pinned decoder and not by
    /// a literal written beside the function.
    #[derive(Deserialize)]
    struct FieldToStringCuts {
        fields: Vec<FieldToStringCut>,
    }

    /// One recorded input and the string the pinned decoder returned for it.
    #[derive(Deserialize)]
    struct FieldToStringCut {
        text: String,
        output: String,
    }

    /// One enum's declaration, as `Enum.GetUnderlyingType` and the assembly that
    /// declares it record it. `AssetType` is in `OpenMetaverse.Types` and not in
    /// `OpenMetaverse`, so the assembly is part of the fact and not decoration.
    #[derive(Deserialize)]
    struct Underlying {
        r#type: String,
        assembly: String,
        version: Option<String>,
    }

    /// The enums the pin's own assembly declares, recorded beside the cases.
    /// `folderType` and `inventoryItemFlags` arrive as strings because the
    /// oracle wrote them through `Convert.ToString`; `dialog` is a number.
    /// `underlying` says what each is declared over, which the values alone
    /// cannot show: a negative member rules out an unsigned type but not `sbyte`
    /// against `short` against `int`.
    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct Enums {
        dialog: BTreeMap<String, u8>,
        asset_type: BTreeMap<String, String>,
        folder_type: BTreeMap<String, String>,
        inventory_item_flags: BTreeMap<String, String>,
        underlying: BTreeMap<String, Underlying>,
    }

    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct FixtureCrc {
        value: u32,
        bytes: String,
        base64: String,
        /// `SendBulkUpdateInventoryItem`'s own sum over the same fixed ids.
        /// Its `FULL_MASK_PERMISSIONS` (`EventQueueGetHandlers.cs` 468) is
        /// seven hex F and the create-update one
        /// (`LLClientView.cs` 2869) is eight, so the two values differ and
        /// neither can stand in for the other.
        bulk: FixtureCrcBulk,
        /// What the pin's own `EventQueueGetModule.SendBulkUpdateInventoryItem`
        /// wrote into each element's `CRC`, counted while the cases ran. The
        /// element's CRC is the one field no recorded case carries, because it is
        /// computed over the copy id the run drew, so this block is the only
        /// observation of it: `elements` is how many the pin wrote, `matched` how
        /// many equalled `Helpers.InventoryCRC` over that item's own six ids at
        /// `mask`, and `mismatched` names the rest.
        element: FixtureCrcElement,
    }

    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct FixtureCrcElement {
        mask: String,
        elements: u32,
        matched: u32,
        mismatched: Vec<String>,
    }

    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct FixtureCrcBulk {
        value: u32,
        bytes: String,
        base64: String,
    }

    #[derive(Deserialize)]
    struct Case {
        input: Input,
        expected: Expected,
    }

    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct Input {
        name: String,
        present: bool,
        self_recipient: bool,
        propagate: bool,
        bypass: bool,
        bucket_type: u8,
        bucket_length: usize,
        zero_item_id: bool,
        item_type: i32,
        item_inv_type: i32,
        item_current: u32,
        item_base: u32,
        item_next: u32,
        item_everyone: u32,
        item_group: u32,
        item_flags: u32,
        owned_by_other: bool,
        missing_item: bool,
        no_folder_for_type: bool,
        no_root_folder: bool,
        add_item_fails: bool,
        item_name: String,
        item_description: String,
        sale_price: i32,
        sale_type: u8,
    }

    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct Expected {
        calls: Vec<String>,
        agent_alerts: Vec<String>,
        alerts: Vec<String>,
        added: Vec<Recorded>,
        deleted: Vec<String>,
        bulk_updates: Vec<Recorded>,
        recipient_messages: Vec<RecordedMessage>,
        transferred: Vec<RecordedMessage>,
        elements: Vec<String>,
    }

    /// `DescribeItem` of the C# oracle: one stored or bulk-updated item.
    #[derive(Debug, PartialEq, Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct Recorded {
        id_generated: bool,
        asset_id: String,
        folder: String,
        owner: String,
        name: String,
        description: String,
        asset_type: i32,
        inv_type: i32,
        creator_id: String,
        creator_data: String,
        current_permissions: u32,
        base_permissions: u32,
        next_permissions: u32,
        every_one_permissions: u32,
        group_permissions: u32,
        flags: u32,
        group_id: String,
        group_owned: bool,
        sale_type: u8,
        sale_price: i32,
        creation_date_is_now: bool,
        creation_date_from_source: bool,
        experience_id: String,
    }

    /// `DescribeMessage` of the C# oracle: one instant message the module sent
    /// or handed to the transfer module.
    #[derive(Debug, Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct RecordedMessage {
        from_agent_id: String,
        from_agent_name: String,
        to_agent_id: String,
        dialog: u8,
        from_group: bool,
        message: String,
        session_id: String,
        offline: u8,
        position: [f32; 3],
        binary_bucket: String,
        bucket_length: usize,
        parent_estate_id: u32,
        region_id: String,
        timestamp_set: bool,
    }

    fn fixture() -> Fixture {
        serde_json::from_str(include_str!("../../../fixtures/give/cases.json"))
            .expect("the give fixture parses")
    }

    /// `DEFAULT_PARENT_ESTATE_ID` is the pin's own field initialiser and not a
    /// number chosen beside the frame, so the recording has to carry it: the
    /// oracle sets `ParentEstateID` to its own `EstateId` in every case, and the
    /// wire test that reads the packet compares this value rather than the
    /// constant. Changing the constant to 0 or 2 fails here.
    #[test]
    fn the_default_parent_estate_id_is_the_pins_own_initialiser() {
        let recorded = fixture().default_parent_estate_id;
        assert_eq!(recorded, 1, "the pin declares `m_ParentEstateID = 1`");
        assert_eq!(
            DEFAULT_PARENT_ESTATE_ID, recorded,
            "the frame installs the recording's number and nothing on the region side assigns it"
        );
    }

    /// The recording's `uuid` block, read against the two conversions the
    /// packet's bucket makes.
    ///
    /// `tools/give-oracle/README.md` 22 names this block as what pins them, and
    /// until this test read it nothing did. The replay's own bucket comparison is
    /// self-consistent by construction: it substitutes `copy.id.as_bytes()` into
    /// the pin's template at `ID_HEX` and compares the result, so a Rust byte
    /// order that differed from the pin's would pass every test while misreading
    /// a live viewer's item id. The block is the one place the recording observes
    /// the pin's own `FixedId.ToBytes(bucket, 1)` and `new UUID(bucket, 1)` over
    /// a known id, and what it says is checked here in both directions and then
    /// driven through both halves of the production path: `plan_offer` with the
    /// pin's own recorded bytes, and `instant_message` with a copy whose id is
    /// the recording's fixed id, so the bucket Ferroan writes is compared with
    /// the bucket the pin wrote rather than with itself.
    #[test]
    fn the_recorded_uuid_block_is_the_pins_bucket_byte_order() {
        let fixture = fixture();
        let recorded = &fixture.uuid;
        let written = unhex(&recorded.write);
        assert_eq!(
            written.len(),
            recorded.write_length,
            "the block's own length, which 895 records"
        );
        assert_eq!(written.len(), BUCKET_MIN, "163-164's seventeen bytes");
        // 887: the asset type byte the oracle wrote, named by the recording's own
        // `enums` block rather than by a literal beside this test.
        assert_eq!(
            i32::from(written[0]),
            fixture.enums.asset_type["Object"]
                .parse::<i32>()
                .expect("the recorded enum"),
            "the bucket's type byte is the pin's `AssetType.Object`"
        );
        let id = Uuid::parse_str(&recorded.parse).expect("the recording's own text");
        assert_eq!(id, fixed_id(), "the block is over the fixture's fixed id");
        // 164-165: `new UUID(im.binaryBucket, 1)` reads the sixteen bytes at
        // offset 1 "in the hyphenated text's own order", which is the order
        // `Uuid::as_bytes` gives. The pin's write and the pin's read are the same
        // bytes, so a port that rearranges them fails here and not only in a
        // round trip with itself.
        assert_eq!(
            id.as_bytes(),
            &written[1..BUCKET_MIN],
            "the bytes the pin wrote are the canonical order Rust reads"
        );
        assert_eq!(
            Uuid::from_bytes(written[1..BUCKET_MIN].try_into().expect("sixteen bytes")).to_string(),
            recorded.parse,
            "and the bytes Rust would write are the text the pin read back"
        );
        // 890-891 and 899-900: the zero id's pair, which the `zero-item-id` case
        // drives at 219-223. The oracle zeroes seventeen bytes and writes the
        // zero id at offset 1, so byte 0 is not an asset type here.
        let zero = unhex(&recorded.zero_write);
        assert_eq!(zero.len(), BUCKET_MIN, "the oracle zeroes the whole bucket");
        assert_eq!(
            &zero[1..],
            Uuid::nil().as_bytes(),
            "the zero id's own bytes"
        );
        assert_eq!(
            Uuid::parse_str(&recorded.zero_parse).expect("the zero text"),
            Uuid::nil(),
            "and `new UUID(zero, 1)` reads `UUID.Zero` back out of them"
        );
        assert!(
            recorded.parse_round_trip,
            "the oracle's own `round == FixedId` at 897, which the two \
             conversions above reproduce independently"
        );
        // The production path, driven with the pin's recorded bytes and compared
        // with the pin's recorded text: 163-223's decision over this bucket, and
        // the zero branch's over the same bucket with the id cleared.
        assert_eq!(plan_offer(&written), Offer::Item(id));
        let mut cleared = written.clone();
        cleared[1..].fill(0);
        assert_eq!(plan_offer(&cleared), Offer::ZeroItem);

        // The write direction, through the packet's own builder: a copy whose id
        // is the recording's fixed id and a job whose asset type is the byte the
        // oracle wrote produce the recorded bucket byte for byte. This is the
        // half `every_recorded_offer_replays` cannot see, because it substitutes
        // `copy.id.as_bytes()` into the pin's template at `ID_HEX` and compares
        // that with what `instant_message` wrote, so Rust's bytes sit on both
        // sides of the comparison. 252 is `copyID.ToBytes(im.binaryBucket, 1)`.
        let source = GiveSource {
            asset_id: source_asset(),
            name: "Given Item".to_owned(),
            description: String::new(),
            asset_type: 6,
            inv_type: 6,
            current_permissions: 0x0009_e000,
            next_permissions: PERM_MOVE | PERM_TRANSFER,
            everyone_permissions: 0,
            base_permissions: 0x0009_e000,
            group_permissions: 0,
            flags: 0,
            creator_id: creator().to_string(),
            creator_data: String::new(),
            owner: sender(),
        };
        let draw = CopyInput {
            recipient: recipient(),
            sender: sender(),
            folder: Uuid::nil(),
            propagate: true,
            bypass: false,
            id: fixed_id(),
            creation_date: 1_700_000_123,
        };
        let copy = copy_item(&source, &draw).expect("a copyable item is given");
        assert_eq!(
            copy.id,
            fixed_id(),
            "the copy carries the id the frame supplied"
        );
        let job = GiveJob {
            offer: InventoryOffer {
                sender: sender(),
                recipient: recipient(),
                from_name: "Giver Resident".to_owned(),
                message: String::new(),
                position: [0.0, 0.0, 0.0],
                from_group: false,
            },
            // The byte 1665-1671 already checked against the recording's own
            // `enums` block, so no conversion is left to do: it is a `u8` and the
            // job takes a `u8`.
            asset_type: written[0],
            item_id: source_item(),
            timestamp: 1_700_000_456,
        };
        let sent = instant_message(&job, &copy, Uuid::nil(), DEFAULT_PARENT_ESTATE_ID);
        assert_eq!(
            sent.message_block.binary_bucket, written,
            "250-252: the seventeen bytes the pin wrote, and the order they are in"
        );
    }

    /// The recording's hex, decoded. [`upper_hex`] is the encode beside it and is
    /// what the element and bucket comparisons use.
    fn unhex(text: &str) -> Vec<u8> {
        text.as_bytes()
            .chunks(2)
            .map(|pair| {
                let ascii = std::str::from_utf8(pair).expect("the recording's hex is ascii");
                u8::from_str_radix(ascii, 16).expect("the recording's hex is valid")
            })
            .collect()
    }

    /// The packet's binary bucket, as the oracle builds it.
    fn bucket(input: &Input) -> Vec<u8> {
        let mut bucket = vec![0u8; input.bucket_length];
        if bucket.is_empty() {
            return bucket;
        }
        bucket[0] = input.bucket_type;
        if bucket.len() < BUCKET_MIN {
            return bucket;
        }
        let id = if input.zero_item_id {
            Uuid::nil()
        } else {
            source_item()
        };
        bucket[1..BUCKET_MIN].copy_from_slice(id.as_bytes());
        bucket
    }

    fn upper_hex(bytes: &[u8]) -> String {
        bytes.iter().map(|byte| format!("{byte:02X}")).collect()
    }

    /// Replace the value one named element carries, and assert Ferroan built
    /// that value. A number that also appears elsewhere in the element cannot
    /// be canonicalised by mistake this way.
    fn tokenise(element: &mut String, key: &str, value: &str, token: &str) {
        let needle = format!("<key>{key}</key>");
        let at = element
            .find(&needle)
            .unwrap_or_else(|| panic!("the element has no {key}"));
        let start = at + needle.len();
        // Past the opening tag, so the value is what sits between it and the
        // closing bracket.
        let open = start
            + element[start..]
                .find('>')
                .unwrap_or_else(|| panic!("the {key} element has no opening tag"))
            + 1;
        let end = open
            + element[open..]
                .find('<')
                .unwrap_or_else(|| panic!("the {key} element is not closed"));
        assert_eq!(
            &element[open..end],
            value,
            "{key}: the element carries a different value than Ferroan built"
        );
        element.replace_range(open..end, token);
    }

    /// The fixture's fixed-id CRC block: the pinned library's own sum over the
    /// six arguments both bulk-update call sites fix, so the formula this row's
    /// element uses is pinned against a value the C# wrote.
    #[test]
    fn the_recorded_crc_pins_the_element_crc_formula() {
        let fixture = fixture();
        assert_eq!(
            crate::create_update::inventory_crc(
                6,
                6,
                source_asset(),
                Uuid::nil(),
                recipient(),
                creator(),
                fixed_id(),
                object_folder(),
                crate::create_update::FULL_MASK_PERMISSIONS,
            ),
            fixture.crc.value,
            "the create-update CRC over the fixture's fixed ids"
        );
        // The bulk-update element is the one this row writes, and its call
        // site declares a different mask under the same name. The two recorded
        // sums are the pinned library's own over the same sixteen arguments,
        // so this is what tells them apart: Ferroan's `bulk_update_element`
        // has to carry the second one.
        assert_eq!(
            crate::create_update::inventory_crc(
                6,
                6,
                source_asset(),
                Uuid::nil(),
                recipient(),
                creator(),
                fixed_id(),
                object_folder(),
                crate::create_update::BULK_FULL_MASK_PERMISSIONS,
            ),
            fixture.crc.bulk.value,
            "the bulk-update CRC over the fixture's fixed ids"
        );
        assert_ne!(
            fixture.crc.value, fixture.crc.bulk.value,
            "the two call sites' masks give different sums, so a swapped mask is visible"
        );
        assert_eq!(
            upper_hex(&fixture.crc.value.to_be_bytes()),
            fixture.crc.bytes,
            "the encoder's own bytes for the create-update sum"
        );
        use base64::{Engine as _, engine::general_purpose::STANDARD};
        assert_eq!(
            STANDARD.encode(fixture.crc.value.to_be_bytes()),
            fixture.crc.base64
        );
        // The bulk sum read whole and not only as a number: `bytes` is what
        // the encoder writes and `base64` is what the element's `CRC` field
        // carries, so both are the two forms `assert_element` below compares
        // against and neither is decoration.
        assert_eq!(
            upper_hex(&fixture.crc.bulk.value.to_be_bytes()),
            fixture.crc.bulk.bytes,
            "the encoder's own bytes for the bulk-update sum"
        );
        assert_eq!(
            STANDARD.encode(fixture.crc.bulk.value.to_be_bytes()),
            fixture.crc.bulk.base64,
            "the base64 the element's CRC field carries"
        );
        // The element's own CRC, observed. The rig runs the pin's real
        // `EventQueueGetModule.SendBulkUpdateInventoryItem` and records what its
        // `Enqueue` stored, so every element below is that method's output and not
        // the oracle's transcription of it; its `CRC` field is stripped from the
        // recorded element because it follows the copy id the run drew, and this
        // block is what is left of it. `matched == elements` says the pin's call
        // site passes one uniform mask at all four positions and that the mask is
        // the one `EventQueueGetHandlers.cs` 468 declares — a site passing the
        // item's own masks, or eight hex F, would leave `matched` short and name
        // the case in `mismatched`.
        assert!(
            fixture.crc.element.elements > 0,
            "the recording observed no element at all, so nothing is pinned"
        );
        assert_eq!(
            fixture.crc.element.matched,
            fixture.crc.element.elements,
            "every element the pin wrote carries the bulk mask's sum: {}",
            fixture.crc.element.mismatched.join("; ")
        );
        assert!(
            fixture.crc.element.mismatched.is_empty(),
            "the pin's own elements disagree: {}",
            fixture.crc.element.mismatched.join("; ")
        );
        // `from_str_radix` and not `parse`: the recording spells the mask the way
        // the pin's own source does, with the `0x`, and Rust's decimal parser
        // refuses the prefix rather than reading it.
        let mask = &fixture.crc.element.mask;
        assert!(
            mask.starts_with("0x"),
            "the recording spells the mask in hex: {mask}"
        );
        assert_eq!(
            u32::from_str_radix(&mask[2..], 16).expect("the recorded mask is hexadecimal"),
            crate::create_update::BULK_FULL_MASK_PERMISSIONS,
            "the mask the pin's elements matched is the constant this module passes"
        );
    }

    /// The row's hand-typed constants against the enums the pin's own assembly
    /// declares. `FOLDER_TYPES` decides whether the scene asks for a folder of
    /// the item's type at all, so a missing or an extra entry would silently
    /// change which given items resolve a type folder; nothing else in the
    /// recording compares the two. `ASSET_TYPE_LINK` and `ASSET_TYPE_LINK_FOLDER`
    /// are the two 1226 compares the item's int against, and the recorded range
    /// of `AssetType` is what makes an int outside it a case worth answering.
    #[test]
    fn the_recorded_enums_pin_the_rows_constants() {
        let enums = fixture().enums;
        // 4: the dialog the circuit dispatches on (`LLClientView.cs` 9126-9149).
        assert_eq!(
            enums.dialog.get("inventoryOffered"),
            Some(&DIALOG_INVENTORY_OFFERED),
            "the dialog the pin names InventoryOffered"
        );
        // `FolderType` is declared over `sbyte`, so every recorded value fits
        // an `i8`, and `-1` (`None`) is one of the defined values.
        let recorded: BTreeSet<i8> = enums
            .folder_type
            .values()
            .map(|value| value.parse::<i8>().expect("a recorded folder type"))
            .collect();
        assert_eq!(
            recorded.len(),
            enums.folder_type.len(),
            "the recording's folder types are distinct values"
        );
        assert_eq!(
            recorded,
            FOLDER_TYPES.iter().copied().collect(),
            "FOLDER_TYPES is the pin's FolderType, entry for entry"
        );
        // The recording says what `AssetType` is declared over, and the assertion
        // below reads it back rather than this comment asserting it: `sbyte`, in
        // `OpenMetaverse.Types`. 1226 compares the service's own int against
        // `(int)AssetType.Link`, so the two values it compares against are the
        // enum's and not a narrowing of them: an item whose type the service
        // stored outside the enum's range is copied, and the copy's element still
        // carries the `(sbyte)` cast the pin makes at `EventQueueGetHandlers.cs`
        // 501. The enum runs from -2 to 59 over 28 entries.
        let asset = |name: &str| {
            let value = enums
                .asset_type
                .get(name)
                .unwrap_or_else(|| panic!("the recording names {name}"));
            value
                .parse::<i32>()
                .unwrap_or_else(|error| panic!("{name} is not an integer: {error}"))
        };
        assert_eq!(
            asset("Link"),
            i32::from(ASSET_TYPE_LINK),
            "1226's first comparison"
        );
        assert_eq!(
            asset("LinkFolder"),
            i32::from(ASSET_TYPE_LINK_FOLDER),
            "1226's second comparison"
        );
        let types: BTreeSet<i32> = enums
            .asset_type
            .values()
            .map(|value| value.parse::<i32>().expect("a recorded asset type"))
            .collect();
        assert_eq!(
            types.len(),
            enums.asset_type.len(),
            "the asset types are distinct"
        );
        assert_eq!(
            (
                types.len(),
                *types.first().expect("the recording names some"),
                *types.last().expect("the same")
            ),
            (28, -2, 59),
            "AssetType's own range, which is what an int outside it is a case for"
        );
        // What every recorded enum is declared over, and the assembly and version
        // that declare it. The values above cannot show this: a negative member
        // rules out an unsigned type but not `sbyte` against `short` against
        // `int`, and three of the row's casts turn on which. `plan_offer` narrows
        // the bucket's byte with `as i8` because 163 casts it to `AssetType`, and
        // `folder_type_defined` takes that `i8` because 1401 casts it again, so
        // both are the pin's behaviour only while `AssetType` is one signed byte
        // wide; a `short`- or `int`-declared enum would read the byte 200 as 200
        // and not as -56.
        for (name, ty, assembly, version) in [
            ("dialog", "Byte", "OpenMetaverse", "1.2.0.0"),
            ("assetType", "SByte", "OpenMetaverse.Types", "1.2.0.0"),
            ("folderType", "SByte", "OpenMetaverse.Types", "1.2.0.0"),
            ("inventoryType", "SByte", "OpenMetaverse.Types", "1.2.0.0"),
            ("permissionMask", "UInt32", "OpenSim.Framework", "1.3.0.0"),
            ("inventoryItemFlags", "UInt32", "OpenMetaverse", "1.2.0.0"),
        ] {
            let value = enums
                .underlying
                .get(name)
                .unwrap_or_else(|| panic!("the recording does not name {name}"));
            assert_eq!(
                (
                    value.r#type.as_str(),
                    value.assembly.as_str(),
                    value.version.as_deref()
                ),
                (ty, assembly, Some(version)),
                "{name} is declared over {ty} in {assembly} {version}"
            );
        }
        let flag = |name: &str| {
            let value = enums
                .inventory_item_flags
                .get(name)
                .unwrap_or_else(|| panic!("the recording names {name}"));
            value
                .parse::<u32>()
                .unwrap_or_else(|error| panic!("{name} is not an integer: {error}"))
        };
        // The five options 1376 clears, named by the pin's own enum and summed
        // here rather than written as a literal, so a swapped bit fails.
        let cleared = [
            "ObjectOverwriteBase",
            "ObjectOverwriteEveryone",
            "ObjectOverwriteGroup",
            "ObjectOverwriteNextOwner",
            "ObjectOverwriteOwner",
        ];
        assert_eq!(
            OVERWRITE_FLAGS,
            cleared.iter().map(|name| flag(name)).sum::<u32>(),
            "the five cleared options are the pin's five"
        );
        assert_eq!(
            OVERWRITE_FLAGS & flag("ObjectHasMultipleItems"),
            0,
            "bit 21 is ObjectHasMultipleItems and survives the mask"
        );
        // 1372: the slam bit the propagated branch sets.
        assert_eq!(
            flag("ObjectSlamPerm"),
            crate::take::ITEM_FLAG_SLAM_PERM,
            "the bit `copy_item` sets is the one the pin names"
        );
    }

    /// The cut [`text_field`] makes, against the pinned encoder's own output
    /// rather than against literals written beside the function.
    ///
    /// The recording is `tools/give-oracle`'s `text` block: it calls the pin's
    /// `Util.osUTF8Getbytes` at the two destinations `LLClientView.cs` 1206 and
    /// 1211 pass, over eleven inputs — the pair the cases above actually send,
    /// an empty text, a lone NUL, an embedded NUL that is not the end, a field
    /// whose last byte is already one, and the four truncations and character
    /// boundaries the two destinations make interesting. Both call sites take
    /// the position overload (`Util.cs` 2974), which the plain overload at 2958
    /// reaches with `pos` 0, and the position shifts where in the destination
    /// buffer the field lands and not what it holds.
    #[test]
    fn the_recorded_text_cuts_are_the_pinned_encoders() {
        use sha2::{Digest, Sha256};

        // The recorded inputs cut, so this raises both `im.viewer-*` ids. The
        // lock keeps those raises out of
        // `the_three_text_bounds_report_their_cuts`'s counting window.
        let _limits = crate::parcels::limits_lock();

        let text = fixture().text;
        // The two destinations are the call sites' own, so a change to either
        // constant fails here and not only in the bytes below.
        assert_eq!(
            text.name.max, NAME_MAX,
            "LLClientView.cs 1206's destination"
        );
        assert_eq!(
            text.message.max, MESSAGE_MAX,
            "LLClientView.cs 1211's destination"
        );
        assert_eq!(text.name.fields.len(), 11, "every recorded name field");
        assert_eq!(
            text.message.fields.len(),
            text.name.fields.len(),
            "both destinations are recorded over the same inputs"
        );

        for field in &text.name.fields {
            let shown = field.text.replace('\0', "\\0");
            let cut = text_field(&field.text, NAME_MAX, IM_VIEWER_NAME_BYTES);
            assert_eq!(
                cut.len(),
                field.length,
                "{shown:?}: the length the pinned encoder returned"
            );
            assert_eq!(
                upper_hex(&cut),
                field.hex.to_uppercase(),
                "{shown:?}: the bytes the pinned encoder wrote"
            );
        }

        for field in &text.message.fields {
            let shown = field.text.replace('\0', "\\0");
            let cut = text_field(&field.text, MESSAGE_MAX, IM_VIEWER_MESSAGE_BYTES);
            assert_eq!(
                cut.len(),
                field.length,
                "{shown:?}: the length the pinned encoder returned"
            );
            let digest = Sha256::digest(cut.as_slice());
            assert_eq!(
                upper_hex(digest.as_slice()),
                field.sha256.to_uppercase(),
                "{shown:?}: the bytes the pinned encoder wrote"
            );
        }
    }

    /// The incoming name decode, against the pinned `Util.FieldToString`'s own
    /// output rather than against literals written beside the function.
    ///
    /// The recording is `tools/give-oracle`'s `fieldToString` block: it calls
    /// the pin's `Util.FieldToString` over the byte arrays a viewer's
    /// `FromAgentName` field can carry — the three inputs the review of Q625
    /// named, the printable branch's other edges, and a field long enough to
    /// make the hex dump run to several rows. `ferroan_protocol`'s
    /// `field_to_string` is the port and the recorded outputs are what it has
    /// to reproduce.
    ///
    /// The dump's row separator is `Environment.NewLine` in the pin and the
    /// host's in the port, so both sides are compared with CRLF folded to LF:
    /// the recording is the Linux pin's and the port follows its own host the
    /// same way the pin does.
    #[test]
    fn the_recorded_field_to_string_is_the_pinned_decoder() {
        let fixture = fixture();
        assert!(
            !fixture.field_to_string.fields.is_empty(),
            "the recording carries no field-to-string inputs"
        );
        for field in &fixture.field_to_string.fields {
            let shown = field.text.replace('\0', "\\0");
            let folded = |text: &str| text.replace("\r\n", "\n");
            assert_eq!(
                folded(&ferroan_protocol::field_to_string(field.text.as_bytes())),
                folded(&field.output),
                "{shown:?}: the string the pinned decoder returned"
            );
        }
    }

    #[test]
    fn every_recorded_offer_replays() {
        // `given-long-name`, `given-wide-name` and `given-mixed-name` carry item
        // text past 255 bytes, so the element this test builds raises
        // `inventory.give-element-text`. The lock keeps those raises out of
        // `the_three_text_bounds_report_their_cuts`'s counting window.
        let _limits = crate::parcels::limits_lock();
        let fixture = fixture();
        assert!(
            fixture.cases.len() >= 30,
            "the recording carries {} cases",
            fixture.cases.len()
        );
        for case in &fixture.cases {
            let name = case.input.name.as_str();
            let input = &case.input;
            let expected = &case.expected;
            let offer = plan_offer(&bucket(input));
            // The rig records nothing of its own: it installs the presence
            // before it builds the module (`tools/give-oracle/Program.cs` 361
            // against 364), so `calls` is the module's own sequence and its
            // order is what the recording can show. A case that reaches a
            // service reads the sender's item at 1217 before anything is stored,
            // deleted, queued or sent; the five the module refuses at 163-164,
            // 174, 183 and 221 reach no service at all.
            let calls = expected.calls.as_slice();
            if let Some(read) = calls.iter().position(|call| call == "getItem") {
                assert_eq!(read, 0, "{name}: the read comes first");
            }
            if calls.is_empty() {
                assert!(
                    input.bucket_length < BUCKET_MIN,
                    "{name}: an empty recording is a short bucket"
                );
            } else if !calls.iter().any(|call| call == "getItem") {
                assert!(
                    calls.len() == 1 && calls[0] == "agentAlert",
                    "{name}: a module refusal records the alert alone"
                );
            }
            let store = calls.iter().position(|call| call == "addItem");
            for late in [
                "deleteItems",
                "bulkUpdate",
                "recipientMessage",
                "transferSend",
            ] {
                if let Some(at) = calls.iter().position(|call| call == late) {
                    // A late call with no store is the anomaly and not a pass.
                    // The pin stores before any hand-off, so a recording that
                    // shows one of these without an `addItem` ahead of it is not
                    // something the ordering guard can bless; `is_none_or` would
                    // have. Ten of the 36 cases carry no `addItem` at all: eight
                    // are refusals recording an agent alert, with or without the
                    // reads beside it, and the two whose bucket is shorter than
                    // 17 bytes or empty record nothing at all, 163-164 returning
                    // before the first read. Every one is a refusal, so requiring
                    // the store binds without excluding a case the pin can
                    // produce.
                    match store {
                        Some(stored) => {
                            assert!(stored < at, "{name}: {late} follows the store")
                        }
                        None => panic!("{name}: {late} with no `addItem` ahead of it"),
                    }
                }
            }
            assert!(
                expected.alerts.is_empty(),
                "{name}: the modal alert is the off-region failure, not here"
            );

            // 166: the recipient is the packet's `ToAgentID`, which the oracle
            // sets to its own recipient uuid — or to the sender's when the case
            // gives to oneself.
            let recipient = if input.self_recipient {
                sender()
            } else {
                recipient()
            };
            let (copy, alert) = match offer {
                Offer::Short => (None, None),
                Offer::Folder => {
                    // P5.33 (Q626) owns the folder branch and the recording
                    // carries no folder bucket, so nothing here answers it.
                    panic!("{name}: the recording carries a folder bucket");
                }
                Offer::Link => (None, Some(REFUSE_LINK.to_owned())),
                Offer::ZeroItem => (None, Some(REFUSE_NO_ITEM.to_owned())),
                Offer::Item(item_id) => {
                    assert_eq!(item_id, source_item(), "{name}: the bucket's id");
                    item_outcome(input, expected, recipient, name)
                }
            };

            let recorded_alerts: Vec<&str> =
                expected.agent_alerts.iter().map(String::as_str).collect();
            match &alert {
                Some(text) => assert_eq!(recorded_alerts, [text.as_str()], "{name}: the alert"),
                None => assert!(
                    recorded_alerts.is_empty(),
                    "{name}: the recording alerts with {recorded_alerts:?}"
                ),
            }

            let Some(copy) = copy else {
                assert!(
                    expected.added.is_empty() && expected.elements.is_empty(),
                    "{name}: a refused offer stores nothing"
                );
                continue;
            };

            // The stored copy and the bulk-updated one are the same item.
            // `folder-add-fails` and `folder-add-fails-no-copy` are the cases
            // that store twice: the pin's fallback re-resolves the folder and
            // adds the same object again (`Scene.Inventory.cs` 625-652), and
            // the oracle records every `AddItem`. Ferroan's drive stores twice
            // on a refusal the same way (`crates/ferroan-region/src/give_drive.rs`'s
            // `add_inventory_item`), so the last record is the one to compare.
            let stored = if input.add_item_fails {
                assert_eq!(expected.added.len(), 2, "{name}: the fallback added twice");
                assert_eq!(
                    expected.added[0], expected.added[1],
                    "{name}: the same item"
                );
                &expected.added[1]
            } else {
                assert_eq!(expected.added.len(), 1, "{name}: one stored copy");
                &expected.added[0]
            };
            // 238-241: only a recipient in the region is told of the copy.
            assert_eq!(
                expected.bulk_updates.len(),
                usize::from(input.present),
                "{name}: the bulk update"
            );
            assert_item(name, stored, &copy, input);
            if input.present {
                assert_item(name, &expected.bulk_updates[0], &copy, input);
            }
            assert_eq!(
                expected.elements.len(),
                usize::from(input.present),
                "{name}: the queued element"
            );
            if input.present {
                assert_element(name, &expected.elements[0], &copy, recipient);
            }
            assert_removed(name, expected, input);
            assert_message(name, expected, &copy, input, recipient);
        }
    }

    /// The scene's half of one admitted item: the copy, or the refusal. The
    /// two refusals the worker produces — a missing item and a folder neither
    /// lookup found — are mapped here to the text they post, because the
    /// recording carries the alert and not which side raised it;
    /// `give_drive`'s test is what pins their order against the service.
    fn item_outcome(
        input: &Input,
        expected: &Expected,
        recipient: Uuid,
        name: &str,
    ) -> (Option<GiveCopy>, Option<String>) {
        if input.missing_item {
            assert!(
                expected.added.is_empty(),
                "{name}: a missing item stores nothing"
            );
            return (None, Some(refuse_item_not_found(source_item())));
        }
        let source = GiveSource {
            asset_id: source_asset(),
            name: input.item_name.clone(),
            description: input.item_description.clone(),
            asset_type: input.item_type,
            inv_type: input.item_inv_type,
            current_permissions: input.item_current,
            next_permissions: input.item_next,
            everyone_permissions: input.item_everyone,
            base_permissions: input.item_base,
            group_permissions: input.item_group,
            flags: input.item_flags,
            creator_id: creator().to_string(),
            creator_data: String::new(),
            owner: if input.owned_by_other {
                pinned("000000000003")
            } else {
                sender()
            },
        };
        let draw = CopyInput {
            recipient,
            sender: sender(),
            folder: Uuid::nil(),
            propagate: input.propagate,
            bypass: input.bypass,
            id: Uuid::from_u128(0x625),
            creation_date: 1_700_000_123,
        };
        match copy_item(&source, &draw) {
            Err(text) => {
                assert!(
                    expected.added.is_empty(),
                    "{name}: a refused copy stores nothing"
                );
                (None, Some(text))
            }
            Ok(mut copy) => {
                // 1398-1421: the folder the copy lands in. The recording says
                // which one, so this reads it rather than re-deriving it.
                copy.folder = if expected.added.is_empty() {
                    assert!(
                        input.no_folder_for_type && input.no_root_folder,
                        "{name}: the recording stores no copy"
                    );
                    Uuid::nil()
                } else {
                    let folder = Uuid::parse_str(&expected.added[0].folder)
                        .unwrap_or_else(|_| panic!("{}: the recorded folder", name));
                    // The two folders the oracle's service serves, so a copy
                    // that landed anywhere else would mean Ferroan resolved a
                    // folder the recording never offered.
                    assert!(
                        folder == object_folder() || folder == root_folder(),
                        "{name}: the recorded folder is neither the type's nor the root's"
                    );
                    folder
                };
                if copy.folder.is_nil() {
                    return (None, Some(REFUSE_NO_FOLDER.to_owned()));
                }
                (Some(copy), None)
            }
        }
    }

    fn assert_item(name: &str, recorded: &Recorded, copy: &GiveCopy, input: &Input) {
        assert!(recorded.id_generated, "{name}: the pin drew a new id");
        assert_ne!(copy.id, source_item(), "{name}: not the source's id");
        assert!(!copy.id.is_nil(), "{name}: not nil");
        assert_eq!(recorded.asset_id, copy.asset_id.to_string(), "{name}");
        assert_eq!(recorded.folder, copy.folder.to_string(), "{name}: folder");
        assert_eq!(recorded.owner, copy.owner.to_string(), "{name}: owner");
        assert_eq!(recorded.name, copy.name, "{name}: name");
        assert_eq!(
            recorded.description, copy.description,
            "{name}: description"
        );
        assert_eq!(recorded.asset_type, copy.asset_type, "{name}: asset type");
        assert_eq!(recorded.inv_type, copy.inv_type, "{name}: inv type");
        assert_eq!(recorded.creator_id, copy.creator_id, "{name}: creator");
        assert_eq!(
            recorded.creator_data, copy.creator_data,
            "{name}: creator data"
        );
        assert_eq!(
            recorded.current_permissions, copy.current_permissions,
            "{name}: the owner mask"
        );
        assert_eq!(
            recorded.base_permissions, copy.base_permissions,
            "{name}: the base mask"
        );
        assert_eq!(
            recorded.next_permissions, copy.next_permissions,
            "{name}: the next-owner mask"
        );
        assert_eq!(
            recorded.every_one_permissions, copy.everyone_permissions,
            "{name}: the everyone mask"
        );
        assert_eq!(
            recorded.group_permissions, copy.group_permissions,
            "{name}: the group mask"
        );
        assert_eq!(recorded.flags, copy.flags, "{name}: the flags");
        assert_eq!(
            recorded.group_id,
            copy.group_id.to_string(),
            "{name}: group"
        );
        assert_eq!(
            recorded.group_owned, copy.group_owned,
            "{name}: group owned"
        );
        assert_eq!(recorded.sale_type, copy.sale_type, "{name}: sale type");
        assert_eq!(recorded.sale_price, copy.sale_price, "{name}: sale price");
        // The stamp is the worker's, and the source carries no date at all:
        // those two flags are what the recording says about it.
        assert!(
            recorded.creation_date_is_now,
            "{name}: the copy is stamped when it is built"
        );
        assert!(
            !recorded.creation_date_from_source,
            "{name}: not the source's date"
        );
        assert_eq!(
            recorded.experience_id,
            Uuid::nil().to_string(),
            "{name}: no experience on a stock region"
        );
        // The source's own sale fields never reach the copy (1424-1427).
        assert_eq!(copy.sale_price, 0, "{name}: the sale is cleared");
        assert_eq!(copy.sale_type, 0, "{name}: the sale type is cleared");
        let _ = (input.sale_price, input.sale_type);
    }

    fn assert_element(name: &str, recorded: &str, copy: &GiveCopy, recipient: Uuid) {
        let transaction = Uuid::from_u128(0x725);
        // The bulk mask, not the create-update one: `tokenise` below asserts
        // the element carries this value, and the recording strips the
        // element's own CRC to `«crc»` (`tools/give-oracle/Program.cs`
        // 602-603), so this is the only place the element's CRC is checked.
        let crc = crate::create_update::inventory_crc(
            copy.inv_type as i8,
            copy.asset_type as i8,
            copy.asset_id,
            copy.group_id,
            copy.owner,
            creator_uuid(&copy.creator_id),
            copy.id,
            copy.folder,
            crate::create_update::BULK_FULL_MASK_PERMISSIONS,
        );
        // 2855-2859: the queue is handed the viewer's own agent id, which is
        // the recipient the copy was made for.
        let mut element = bulk_update_element(recipient, transaction, copy);
        tokenise(&mut element, "ItemID", &copy.id.to_string(), ID);
        tokenise(
            &mut element,
            "TransactionID",
            &transaction.to_string(),
            TRANSACTION,
        );
        tokenise(
            &mut element,
            "CreationDate",
            &copy.creation_date.to_string(),
            DATE,
        );
        use base64::{Engine as _, engine::general_purpose::STANDARD};
        tokenise(
            &mut element,
            "CRC",
            &STANDARD.encode(crc.to_be_bytes()),
            CRC,
        );
        assert_eq!(
            element, recorded,
            "{name}: the bulk-update element, byte for byte"
        );
        // The four tokens are the recording's own, so an element that carried
        // the wrong id, stamp or CRC would have failed the assertions above
        // rather than canonicalising into agreement.
        assert!(element.contains(ID), "{name}: the copy's id");
        assert!(element.contains(CRC), "{name}: the CRC");
    }

    fn assert_removed(name: &str, expected: &Expected, input: &Input) {
        let source = GiveSource {
            asset_id: source_asset(),
            name: input.item_name.clone(),
            description: input.item_description.clone(),
            asset_type: input.item_type,
            inv_type: input.item_inv_type,
            current_permissions: input.item_current,
            next_permissions: input.item_next,
            everyone_permissions: input.item_everyone,
            base_permissions: input.item_base,
            group_permissions: input.item_group,
            flags: input.item_flags,
            creator_id: creator().to_string(),
            creator_data: String::new(),
            owner: sender(),
        };
        let removed = removes_source(&source, input.bypass);
        if removed {
            assert_eq!(
                expected.deleted,
                vec![format!("{}:{}", sender(), source_item())],
                "{name}: the no-copy source is removed by the sender"
            );
        } else {
            assert!(
                expected.deleted.is_empty(),
                "{name}: the source is kept, as the recording says"
            );
        }
        // The removal is the last service call, before the bulk update.
        let calls = &expected.calls;
        if removed {
            let delete = calls
                .iter()
                .position(|call| call == "deleteItems")
                .unwrap_or_else(|| panic!("{name}: no delete was recorded"));
            let add = calls
                .iter()
                .position(|call| call == "addItem")
                .unwrap_or_else(|| panic!("{name}: no add was recorded"));
            let bulk = calls
                .iter()
                .position(|call| call == "bulkUpdate")
                .unwrap_or_else(|| panic!("{name}: no bulk update was recorded"));
            assert!(
                add < delete && delete < bulk,
                "{name}: add, then delete, then bulk"
            );
        }
    }

    fn assert_message(
        name: &str,
        expected: &Expected,
        copy: &GiveCopy,
        input: &Input,
        recipient: Uuid,
    ) {
        let built = bucket(input);
        // 251: the byte the frame reads where `plan_offer` admitted the bucket.
        // This case reached here as `Offer::Item`, so the bucket is long enough.
        assert!(
            built.len() >= BUCKET_REWRITTEN,
            "{name}: the bucket carries the byte the rewritten one reads"
        );
        let asset_type = built[0];
        let offer = InventoryOffer {
            sender: sender(),
            recipient,
            from_name: "Fixture Sender".to_owned(),
            message: "here you go".to_owned(),
            position: [120.0, 130.0, 25.0],
            from_group: false,
        };
        let job = GiveJob {
            asset_type,
            offer,
            item_id: source_item(),
            timestamp: 1_700_000_456,
        };
        let message = instant_message(&job, copy, pinned("000000000060"), 4242);
        let recorded = if input.present {
            assert!(
                expected.transferred.is_empty(),
                "{name}: a recipient in the region is not handed to the transfer module"
            );
            assert_eq!(expected.recipient_messages.len(), 1, "{name}: one message");
            &expected.recipient_messages[0]
        } else {
            assert!(
                expected.recipient_messages.is_empty(),
                "{name}: an absent recipient is not sent to directly"
            );
            assert_eq!(expected.transferred.len(), 1, "{name}: one transferred");
            assert!(
                !expected.calls.iter().any(|call| call == "bulkUpdate"),
                "{name}: no bulk update for an absent recipient"
            );
            &expected.transferred[0]
        };
        assert_eq!(recorded.from_agent_id, sender().to_string(), "{name}: from");
        assert_eq!(
            recorded.from_agent_name, job.offer.from_name,
            "{name}: name"
        );
        assert_eq!(
            recorded.to_agent_id,
            job.offer.recipient.to_string(),
            "{name}: to"
        );
        assert_eq!(
            recorded.dialog, DIALOG_INVENTORY_OFFERED,
            "{name}: the dialog is carried through"
        );
        assert_eq!(recorded.from_group, job.offer.from_group, "{name}: group");
        assert_eq!(recorded.message, job.offer.message, "{name}: message");
        assert_eq!(
            recorded.session_id, ID,
            "{name}: the session id is the token"
        );
        assert_eq!(
            message.message_block.id, copy.id,
            "{name}: the session id names the copy"
        );
        // 256 and 262: the module writes 0 in both branches.
        assert_eq!(recorded.offline, 0, "{name}: offline");
        assert_eq!(message.message_block.offline, 0, "{name}: offline");
        assert_eq!(recorded.position, job.offer.position, "{name}: position");
        assert_eq!(
            recorded.parent_estate_id, 4242,
            "{name}: the estate id the pin's scene carried"
        );
        assert_eq!(message.message_block.parent_estate_id, 4242, "{name}");
        assert_eq!(
            recorded.region_id,
            pinned("000000000060").to_string(),
            "{name}"
        );
        assert_eq!(
            message.message_block.region_id,
            pinned("000000000060"),
            "{name}: the region id"
        );
        assert!(recorded.timestamp_set, "{name}: the stamp is set");
        assert_eq!(message.message_block.timestamp, 1_700_000_456, "{name}");
        // 250-252: the rewritten bucket, the asset type byte and the copy id.
        assert_eq!(recorded.bucket_length, BUCKET_REWRITTEN, "{name}: length");
        assert_eq!(message.message_block.binary_bucket.len(), BUCKET_REWRITTEN);
        assert_eq!(
            recorded.binary_bucket,
            format!("06{ID_HEX}"),
            "{name}: token"
        );
        let built = message.message_block.binary_bucket.clone();
        assert_eq!(built[0], input.bucket_type, "{name}: the asset type byte");
        assert_eq!(
            Uuid::from_bytes(built[1..].try_into().expect("sixteen bytes")),
            copy.id,
            "{name}: the bucket names the copy"
        );
        assert_eq!(
            upper_hex(&built),
            recorded
                .binary_bucket
                .replace(ID_HEX, &upper_hex(copy.id.as_bytes())),
            "{name}: the bucket's bytes"
        );
    }
}
