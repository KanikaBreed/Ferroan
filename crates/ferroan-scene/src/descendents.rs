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

// Ferroan port of the inventory descendents packets a contents buy's folder
// updates carry. It follows these C# sources:
//   Source/OpenSim.Region.ClientStack.LindenUDP/LLClientView.cs:
//     SendInventoryFolderDetails (2432–2495), CreateFolderDataBlock
//     (2497–2510), CreateItemDataBlock (2512–2551),
//     AddNullFolderBlockToDecendentsPacket (2553–2565),
//     AddNullItemBlockToDescendentsPacket (2567–2598) and
//     CreateInventoryDescendentsPacket (2600–2621)
//   Source/OpenSim.Framework/InventoryItemBase.cs: CreatorIdAsUuid (95–106)
//   OpenMetaverse/Helpers.cs: InventoryCRC (443–475)
//   OpenMetaverse.Types/UUID.cs: the struct layout (46–72) and CRC (599–602)
//   OpenMetaverse.Types/UtilsConversions.cs: StringToBytes (1990–2002)
//   OpenSim-NGC/OpenSim-Tranquillity @ 7dbaf74dd6d4c520d31875b7e37a31fade29323a
//   OpenSim-NGC/libopenmetaverse @ a3596616c1c8cf23d2cfb9c71e0b0b4dd36d7d6b
// Ferroan changes: Copyright (c) 2026 Ferroan contributors,
// SPDX-License-Identifier: MIT

//! The `InventoryDescendents` packets `SendInventoryFolderDetails` writes
//! (Q711, P5.37). A contents buy moves the prim's task items into a new
//! folder and sends the buyer two folder updates — the root folder's, with
//! its folders and no items, then the new folder's, with its items and no
//! folders (`Scene.MoveTaskInventoryItems` 2279–2283, through
//! `SendInventoryUpdate` 2335–2402). Each update batches the folder's rows
//! into packets of at most six folders or five items, never both in one
//! packet, and a side that fetches nothing carries the pin's one null block:
//! the zero fields with `Type` −1, and for the item block no CRC at all —
//! "No need to add CRC" (2597).
//!
//! The item block's CRC is `Helpers.InventoryCRC` over the block's own
//! sixteen fields, the real-argument form the create-update reply's fixed
//! constants are a special case of (`create_update.rs` keeps that one and
//! the `UUID.CRC()` word sum both ports share). The moved items' creation
//! dates are the wall clock the worker stamps, so the CRC is not storable
//! per fixture case; the object-buy oracle's probe entry pins the formula
//! with deterministic arguments, and the replay re-computes the packets'
//! own sums against it.
//!
//! The packet is reliable and zero-coded as the template declares it and the
//! class constructor sets `Header.Zerocoded` (2603); C# writes it on the
//! `Asset` throttle category, and Ferroan's circuit carries every avatar
//! packet but the coarse and stats ones on the task outbox, as it does the
//! create-update reply (docs/found/Q213.md).

use ferroan_diag::{Action, Hit, Kind, OBJECT_DESCENDENTS_TEXT, hit};
use ferroan_protocol::msgs::InventoryDescendents;
use ferroan_protocol::msgs::inventory_descendents::{AgentData, FolderData, ItemData};
use uuid::Uuid;

use crate::create_update::uuid_crc;

/// `MAX_ITEMS_PER_PACKET` (2439): items in one packet.
pub const MAX_ITEMS_PER_PACKET: usize = 5;
/// `MAX_FOLDERS_PER_PACKET` (2440): folders in one packet.
pub const MAX_FOLDERS_PER_PACKET: usize = 6;
/// `LLClientView.cs` 2536: `Flags = Item.Flags & 0x2000ff`.
const WIRE_FLAGS_MASK: u32 = 0x0020_00ff;
/// `Util.StringToBytes256`'s maximum, the terminator included.
const TEXT_MAX_WITH_NUL: usize = 255;
/// The sale type term's multiplier (`Helpers.cs` 472).
const SALE_TYPE_TERM: u32 = 0x0707_3096;

