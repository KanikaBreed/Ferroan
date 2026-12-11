/*
 * Copyright (c) Contributors, http://opensimulator.org/
 * See CONTRIBUTORS.TXT for a full list of copyright holders.
 *
 * Redistribution and use in source and binary forms, with or without
 * modification, are permitted provided that the following conditions are met:
 *     * Redistributions of source code must retain the above copyright
 *       notice, this list of conditions and the following disclaimer.
 *     * Redistributions in binary form must reproduce the above copyright
 *       notice, this list of conditions and the following disclaimer in the
 *       documentation and/or other materials provided with the distribution.
 *     * Neither the name of the OpenSimulator Project nor the
 *       names of its contributors may be used to endorse or promote products
 *       derived from this software without specific prior written permission.
 *
 * THIS SOFTWARE IS PROVIDED BY THE DEVELOPERS ``AS IS'' AND ANY
 * EXPRESS OR IMPLIED WARRANTIES, INCLUDING, BUT NOT LIMITED TO, THE IMPLIED
 * WARRANTIES OF MERCHANTABILITY AND FITNESS FOR A PARTICULAR PURPOSE ARE
 * DISCLAIMED. IN NO EVENT SHALL THE CONTRIBUTORS BE LIABLE FOR ANY
 * DIRECT, INDIRECT, INCIDENTAL, SPECIAL, EXEMPLARY, OR CONSEQUENTIAL DAMAGES
 * (INCLUDING, BUT NOT LIMITED TO, PROCUREMENT OF SUBSTITUTE GOODS OR SERVICES;
 * LOSS OF USE, DATA, OR PROFITS; OR BUSINESS INTERRUPTION) HOWEVER CAUSED AND
 * ON ANY THEORY OF LIABILITY, WHETHER IN CONTRACT, STRICT LIABILITY, OR TORT
 * (INCLUDING NEGLIGENCE OR OTHERWISE) ARISING IN ANY WAY OUT OF THE USE OF THIS
 * SOFTWARE, EVEN IF ADVISED OF THE POSSIBILITY OF SUCH DAMAGE.
 */

/*
 * Copyright (c) 2006-2016, openmetaverse.co
 * All rights reserved.
 *
 * - Redistribution and use in source and binary forms, with or without
 *   modification, are permitted provided that the following conditions are met:
 *
 * - Redistributions of source code must retain the above copyright notice, this
 *   list of conditions and the following disclaimer.
 * - Neither the name of the openmetaverse.co nor the names
 *   of its contributors may be used to endorse or promote products derived from
 *   this software without specific prior written permission.
 *
 * THIS SOFTWARE IS PROVIDED BY THE COPYRIGHT HOLDERS AND CONTRIBUTORS "AS IS"
 * AND ANY EXPRESS OR IMPLIED WARRANTIES, INCLUDING, BUT NOT LIMITED TO, THE
 * IMPLIED WARRANTIES OF MERCHANTABILITY AND FITNESS FOR A PARTICULAR PURPOSE
 * ARE DISCLAIMED. IN NO EVENT SHALL THE COPYRIGHT OWNER OR CONTRIBUTORS BE
 * LIABLE FOR ANY DIRECT, INDIRECT, INCIDENTAL, SPECIAL, EXEMPLARY, OR
 * CONSEQUENTIAL DAMAGES (INCLUDING, BUT NOT LIMITED TO, PROCUREMENT OF
 * SUBSTITUTE GOODS OR SERVICES; LOSS OF USE, DATA, OR PROFITS; OR BUSINESS
 * INTERRUPTION) HOWEVER CAUSED AND ON ANY THEORY OF LIABILITY, WHETHER IN
 * CONTRACT, STRICT LIABILITY, OR TORT (INCLUDING NEGLIGENCE OR OTHERWISE)
 * ARISING IN ANY WAY OUT OF THE USE OF THIS SOFTWARE, EVEN IF ADVISED OF THE
 * POSSIBILITY OF SUCH DAMAGE.
 */