/// One folder row as `CreateFolderDataBlock` (2497–2510) reads it: the
/// service's folder with its name.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FolderRow {
    pub folder_id: Uuid,
    pub parent_id: Uuid,
    /// `(sbyte)folder.Type`.
    pub type_: i32,
    pub name: String,
}

/// One item row as `CreateItemDataBlock` (2512–2551) reads it: the service's
/// item with the fields the block carries. `current_mask` is the item's
/// `CurrentPermissions`, which the wire block calls `OwnerMask`; the creator
/// is the text `CreatorIdAsUuid` parses (zero when it does not parse); the
/// two types are the `int` the service stores, which the block casts to
/// `sbyte`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ItemRow {
    pub item_id: Uuid,
    pub folder_id: Uuid,
    pub creator_id: String,
    pub owner_id: Uuid,
    pub group_id: Uuid,
    pub group_owned: bool,
    pub base_mask: u32,
    pub current_mask: u32,
    pub group_mask: u32,
    pub everyone_mask: u32,
    pub next_owner_mask: u32,
    pub asset_type: i32,
    pub inv_type: i32,
    pub flags: u32,
    pub sale_type: u8,
    pub sale_price: i32,
    pub name: String,
    pub description: String,
    pub creation_date: i32,
    pub asset_id: Uuid,
}

/// `CreateFolderDataBlock` (2497–2510).
pub fn folder_data_block(row: &FolderRow) -> FolderData {
    FolderData {
        folder_id: row.folder_id,
        name: text_field(&row.name),
        parent_id: row.parent_id,
        type_: row.type_ as i8,
    }
}

/// `AddNullFolderBlockToDecendentsPacket` (2553–2565): the zero ids, the
/// type −1 and the empty name the pin writes for a packet that fetches no
/// folders.
pub fn null_folder_block() -> FolderData {
    FolderData {
        type_: -1,
        ..FolderData::default()
    }
}

/// OpenMetaverse `UUID.TryParse` (`OpenMetaverse.Types/UUID.cs` 846–1056),
/// the accept set `CreatorIdAsUuid` (`InventoryItemBase.cs` 85–106) reads
/// the creator text through: skip leading ASCII spaces, then either 36
/// characters with hyphens at indexes 8, 13, 18 and 23, or 32 hex digits;
/// only ASCII spaces may follow the body. Braces, a URN prefix and any other
/// whitespace fail.
///
/// The same rule is `ferroan_services::dotnet::parse_uuid` and the region's
/// `xmlrpc::try_parse_uuid`: the services module is crate-private and the
/// scene sits below it, so — as the region's xmlrpc copy says of itself —
/// this file keeps its own rather than widen another crate's API. The
/// region's copy is probe-confirmed on all nineteen spellings its fixture
/// records, and the test below pins the two answers that differ from the
/// strict `Uuid::parse_str`.
fn try_parse_uuid(raw: &str) -> Option<Uuid> {
    let rest = raw.trim_start_matches(' ');
    let chars: Vec<char> = rest.chars().collect();
    if chars.len() < 32 {
        return None;
    }
    let hyphenated = chars[8] == '-';
    let body_len = if hyphenated { 36 } else { 32 };
    if chars.len() < body_len {
        return None;
    }
    if hyphenated && (chars[13] != '-' || chars[18] != '-' || chars[23] != '-') {
        return None;
    }
    if chars[body_len..].iter().any(|ch| *ch != ' ') {
        return None;
    }
    let mut body = String::with_capacity(body_len);
    for (index, ch) in chars.into_iter().take(body_len).enumerate() {
        let hyphen_slot = hyphenated && matches!(index, 8 | 13 | 18 | 23);
        if !hyphen_slot && !ch.is_ascii_hexdigit() {
            return None;
        }
        body.push(ch);
    }
    Uuid::parse_str(&body).ok()
}

/// `CreateItemDataBlock` (2512–2551): the item's fields with the name and
/// description through `Util.StringToBytes256`, the flags masked to the
/// wire's `0x2000ff`, and the CRC over the block's own fields.
pub fn item_data_block(row: &ItemRow) -> ItemData {
    let mut block = ItemData {
        item_id: row.item_id,
        folder_id: row.folder_id,
        // `Item.CreatorIdAsUuid` (`InventoryItemBase.cs` 95–106): the creator
        // text parsed, zero when it does not parse — through the TryParse
        // rule above, which takes the space-padded spellings the strict
        // `Uuid::parse_str` refuses.
        creator_id: try_parse_uuid(&row.creator_id).unwrap_or_default(),
        owner_id: row.owner_id,
        group_id: row.group_id,
        base_mask: row.base_mask,
        owner_mask: row.current_mask,
        group_mask: row.group_mask,
        everyone_mask: row.everyone_mask,
        next_owner_mask: row.next_owner_mask,
        group_owned: row.group_owned,
        asset_id: row.asset_id,
        type_: row.asset_type as i8,
        inv_type: row.inv_type as i8,
        flags: row.flags & WIRE_FLAGS_MASK,
        sale_type: row.sale_type,
        sale_price: row.sale_price,
        name: text_field(&row.name),
        description: text_field(&row.description),
        creation_date: row.creation_date,
        crc: 0,
    };
    block.crc = inventory_crc_real(
        block.creation_date,
        block.sale_type,
        block.inv_type,
        block.type_,
        block.asset_id,
        block.group_id,
        block.sale_price,
        block.owner_id,
        block.creator_id,
        block.item_id,
        block.folder_id,
        block.everyone_mask,
        block.flags,
        block.next_owner_mask,
        block.group_mask,
        block.owner_mask,
    );
    block
}

/// `AddNullItemBlockToDescendentsPacket` (2567–2598): every field zero but
/// the type −1, and no CRC — the pin's own comment, "No need to add CRC".
pub fn null_item_block() -> ItemData {
    ItemData {
        type_: -1,
        ..ItemData::default()
    }
}

/// `Helpers.InventoryCRC` (libopenmetaverse `Helpers.cs` 443–475) with the
/// arguments `CreateItemDataBlock` passes (2539–2548): the block's own
/// sixteen fields, in the C# signature's order. Every addition wraps, as C#
/// `uint` addition does, the two type bytes sign-extend as the casts do, and
/// the sale type term multiplies before it joins the sum.
#[allow(clippy::too_many_arguments)]
pub fn inventory_crc_real(
    creation_date: i32,
    sale_type: u8,
    inv_type: i8,
    type_: i8,
    asset_id: Uuid,
    group_id: Uuid,
    sale_price: i32,
    owner_id: Uuid,
    creator_id: Uuid,
    item_id: Uuid,
    folder_id: Uuid,
    everyone_mask: u32,
    flags: u32,
    next_owner_mask: u32,
    group_mask: u32,
    owner_mask: u32,
) -> u32 {
    let mut crc = 0u32;
    // The ids: asset, folder, item, then creator, owner, group.
    crc = crc.wrapping_add(uuid_crc(asset_id));
    crc = crc.wrapping_add(uuid_crc(folder_id));
    crc = crc.wrapping_add(uuid_crc(item_id));
    crc = crc.wrapping_add(uuid_crc(creator_id));
    crc = crc.wrapping_add(uuid_crc(owner_id));
    crc = crc.wrapping_add(uuid_crc(group_id));
    // The permission arguments: owner, next owner, everyone, group.
    crc = crc.wrapping_add(owner_mask);
    crc = crc.wrapping_add(next_owner_mask);
    crc = crc.wrapping_add(everyone_mask);
    crc = crc.wrapping_add(group_mask);
    // Flags, the two type bytes sign-extended as C# casts them, the date and
    // the price, then the sale type term.
    crc = crc.wrapping_add(flags);
    crc = crc.wrapping_add(inv_type as u32);
    crc = crc.wrapping_add(type_ as u32);
    crc = crc.wrapping_add(creation_date as u32);
    crc = crc.wrapping_add(sale_price as u32);
    crc = crc.wrapping_add(u32::from(sale_type).wrapping_mul(SALE_TYPE_TERM));
    crc
}