// Ferroan port of the copy-to-inventory reply. It follows these C# sources:
//   Source/OpenSim.Region.ClientStack.LindenUDP/LLClientView.cs:
//     SendInventoryItemCreateUpdate (2861–2920)
//   OpenMetaverse/Helpers.cs: InventoryCRC (443–477)
//   OpenMetaverse.Types/UUID.cs: the struct layout (46–72), the little-endian
//     string parse (203–235) and CRC (599–602)
//   OpenMetaverse.Types/UtilsConversions.cs: StringToBytes (1990–2001),
//     osUTF8GetBytesCount (2448–2488) and osUTF8Getbytes (2029–2060)
//   OpenSim-NGC/OpenSim-Tranquillity @ 7dbaf74dd6d4c520d31875b7e37a31fade29323a
//   OpenSim-NGC/libopenmetaverse @ a3596616c1c8cf23d2cfb9c71e0b0b4dd36d7d6b
// Ferroan changes: Copyright (c) 2026 Ferroan contributors,
// SPDX-License-Identifier: MIT

//! The `UpdateCreateInventoryItem` reply one copied item ends with (Q213,
//! P2.8d2). `CopyBundleToInventory` answers every item it adds
//! (`InventoryAccessModule.cs` 623–640): the deleter's own client when the
//! item owner is the deleter, and the item owner's presence otherwise. This
//! module builds the packet `SendInventoryItemCreateUpdate`
//! (`LLClientView.cs` 2867–2920) writes: `AgentData` names the recipient and
//! approves the item, the one `InventoryData` block carries the item's fields
//! with the name and description through `Util.StringToBytes256`, and the
//! trailing CRC is `Helpers.InventoryCRC` over the call site's fixed
//! arguments.
//!
//! The CRC's permission, sale and date arguments are the call site's
//! constants (`LLClientView.cs` 2909–2915: creation date 1000, sale type 0,
//! sale price 100, flags 1 and the full permission mask four times), not the
//! item's stored values; the sale type term stays zero and is not carried.
//! `UUID.CRC()` sums the struct's four 32-bit words; its parser writes each of
//! the first three hex groups' byte pairs reversed within the group and the
//! last two in order (`UUID.cs` 203–235), so on the little-endian hosts this
//! runs on the sum reads the first group big-endian, the second and third
//! groups pair-swapped little-endian, and the last two plain little-endian,
//! over the string-order bytes the `uuid` crate returns. The take oracle
//! records the pinned library's own sums — its `InventoryCRC` over zero ids,
//! over each of the call's six uuid arguments set on its own, over all six at
//! once, and every fixture uuid's `UUID.CRC()` — so the replay pins this
//! reading and the term set with it. The sum is symmetric in the six ids, so
//! which item field feeds which parameter cannot move the wire CRC.
//!
//! The packet is reliable and zero-coded (`UpdateCreateInventoryItemPacket`'s
//! constructor sets both; the template says the same). C# writes it on the
//! `Asset` throttle category; Ferroan's circuit carries every avatar packet
//! but the coarse and stats ones on the task outbox, so the reply rides that
//! one and the divergence stays recorded (docs/found/Q213.md).

use ferroan_diag::{Action, Hit, Kind, OBJECT_CREATE_UPDATE_TEXT, hit};
use uuid::Uuid;

/// `FULL_MASK_PERMISSIONS` as `SendInventoryItemCreateUpdate` declares it
/// (`LLClientView.cs` 2869): the eight hex F its CRC call site (2909-2915)
/// passes at the four permission arguments.
pub(crate) const FULL_MASK_PERMISSIONS: u32 = 0x7fff_ffff;
/// `FULL_MASK_PERMISSIONS` as `SendBulkUpdateInventoryItem` declares it
/// (`EventQueueGetHandlers.cs` 468): **seven** hex F, not eight, and the same
/// name in both methods. Its CRC call site (505-512) passes this value at the
/// four permission arguments, so the two methods' elements carry CRCs that
/// differ by `4 * (0x7fff_ffff - 0x07ff_ffff)` modulo 2^32.
///
/// Measured against the pinned library rather than inferred from either
/// spelling: `Helpers.InventoryCRC` adds all four to its running sum, and over
/// the recording's fixed ids (`tools/give-oracle/Program.cs` 52-60, 747-749,
/// `InvType` 6, `AssetType` 6) it returns 234882773 (`0x0E0006D5`) at
/// `0x7fff_ffff` and 771753685 (`0x2E0006D5`) at `0x07ff_ffff` — a difference
/// of `0x20000000`, the same `0xE0000000` the four terms lose going down,
/// read the other way round. The first is the value the give fixture's `crc`
/// block records.
pub(crate) const BULK_FULL_MASK_PERMISSIONS: u32 = 0x07ff_ffff;
/// The CRC call site's fixed creation date and sale price
/// (`LLClientView.cs` 2909–2915). Its sale type is 0, so the
/// `(uint)saleType * 0x07073096` term stays zero and is not carried.
const CRC_CREATION_DATE: u32 = 1000;
const CRC_SALE_PRICE: u32 = 100;
/// `Flags = Item.Flags & 0x2000ff`, the same mask at both bulk-update and
/// create-update call sites (`LLClientView.cs` 2901 and
/// `EventQueueGetHandlers.cs` 503). It keeps the low byte and bit 21, so the
/// slam bit (256) a given copy carries is masked out of the wire field.
pub(crate) const WIRE_FLAGS_MASK: u32 = 0x0020_00ff;
/// `Util.StringToBytes256` (`Util.cs` 2880–2883): `Utils.StringToBytes` with
/// a maximum that includes the terminator, so the text holds 254 bytes.
const TEXT_MAX_WITH_NUL: usize = 255;

/// One copied item's reply payload, as the frame's copy worker posts it: the
/// fields `SendInventoryItemCreateUpdate` reads off the added
/// `InventoryItemBase` (`LLClientView.cs` 2879–2907). The item id, asset id
/// and folder are the ones the worker's add used; the folder is the final one
/// `Scene.AddInventoryItem` left it in when a fallback moved it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CreateUpdateItem {
    pub item_id: Uuid,
    pub asset_id: Uuid,
    pub folder: Uuid,
    /// `Item.CreatorIdAsUuid` (`InventoryItemBase.cs` 95–106): the creator
    /// text parsed as a uuid, zero when it does not parse.
    pub creator_id: Uuid,
    /// `Item.Owner`: the item owner the plan computed, which for a delete is
    /// the object owner or the last owner, not the deleter.
    pub owner_id: Uuid,
    /// `Item.GroupID` and `Item.GroupOwned`: the copy path sets neither, so
    /// the pin's item carries the zero id and false.
    pub group_id: Uuid,
    pub group_owned: bool,
    /// `Item.BasePermissions`, `Item.CurrentPermissions` (the wire
    /// `OwnerMask`), `Item.GroupPermissions`, `Item.EveryOnePermissions` and
    /// `Item.NextPermissions` (the wire `NextOwnerMask`), as `AddPermissions`
    /// computed them.
    pub base_mask: u32,
    pub owner_mask: u32,
    pub group_mask: u32,
    pub everyone_mask: u32,
    pub next_owner_mask: u32,
    /// `(sbyte)Item.AssetType` and `(sbyte)Item.InvType`.
    pub asset_type: i8,
    pub inv_type: i8,
    /// `Item.Flags` before the packet's `& 0x2000ff`.
    pub flags: u32,
    pub sale_type: u8,
    pub sale_price: i32,
    pub name: String,
    pub description: String,
    /// `Item.CreationDate`, the unix seconds the worker stamped.
    pub creation_date: i32,
}