/// `SendInventoryFolderDetails` (2432–2495): the batching. A folder-only
/// packet takes at most six folders, an item-only packet at most five, and
/// the two never share a packet; the empty folder — neither side fetches a
/// row — takes the pin's one packet of the two null blocks. The blocks
/// arrive already built ([`item_data_block`], [`folder_data_block`]), the
/// way the C# builds each block as it fills the packet: the conversion is
/// pure, so building them up front writes the same wire.
///
/// The nine arguments are the C# signature's own — the client's agent, the
/// folder's owner and id, its version, the descendant count, the two block
/// lists and the two fetch flags — split only where the port reads them.
#[allow(clippy::too_many_arguments)]
pub fn descendents_packets(
    agent: Uuid,
    owner_id: Uuid,
    folder_id: Uuid,
    version: i32,
    descendents: i32,
    items: &[ItemData],
    folders: &[FolderData],
    fetch_folders: bool,
    fetch_items: bool,
) -> Vec<InventoryDescendents> {
    let mut packets = Vec::new();
    let total_items = if fetch_items { items.len() } else { 0 };
    let total_folders = if fetch_folders { folders.len() } else { 0 };
    let mut items_sent = 0usize;
    let mut folders_sent = 0usize;
    // The C# pair is `int` and post-decremented past zero; the signed counts
    // carry the same negative tail the `--` leaves.
    let mut folders_to_send: i64 = 0;
    let mut items_to_send: i64 = 0;
    let mut current: Option<InventoryDescendents> = None;

    if total_items == 0 && total_folders == 0 {
        current = Some(create_packet(
            agent,
            owner_id,
            folder_id,
            version,
            descendents,
            0,
            0,
        ));
    }

    while items_sent < total_items || folders_sent < total_folders {
        // The pin starts a new packet whenever the held one is full or gone;
        // `get_or_insert_with` is that branch, and the counters it fills are
        // the ones the body below reads.
        let packet = current.get_or_insert_with(|| {
            folders_to_send = i64::try_from(total_folders - folders_sent)
                .unwrap_or(i64::MAX)
                .min(i64::try_from(MAX_FOLDERS_PER_PACKET).unwrap_or(i64::MAX));
            if folders_to_send == 0 {
                items_to_send = i64::try_from(total_items - items_sent)
                    .unwrap_or(i64::MAX)
                    .min(i64::try_from(MAX_ITEMS_PER_PACKET).unwrap_or(i64::MAX));
            }
            create_packet(
                agent,
                owner_id,
                folder_id,
                version,
                descendents,
                usize::try_from(folders_to_send).unwrap_or(0),
                usize::try_from(items_to_send).unwrap_or(0),
            )
        });
        if folders_to_send > 0 {
            folders_to_send -= 1;
            let at = folders_sent % MAX_FOLDERS_PER_PACKET;
            packet.folder_data[at] = folders[folders_sent].clone();
            folders_sent += 1;
        } else if items_to_send > 0 {
            items_to_send -= 1;
            let at = items_sent % MAX_ITEMS_PER_PACKET;
            packet.item_data[at] = items[items_sent].clone();
            items_sent += 1;
        } else if let Some(full) = current.take() {
            // The packet is full and queued; the loop's next pass starts the
            // next one.
            packets.push(full);
        }
    }
    if let Some(packet) = current {
        packets.push(packet);
    }
    packets
}

/// `CreateInventoryDescendentsPacket` (2600–2621): the agent section and
/// the two sized block arrays — or the one null block of a side that
/// carries nothing. `Header.Zerocoded = true` is the template's own coding.
fn create_packet(
    agent: Uuid,
    owner_id: Uuid,
    folder_id: Uuid,
    version: i32,
    descendents: i32,
    folders: usize,
    items: usize,
) -> InventoryDescendents {
    InventoryDescendents {
        agent_data: AgentData {
            agent_id: agent,
            folder_id,
            owner_id,
            version,
            descendents,
        },
        folder_data: if folders > 0 {
            vec![FolderData::default(); folders]
        } else {
            vec![null_folder_block()]
        },
        item_data: if items > 0 {
            vec![ItemData::default(); items]
        } else {
            vec![null_item_block()]
        },
        omitted_trailing_blocks: 0,
    }
}