/// `SendInventoryItemCreateUpdate` (2867–2920) for `agent`, the recipient the
/// frame resolved. One `InventoryData` block: C# allocates a one-block array
/// and writes the item into it. The header is reliable and zero-coded, as the
/// packet class's constructor and the template say.
pub fn create_update_packet(
    agent: Uuid,
    item: &CreateUpdateItem,
) -> ferroan_protocol::msgs::UpdateCreateInventoryItem {
    use ferroan_protocol::msgs::update_create_inventory_item::{AgentData, InventoryData};
    let crc = inventory_crc(
        item.inv_type,
        item.asset_type,
        item.asset_id,
        item.group_id,
        item.owner_id,
        item.creator_id,
        item.item_id,
        item.folder,
        FULL_MASK_PERMISSIONS,
    );
    ferroan_protocol::msgs::UpdateCreateInventoryItem {
        agent_data: AgentData {
            agent_id: agent,
            sim_approved: true,
            transaction_id: Uuid::nil(),
        },
        inventory_data: vec![InventoryData {
            item_id: item.item_id,
            folder_id: item.folder,
            callback_id: 0,
            creator_id: item.creator_id,
            owner_id: item.owner_id,
            group_id: item.group_id,
            base_mask: item.base_mask,
            owner_mask: item.owner_mask,
            group_mask: item.group_mask,
            everyone_mask: item.everyone_mask,
            next_owner_mask: item.next_owner_mask,
            group_owned: item.group_owned,
            asset_id: item.asset_id,
            type_: item.asset_type,
            inv_type: item.inv_type,
            flags: item.flags & WIRE_FLAGS_MASK,
            sale_type: item.sale_type,
            sale_price: item.sale_price,
            name: text_field(&item.name),
            description: text_field(&item.description),
            creation_date: item.creation_date,
            crc,
        }],
        omitted_trailing_blocks: 0,
    }
}

/// `Helpers.InventoryCRC` (OpenMetaverse `Helpers.cs` 443–477) as the two pin
/// call sites pass it: `SendInventoryItemCreateUpdate` (`LLClientView.cs`
/// 2909–2915) and `SendBulkUpdateInventoryItem` (`EventQueueGetHandlers.cs`
/// 505–512). The six ids vary with the item; the masks, the flags, the
/// creation date, the sale type and the sale price are the call site's
/// constants, and the four permission masks are the one that differs between
/// them, so [`inventory_crc`] takes that mask as its ninth argument rather
/// than fixing it here. Every addition wraps, as C# `uint` addition does. The take oracle's replay compares it against the
/// fixture's recorded sums: the zero-ids one, one with each uuid argument set
/// on its own, and one with all six at once.
// The pinned library's single overload takes sixteen arguments, six of them
// `UUID` — `assetID`, `groupID`, `ownerID`, `creatorID`, `itemID`, `folderID`,
// the sale price being the `int` between `groupID` and `ownerID` — and none of
// them optional. The port keeps the six ids and the two type bytes and fixes
// the call site's constants: the creation date 1000, the sale type 0, the
// sale price 100 and the flags 1, plus the four permission masks, which are
// the call site's own and are passed in. Six plus two plus eight is sixteen,
// and eight parameters plus the mask remain. The sale type's
// `(uint)saleType * 0x07073096` term is zero at this call site, so it is not
// carried. The sum is symmetric in the six ids, so which item field feeds
// which argument cannot move the wire CRC; what the per-argument sums pin is
// the term set — a term dropped, added twice, or not a uuid sum at all.
#[allow(clippy::too_many_arguments)]
pub(crate) fn inventory_crc(
    inv_type: i8,
    type_: i8,
    asset_id: Uuid,
    group_id: Uuid,
    owner_id: Uuid,
    creator_id: Uuid,
    item_id: Uuid,
    folder_id: Uuid,
    mask: u32,
) -> u32 {
    let mut crc = 0u32;
    // The ids: asset, folder, item, creator, owner, group.
    crc = crc.wrapping_add(uuid_crc(asset_id));
    crc = crc.wrapping_add(uuid_crc(folder_id));
    crc = crc.wrapping_add(uuid_crc(item_id));
    crc = crc.wrapping_add(uuid_crc(creator_id));
    crc = crc.wrapping_add(uuid_crc(owner_id));
    crc = crc.wrapping_add(uuid_crc(group_id));
    // The four permission arguments — everyone, next owner, group and owner,
    // the order the pinned library's parameter names give them — all the mask
    // the call site declares.
    crc = crc.wrapping_add(mask);
    crc = crc.wrapping_add(mask);
    crc = crc.wrapping_add(mask);
    crc = crc.wrapping_add(mask);
    // Flags 1, the two type bytes sign-extended as C# casts them, then the
    // date and the price.
    crc = crc.wrapping_add(1);
    crc = crc.wrapping_add(inv_type as u32);
    crc = crc.wrapping_add(type_ as u32);
    crc = crc.wrapping_add(CRC_CREATION_DATE);
    crc = crc.wrapping_add(CRC_SALE_PRICE);
    crc
}

/// `UUID.CRC()` (OpenMetaverse `UUID.cs` 599–602): `(uint)a + (uint)intb +
/// (uint)intc + (uint)intd`. The struct overlays the four words at offsets 0,
/// 4, 8 and 12, and its little-endian parse writes each of the first three
/// hex groups' byte pairs reversed within the group — `bytea3` at offset 3 is
/// the string's first byte and `bytea0` at offset 0 its last (`UUID.cs`
/// 203–215), `byteb1` at offset 5 is the second group's first byte and
/// `bytec1` at offset 7 the third group's first — while the fourth and fifth
/// groups land in order (230–235). Reading the words little-endian on the
/// host therefore sums the first group big-endian, the second and third
/// groups pair-swapped little-endian, and the last two plain little-endian,
/// over the string-order bytes the `uuid` crate returns. The take oracle
/// records the pinned library's own sums, which pin the reading.
pub(crate) fn uuid_crc(id: Uuid) -> u32 {
    let s = id.as_bytes();
    u32::from_be_bytes([s[0], s[1], s[2], s[3]])
        .wrapping_add(u32::from_le_bytes([s[5], s[4], s[7], s[6]]))
        .wrapping_add(u32::from_le_bytes([s[8], s[9], s[10], s[11]]))
        .wrapping_add(u32::from_le_bytes([s[12], s[13], s[14], s[15]]))
}