/// `Util.StringToBytes256` → `Utils.StringToBytes(str, 255)`
/// (`UtilsConversions.cs` 1990–2002): the UTF-8 text cut on a character
/// boundary at 254 bytes, a U+0000 ending the text before it is encoded, one
/// NUL appended, and nothing written an empty field. The same conversion
/// `create_update.rs` ports for the create-update reply, reported under this
/// packet's own limit id (`object.descendents-text`).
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
            id: OBJECT_DESCENDENTS_TEXT,
            kind: Kind::Hard,
            configured: TEXT_MAX_WITH_NUL as u64,
            observed: u64::try_from(text.len()).unwrap_or(u64::MAX),
            action: Action::Truncate,
            route: "descendents",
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
    use std::sync::Mutex;

    /// The truncate counter and the recent-events ring are process-global, so
    /// the cut test — whose long text fires the bound — and the report test
    /// take this lock in turn, as the crossing bound's two tests do. A test
    /// that panics under the lock must not poison its sibling, so the takes
    /// read through the poison, as the worker tests' service locks do.
    static TEXT_METRICS: Mutex<()> = Mutex::new(());

    /// The `object.descendents-text` truncate counter, parsed the way the buy
    /// bound's test reads the refuse counter.
    fn truncate_count(snapshot: &str, limit: &str) -> u64 {
        let prefix = format!("ferroan_limit_hits_total{{limit=\"{limit}\",action=\"truncate\"}} ");
        snapshot
            .lines()
            .find_map(|line| line.strip_prefix(&prefix)?.parse().ok())
            .unwrap_or(0)
    }

    /// The formula's one probe from the object-buy fixture's pin: the
    /// all-zero arguments sum to zero, and each term set moves the sum the
    /// way the C# reads. The fixture's probe entry records the pinned
    /// library's own sums; the replay compares this function against every
    /// one of them.
    #[test]
    fn the_zero_arguments_sum_to_zero() {
        assert_eq!(
            inventory_crc_real(
                0,
                0,
                0,
                0,
                Uuid::nil(),
                Uuid::nil(),
                0,
                Uuid::nil(),
                Uuid::nil(),
                Uuid::nil(),
                Uuid::nil(),
                0,
                0,
                0,
                0,
                0
            ),
            0
        );
    }

    /// The sale type term: `saleType` 1 adds `0x07073096`, 3 adds three
    /// times its wrap.
    #[test]
    fn the_sale_type_term_multiplies() {
        let base = |sale_type: u8| {
            inventory_crc_real(
                0,
                sale_type,
                0,
                0,
                Uuid::nil(),
                Uuid::nil(),
                0,
                Uuid::nil(),
                Uuid::nil(),
                Uuid::nil(),
                Uuid::nil(),
                0,
                0,
                0,
                0,
                0,
            )
        };
        assert_eq!(base(1), 0x0707_3096u32);
        assert_eq!(base(3), 0x0707_3096u32.wrapping_mul(3));
    }

    /// The two type bytes sign-extend: −1 in either reads `0xffff_ffff`.
    #[test]
    fn the_type_bytes_sign_extend() {
        let crc = inventory_crc_real(
            0,
            0,
            -1,
            -1,
            Uuid::nil(),
            Uuid::nil(),
            0,
            Uuid::nil(),
            Uuid::nil(),
            Uuid::nil(),
            Uuid::nil(),
            0,
            0,
            0,
            0,
            0,
        );
        assert_eq!(crc, 0xffff_ffffu32.wrapping_add(0xffff_ffff));
    }

    /// The null item block: every field zero but the type −1, and no CRC.
    #[test]
    fn the_null_item_block_carries_no_crc() {
        let block = null_item_block();
        assert_eq!(block.type_, -1);
        assert_eq!(block.crc, 0);
        assert_eq!(block.creation_date, 0);
        assert_eq!(block.item_id, Uuid::nil());
        assert!(block.name.is_empty() && block.description.is_empty());
        let folder = null_folder_block();
        assert_eq!(folder.type_, -1);
        assert!(folder.name.is_empty());
        assert_eq!(folder.folder_id, Uuid::nil());
    }

    /// The batching: six folders then five items to a packet, the two never
    /// sharing one, and the empty folder's one packet of the two null
    /// blocks.
    #[test]
    fn the_batching_never_mixes_and_caps() {
        let agent = Uuid::from_u128(0xAA);
        let owner = Uuid::from_u128(0xBB);
        let folder_id = Uuid::from_u128(0xCC);
        let folders: Vec<FolderData> = (0..8)
            .map(|index| FolderData {
                folder_id: Uuid::from_u128(index as u128 + 1),
                ..FolderData::default()
            })
            .collect();
        let items: Vec<ItemData> = (0..12)
            .map(|index| ItemData {
                item_id: Uuid::from_u128(index as u128 + 1),
                ..ItemData::default()
            })
            .collect();
        let packets =
            descendents_packets(agent, owner, folder_id, 1, 20, &items, &folders, true, true);
        // Eight folders and twelve items: folders 6 + 2, then items 5 + 5 + 2.
        assert_eq!(packets.len(), 5);
        assert_eq!(packets[0].folder_data.len(), 6);
        assert_eq!(packets[0].item_data.len(), 1);
        assert_eq!(packets[0].item_data[0].type_, -1);
        assert_eq!(packets[1].folder_data.len(), 2);
        assert_eq!(packets[1].item_data.len(), 1);
        assert_eq!(packets[2].item_data.len(), 5);
        assert_eq!(packets[2].folder_data.len(), 1);
        assert_eq!(packets[2].folder_data[0].type_, -1);
        assert_eq!(packets[4].item_data.len(), 2);
        for packet in &packets {
            assert_eq!(packet.agent_data.agent_id, agent);
            assert_eq!(packet.agent_data.owner_id, owner);
            assert_eq!(packet.agent_data.folder_id, folder_id);
            assert_eq!(packet.agent_data.version, 1);
            assert_eq!(packet.agent_data.descendents, 20);
        }
        // The rows keep their order across the packets, the null blocks of
        // the item-only ones excluded.
        let seen: Vec<u128> = packets
            .iter()
            .flat_map(|packet| packet.folder_data.iter())
            .filter(|block| block.folder_id != Uuid::nil())
            .map(|block| block.folder_id.as_u128())
            .collect();
        assert_eq!(seen, vec![1, 2, 3, 4, 5, 6, 7, 8]);
        let seen: Vec<u128> = packets
            .iter()
            .flat_map(|packet| packet.item_data.iter())
            .filter(|block| block.type_ != -1)
            .map(|block| block.item_id.as_u128())
            .collect();
        assert_eq!(seen, (1..=12).collect::<Vec<_>>());
    }

    /// One side fetching nothing takes the null block of that side while the
    /// other carries its rows: the root folder update's shape.
    #[test]
    fn a_folder_only_update_carries_the_null_item_block() {
        let folders: Vec<FolderData> = vec![FolderData {
            folder_id: Uuid::from_u128(7),
            ..FolderData::default()
        }];
        let packets = descendents_packets(
            Uuid::nil(),
            Uuid::nil(),
            Uuid::nil(),
            2,
            1,
            &[],
            &folders,
            true,
            false,
        );
        assert_eq!(packets.len(), 1);
        assert_eq!(packets[0].folder_data.len(), 1);
        assert_eq!(packets[0].item_data.len(), 1);
        assert_eq!(packets[0].item_data[0], null_item_block());
    }

    /// The empty folder: one packet, the two null blocks, the counts the
    /// agent section carries.
    #[test]
    fn the_empty_folder_is_one_packet_of_null_blocks() {
        let packets = descendents_packets(
            Uuid::nil(),
            Uuid::nil(),
            Uuid::nil(),
            0,
            0,
            &[],
            &[],
            false,
            false,
        );
        assert_eq!(packets.len(), 1);
        assert_eq!(packets[0].folder_data, vec![null_folder_block()]);
        assert_eq!(packets[0].item_data, vec![null_item_block()]);
    }

    /// The text conversion: the 254-byte cut on a character boundary, the
    /// embedded NUL ending the text, the one appended terminator and the
    /// empty field writing nothing. The long text fires the bound, so the
    /// report test's counts take this lock in turn.
    #[test]
    fn the_text_field_cuts_and_terminates() {
        let _guard = TEXT_METRICS
            .lock()
            .unwrap_or_else(|poison| poison.into_inner());
        assert!(text_field("").is_empty());
        assert_eq!(text_field("card-a"), b"card-a\0");
        assert_eq!(text_field("a\0b"), b"a\0");
        let long = "é".repeat(200);
        let bytes = text_field(&long);
        assert_eq!(bytes.len(), 255);
        assert_eq!(bytes[254], 0);
    }

    /// The bound's report: a text past the 254-byte room fires
    /// `object.descendents-text` — the packet's own id, which LIMITS.md says
    /// reports the cut — with the bound 255, the original text's byte length
    /// and the route, while the cut bytes ride as the conversion's own test
    /// pins. The region's unfetched-side test asserts the metric's silence
    /// where the collection never runs; this is the firing half, and deleting
    /// the report call leaves no test red without it.
    #[test]
    fn the_text_bound_reports_the_cut_text() {
        let _guard = TEXT_METRICS
            .lock()
            .unwrap_or_else(|poison| poison.into_inner());
        // 300 bytes past the room: the cut leaves 254 and the terminator, and
        // the report's observed is the text's own byte length.
        let text = "x".repeat(300);
        let before = truncate_count(&ferroan_diag::metrics(), OBJECT_DESCENDENTS_TEXT);
        let bytes = text_field(&text);
        assert_eq!(bytes.len(), 255, "the cut's 254 bytes and the terminator");
        assert_eq!(bytes[254], 0, "the one appended NUL");
        assert_eq!(
            truncate_count(&ferroan_diag::metrics(), OBJECT_DESCENDENTS_TEXT),
            before + 1,
            "the cut fired the bound once"
        );
        let report = ferroan_diag::render();
        // The ring holds the first hit for an id in the minute, and in the
        // full suite the cut test's 400-byte character-boundary text may open
        // the slot first: the line's observed is this text's 300 or that
        // text's 400. Either way the bound, the action, the route and a
        // pushed text's own length are pinned, and a dropped report call or
        // a mutated observed leaves neither.
        assert!(
            report.contains(
                "limit object.descendents-text hard truncate configured=255 observed=300 route=descendents"
            ) || report.contains(
                "limit object.descendents-text hard truncate configured=255 observed=400 route=descendents"
            ),
            "{report}"
        );
    }

    /// The object-buy fixture's nine probe entries: the pinned library's own
    /// sums over deterministic arguments — each term set on its own, the six
    /// uuid sums, the mask sum — against this port's formula. The probes ride
    /// the buy fixture because `CreateItemDataBlock`'s CRC is the only place
    /// the formula meets the wire; the moved items' own CRCs are wall-clock
    /// marked, so the probes are what pins it.
    #[test]
    fn the_fixture_probes_pin_the_crc_formula() {
        let text = include_str!("../../../fixtures/object-buy/cases.json");
        let cases: serde_json::Value = serde_json::from_str(text).expect("the fixture parses");
        let entry = cases
            .as_array()
            .expect("the fixture is an array")
            .iter()
            .find(|case| case["op"].as_str() == Some("crc"))
            .expect("the fixture carries the probe entry");
        let probes = entry["probes"].as_array().expect("the probes");
        assert_eq!(probes.len(), 9);
        for probe in probes {
            let args = &probe["args"];
            let name = probe["name"].as_str().unwrap_or("?");
            let uuid = |key: &str| {
                Uuid::parse_str(
                    args[key]
                        .as_str()
                        .unwrap_or_else(|| panic!("{name}: a {key}")),
                )
                .unwrap_or_else(|error| panic!("{name}: a {key} uuid: {error}"))
            };
            let int = |key: &str| {
                args[key]
                    .as_i64()
                    .unwrap_or_else(|| panic!("{name}: a {key}"))
            };
            let crc = inventory_crc_real(
                int("creation_date") as i32,
                args["sale_type"]
                    .as_u64()
                    .unwrap_or_else(|| panic!("{name}: a sale type")) as u8,
                int("inv_type") as i8,
                int("type") as i8,
                uuid("asset_id"),
                uuid("group_id"),
                int("sale_price") as i32,
                uuid("owner_id"),
                uuid("creator_id"),
                uuid("item_id"),
                uuid("folder_id"),
                args["everyone_mask"].as_u64().expect("an everyone mask") as u32,
                args["flags"].as_u64().expect("flags") as u32,
                args["next_owner_mask"].as_u64().expect("a next mask") as u32,
                args["group_mask"].as_u64().expect("a group mask") as u32,
                args["owner_mask"].as_u64().expect("an owner mask") as u32,
            );
            assert_eq!(
                crc,
                probe["crc"]
                    .as_u64()
                    .unwrap_or_else(|| panic!("{name}: a crc")) as u32,
                "probe {name}"
            );
        }
    }

    /// The creator parse is `UUID.TryParse`, not the strict form: the
    /// space-padded spellings a CHAR column can leave parse here and are
    /// refused by `Uuid::parse_str`, and the braced, urn, tab and trailing-word
    /// spellings fail here as they fail there. The block reads a failure as
    /// the zero uuid.
    #[test]
    fn the_creator_parse_takes_the_try_parse_spellings() {
        let bare = "11f8aa9c-b071-4242-836b-13b7abe0d489";
        let parsed = Uuid::parse_str(bare).unwrap();
        assert_eq!(try_parse_uuid(bare), Some(parsed));
        assert_eq!(
            try_parse_uuid(&format!("  {bare}")),
            Some(parsed),
            "the leading-space spelling the strict parse refuses"
        );
        assert_eq!(
            try_parse_uuid(&format!("{bare}  ")),
            Some(parsed),
            "the trailing-space spelling the strict parse refuses"
        );
        assert_eq!(
            try_parse_uuid("11f8aa9cb0714242836b13b7abe0d489"),
            Some(parsed),
            "the flat spelling"
        );
        assert_eq!(try_parse_uuid(&format!("{{{bare}}}")), None, "braced");
        assert_eq!(try_parse_uuid(&format!("urn:uuid:{bare}")), None, "urn");
        assert_eq!(try_parse_uuid(&format!("\t{bare}")), None, "a leading tab");
        assert_eq!(
            try_parse_uuid(&format!("{bare} x")),
            None,
            "a trailing word"
        );

        // The wiring: the block carries the parsed creator, and the zero uuid
        // when the text does not parse.
        let mut row = ItemRow {
            item_id: Uuid::from_u128(1),
            folder_id: Uuid::from_u128(2),
            creator_id: format!("  {bare}"),
            owner_id: Uuid::from_u128(3),
            group_id: Uuid::nil(),
            group_owned: false,
            base_mask: 0,
            current_mask: 0,
            group_mask: 0,
            everyone_mask: 0,
            next_owner_mask: 0,
            asset_type: 6,
            inv_type: 6,
            flags: 0,
            sale_type: 0,
            sale_price: 0,
            name: "a".to_owned(),
            description: String::new(),
            creation_date: 0,
            asset_id: Uuid::from_u128(4),
        };
        let block = item_data_block(&row);
        assert_eq!(block.creator_id, parsed, "the padded creator rides");
        row.creator_id = "{not a uuid}".to_owned();
        assert_eq!(
            item_data_block(&row).creator_id,
            Uuid::nil(),
            "a failed parse reads as the zero uuid"
        );
    }
}