/// `Util.StringToBytes256` → `Utils.StringToBytes(str, 255)`
/// (`UtilsConversions.cs` 1990–2001): the UTF-8 text cut on a character
/// boundary at 254 bytes, a U+0000 ending the text before it is encoded, one
/// NUL appended, and nothing written an empty field. The same conversion
/// `frame.rs`'s `message_field` ports for the chat fields; the limit id here
/// is this packet's own (`object.create-update-text`).
fn text_field(text: &str) -> Vec<u8> {
    if text.is_empty() {
        return Vec::new();
    }
    let room = TEXT_MAX_WITH_NUL - 1;
    let mut out = Vec::new();
    let mut cut = false;
    for ch in text.chars() {
        if ch == '\0' {
            break;
        }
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
            id: OBJECT_CREATE_UPDATE_TEXT,
            kind: Kind::Hard,
            configured: TEXT_MAX_WITH_NUL as u64,
            observed: u64::try_from(text.len()).unwrap_or(u64::MAX),
            action: Action::Truncate,
            route: "create-update",
            agent_id: None,
        });
    }
    if out.is_empty() {
        return Vec::new();
    }
    out.push(0);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The word sum over a pinned uuid, hand-computed from the struct layout:
    /// `00000000-0000-4000-8000-000000000001` reads 0, 0x40000000, 0x80 and
    /// 0x01000000 — the third group's `40` lands at the pair-swapped word's
    /// top byte. The take oracle records the pinned library's own sum for
    /// this uuid (1090519168), so the replay pins the reading.
    #[test]
    fn uuid_crc_reads_the_first_group_big_endian_and_the_middle_pair_swapped() {
        let id = Uuid::parse_str("00000000-0000-4000-8000-000000000001").unwrap();
        assert_eq!(uuid_crc(id), 0x4000_0000 + 0x0000_0080 + 0x0100_0000);
        assert_eq!(uuid_crc(Uuid::nil()), 0);
    }

    /// A 254-byte cut on a character boundary, the NUL appended, an embedded
    /// NUL ending the text, and nothing written an empty field — the
    /// `StringToBytes(str, 255)` conversions (`UtilsConversions.cs`
    /// 1990–2001, 2448–2488).
    #[test]
    fn text_field_cuts_at_254_bytes_and_terminates() {
        assert!(text_field("").is_empty());
        assert_eq!(text_field("box"), vec![b'b', b'o', b'x', 0]);
        let long = "d".repeat(300);
        let cut = text_field(&long);
        assert_eq!(cut.len(), TEXT_MAX_WITH_NUL);
        assert_eq!(&cut[..254], &long.as_bytes()[..254]);
        assert_eq!(cut[254], 0);
        // A multibyte character the cut would split is dropped whole: 127
        // two-byte characters fill the room exactly.
        let wide = "é".repeat(200);
        let wide_cut = text_field(&wide);
        assert_eq!(wide_cut.len(), TEXT_MAX_WITH_NUL);
        assert_eq!(&wide_cut[..254], "é".repeat(127).as_bytes());
        // A leading NUL writes nothing, as the count returning zero does.
        assert!(text_field("\0abc").is_empty());
        assert_eq!(text_field("ab\0cd"), vec![b'a', b'b', 0]);
    }

    /// The CRC over all-zero ids is the call site's constants alone: four
    /// full masks, flags 1, the two type bytes, the date and the price, every
    /// addition wrapping as C# `uint` addition does.
    ///
    /// The expected value is the literal the pinned module recorded, not a sum
    /// this module recomputes from its own constants. A recomputed one moves
    /// together with `FULL_MASK_PERMISSIONS`, `CRC_CREATION_DATE` and
    /// `CRC_SALE_PRICE`, so a constant mis-transcribed from
    /// `LLClientView.cs` 2909–2915 could not fail here; the recorded 1109 can.
    #[test]
    fn inventory_crc_of_zero_ids_is_the_call_sites_constants() {
        let zero = Uuid::nil();
        let crc = inventory_crc(
            6,
            6,
            zero,
            zero,
            zero,
            zero,
            zero,
            zero,
            FULL_MASK_PERMISSIONS,
        );
        // `fixtures/take/cases.json`'s `crc.zeroIds`, written by the pinned
        // `Helpers.InventoryCRC`: 4 × 0x7fff_ffff + 1 + 6 + 6 + 1000 + 100,
        // every addition wrapping at 2^32.
        assert_eq!(crc, 1109, "the recorded sum over all-zero ids");
        // The constants the recorded sum is made of, named so a pin move that
        // changes one is a visible edit rather than an unexplained mismatch.
        assert_eq!(FULL_MASK_PERMISSIONS, 0x7fff_ffff);
        assert_eq!(CRC_CREATION_DATE, 1000);
        assert_eq!(CRC_SALE_PRICE, 100);
        // The other call site's mask, named here because it is a different
        // value under the same name and the two are easy to conflate. The
        // recorded sum it produces is `fixtures/give/cases.json`'s `crc.bulk`,
        // asserted in `inventory_transfer.rs`.
        assert_eq!(BULK_FULL_MASK_PERMISSIONS, 0x07ff_ffff);
    }
}
