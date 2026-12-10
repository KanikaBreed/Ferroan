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
//   Source/OpenSim.Region.CoreModules/Framework/InventoryAccess/InventoryAccessModule.cs
//     (RezObject 892–1135, DoPreRezWhenFromItem 1154–1312,
//      DoPostRezWhenFromItem 1319–1330)
//   Source/OpenSim.Region.Framework/Scenes/Scene.Inventory.cs
//     (GetObjectsToRez 3138–3225, RezObject 3269–3286)
//   Source/OpenSim.Region.Framework/Scenes/SceneObjectGroup.cs
//     (ClearPartAttachmentData 476–490, GetAxisAlignedBoundingBoxRaw 2533–2593,
//      GetAxisAlignedBoundingBox 2601–2615, ResetIDs 3971–3983, SetGroup 6597–6617)
//   Source/OpenSim.Region.Framework/Scenes/SceneObjectGroup.Inventory.cs
//     (ApplyNextOwnerPermissions 477–484)
//   Source/OpenSim.Region.Framework/Scenes/SceneObjectPart.cs
//     (ResetIDs 3242–3249, SetGroup 4217–4230, TrimPermissions 4759–4766,
//      ApplyNextOwnerPermissions 5645–5657)
//   Source/OpenSim.Region.Framework/Scenes/SceneObjectPartInventory.cs
//     (ResetInventoryIDs 165–204, ChangeInventoryOwner 234–261,
//      ChangeInventoryGroup 267–292, ApplyNextOwnerPermissions 1820–1831)
//   Source/OpenSim.Framework/TaskInventoryItem.cs (ResetIDs 163–170)
//   OpenSim-NGC/OpenSim-Tranquillity @ 7dbaf74dd6d4c520d31875b7e37a31fade29323a
// and OpenMetaverse.Types/Matrix4.cs (CreateFromQuaternion, AtAxis, LeftAxis,
// UpAxis) and UtilsConversions.cs (BytesToString) at OpenSim-NGC/libopenmetaverse
// a3596616c1c8cf23d2cfb9c71e0b0b4dd36d7d6b.
// Ferroan changes: Copyright (c) 2026 Ferroan contributors,
// SPDX-License-Identifier: MIT

//! Rez from the agent's own inventory (Q73, P2.8e): the `fromTaskID` zero path
//! of `Scene.RezObject`, which is `InventoryAccessModule.RezObject` with
//! `attachment` false. The region's rez worker fetches the item and its asset;
//! [`plan_rez`] then reads the asset (`GetObjectsToRez`), places the bounding
//! box with the geometric ray (D38), runs the two `CanRezObject` checks, applies
//! `DoPreRezWhenFromItem` (renames, sale, next-owner and slam masks), gives
//! every part new ids, and reports whether `DoPostRezWhenFromItem` consumes a
//! no-copy item. The frame allocates local ids and adds the groups. Rez from a
//! prim's inventory (`fromTaskID` non-zero) and attachments are other rows.

use ferroan_types::{
    PERM_ALL, PERM_COPY, PERM_EXPORT, PERM_FOLDED_MASK, PERM_FOLDING_SHIFT, PERM_MOVE, PERM_SLAM,
};
use uuid::Uuid;

use crate::take::{ITEM_FLAG_HAS_MULTIPLE_ITEMS, ITEM_FLAG_SLAM_PERM};
use crate::xml::{bounded, check_prim_count, read_original, sanitize_xml, unix_now};
use crate::{ObjectGroup, ObjectPart};

/// `InventoryItemFlags.ObjectSlamSale` (libopenmetaverse `InventoryManager.cs` 97).
pub const ITEM_FLAG_SLAM_SALE: u32 = 0x1000;
/// `InventoryItemFlags.ObjectOverwriteGroup`.
pub const ITEM_FLAG_OVERWRITE_GROUP: u32 = 0x04_0000;
/// `InventoryItemFlags.ObjectOverwriteEveryone`.
pub const ITEM_FLAG_OVERWRITE_EVERYONE: u32 = 0x08_0000;
/// `InventoryItemFlags.ObjectOverwriteNextOwner`.
pub const ITEM_FLAG_OVERWRITE_NEXT_OWNER: u32 = 0x10_0000;
/// `PCode.Primitive`. `ClearPartAttachmentData` runs only for it.
const PCODE_PRIM: u8 = 9;

/// The inventory item the rez reads, as `GetItem` returned it. `owner` is
/// already the rezzing agent: `RezObject` overwrites it (924) before anything
/// reads it.
#[derive(Clone, Debug, PartialEq)]
pub struct RezItem {
    pub id: Uuid,
    pub asset_id: Uuid,
    pub folder: Uuid,
    pub owner: Uuid,
    pub name: String,
    pub description: String,
    pub current_permissions: u32,
    pub base_permissions: u32,
    pub next_permissions: u32,
    pub everyone_permissions: u32,
    pub group_permissions: u32,
    pub flags: u32,
    pub sale_type: u8,
    pub sale_price: i32,
}

impl RezItem {
    fn no_copy(&self) -> bool {
        self.current_permissions & PERM_COPY == 0
    }

    fn multiple(&self) -> bool {
        self.flags & ITEM_FLAG_HAS_MULTIPLE_ITEMS != 0
    }
}

/// One `RezObject` packet (`HandlerRezObject`, `LLClientView.cs` 9197–9208)
/// for the region's rez worker. `RemoveItem` is not read by the pin's rez.
#[derive(Clone, Debug, PartialEq)]
pub struct RezObjectRequest {
    pub agent: Uuid,
    pub item_id: Uuid,
    /// `AgentData.GroupID`, before the membership check.
    pub group: Uuid,
    pub ray_start: [f32; 3],
    pub ray_end: [f32; 3],
    pub ray_target: Uuid,
    pub ray_end_is_intersection: bool,
    pub rez_selected: bool,
}

/// The asset the worker fetched. `Missing` is `AssetService.Get` returning
/// null, an outage included.
#[derive(Clone, Debug, PartialEq)]
pub enum RezAsset {
    Missing,
    Data(Vec<u8>),
}

/// One `RezObject` packet past the circuit, with the region's answers.
#[derive(Clone, Debug)]
pub struct RezFromInventory {
    pub item: RezItem,
    pub asset: RezAsset,
    pub ray_start: [f32; 3],
    pub ray_end: [f32; 3],
    pub ray_target: Uuid,
    pub ray_end_is_intersection: bool,
    pub rez_selected: bool,
    /// `AgentData.GroupID`. The frame zeroes it unless the agent is a member,
    /// as `HandlerRezObject` does (`LLClientView.cs` 9200–9202).
    pub group: Uuid,
    /// `Permissions.PropagatePermissions()`.
    pub propagate: bool,
    /// `Permissions.BypassPermissions()`.
    pub bypass: bool,
    /// `m_Scene.Name`, for the per-object refusal alert.
    pub region_name: String,
}

/// What `GetObjectsToRez` returned. `single` is its return value; `broken`
/// marks a coalesced member whose offsets did not parse after the member was
/// read, where C# indexes past `veclist` and the handler throws before any
/// object or item changes. `oversized` is Ferroan's own refusal, not the
/// pin's: the asset passed `MAX_OBJECT_XML_BYTES`, which the pin has no
/// ceiling for on its coalesced path (`Scene.Inventory.cs` 3183–3184 reads
/// through `XmlDocument.LoadXml`) and its single-object reader stops at
/// 10,000,000 characters (`Util.cs` `SharedXmlReaderSettings`, 176–182).
/// The plan returns on it before `DoPostRezWhenFromItem` could consume the
/// item, so a no-copy asset this side could not read stays in the folder
/// (docs/found/Q73.md).
#[derive(Clone, Debug, Default)]
pub struct ObjectsToRez {
    pub single: bool,
    pub groups: Vec<ObjectGroup>,
    pub offsets: Vec<[f32; 3]>,
    pub bbox: [f32; 3],
    pub offset_height: f32,
    pub broken: bool,
    pub oversized: bool,
}

/// One group ready for the scene: new ids, the rez position on the root, and
/// the root's `CreateSelected`.
#[derive(Clone, Debug)]
pub struct RezzedGroup {
    pub group: ObjectGroup,
    pub selected: bool,
    /// `SceneObjectGroup.FromFolderID`, the item's folder.
    pub from_folder: Uuid,
}

/// What one rez did, in the pin's order.
#[derive(Clone, Debug, Default)]
pub struct RezPlan {
    /// `SendAgentAlertMessage(text, false)`: a missing or empty asset.
    pub agent_alert: Option<String>,
    /// `SendAlertMessage`: a member the per-object check refused.
    pub alert: Option<String>,
    /// `SendBulkUpdateInventory(item)` for a refused no-copy item.
    pub bulk_update: bool,
    /// `DoPostRezWhenFromItem` deletes the item.
    pub consume: bool,
    pub groups: Vec<RezzedGroup>,
}

/// The scene inputs a rez reads: `GetNewRezLocation`, `CanRezObject` and the
/// parcel name of the refusal alert.
pub trait RezScene {
    /// `GetNewRezLocation` with `scale` the bounding box.
    fn place(&mut self, scale: [f32; 3]) -> [f32; 3];
    /// `Permissions.CanRezObject(count, owner, position)`.
    fn can_rez(&mut self, count: usize, position: [f32; 3]) -> bool;
    /// `LandChannel.GetLandObject(x, y).LandData.Name`; `None` is "Unknown".
    fn parcel_name(&self, position: [f32; 3]) -> Option<String>;
}

/// `GetObjectsToRez` with `isAttachment` false. A single object that does
/// not parse, or a document C# throws on, is `single` with no groups. An
/// asset past the byte ceiling is `oversized` with no groups: `bounded`
/// reports `object.xml-bytes`, and the plan returns before any check, so
/// the item is never consumed for an asset this side refused to read.
pub fn objects_to_rez(data: &[u8]) -> ObjectsToRez {
    let mut out = ObjectsToRez {
        single: true,
        ..ObjectsToRez::default()
    };
    if bounded(data.len()).is_none() {
        out.oversized = true;
        return out;
    }
    // `Utils.BytesToString` drops one trailing NUL; `Encoding.UTF8` replaces
    // what does not decode.
    let bytes = data.strip_suffix(&[0]).unwrap_or(data);
    let text = sanitize_xml(&String::from_utf8_lossy(bytes));
    let Ok(root) = ferroan_llsd::xml::parse_document(text.as_bytes()) else {
        return out;
    };
    let now = unix_now();
    if root.name != "CoalescedObject" {
        if let Some(group) = read_original(&root, now) {
            let (bbox, offset_height) = bounding_box(&group);
            out.groups.push(group);
            out.offsets.push([0.0; 3]);
            out.bbox = bbox;
            out.offset_height = offset_height;
        }
        return out;
    }
    // `Convert.ToSingle` throws on a missing or malformed size, and the
    // outer catch returns true with nothing read.
    let (Some(x), Some(y), Some(z)) = (
        to_single(root.attr("x")),
        to_single(root.attr("y")),
        to_single(root.attr("z")),
    ) else {
        return out;
    };
    out.bbox = [x, y, z];
    out.single = false;
    let mut parts = 0usize;
    for wrapper in root
        .elements()
        .filter(|element| element.name == "SceneObjectGroup")
    {
        let member = wrapper.child("SceneObjectGroup").unwrap_or(wrapper);
        let Some(group) = read_original(member, now) else {
            continue;
        };
        parts = parts.saturating_add(group.parts.len());
        if check_prim_count(parts, crate::objects::MAX_REGION_OBJECTS).is_none() {
            out.broken = true;
            return out;
        }
        let (Some(x), Some(y), Some(z)) = (
            to_single(wrapper.attr("offsetx")),
            to_single(wrapper.attr("offsety")),
            to_single(wrapper.attr("offsetz")),
        ) else {
            out.broken = true;
            return out;
        };
        out.groups.push(group);
        out.offsets.push([x, y, z]);
    }
    out
}

/// `Convert.ToSingle(string)` under the culture the pin fixes for number
/// processing.
///
/// The pin reads the coalesced bounding box and each member's offsets with
/// `Convert.ToSingle` (`Scene.Inventory.cs` 3187–3208 at Pin10
/// 7dbaf74dd6…), and `Culture.cs` fixes the project's culture at en-US —
/// "Set Culture to en-US to make string processing of numbers simpler" —
/// which `ProcessSetupService` applies at startup (its options default to
/// true) and the UDP server per thread. The grammar is the probe's,
/// recorded 10 December 2026 on runtime 10.0.14, the version the pin
/// ships, spelling by spelling in `the_to_single_grammar_matches_the_probe`,
/// in the runtime's two paths:
///
/// The numeric path (`parse_numeric`) drops a trailing run of U+0000 first,
/// then trims leading and trailing numeric whitespace (U+0009–U+000D and
/// U+0020 only — U+00A0 and U+3000 are not), strips the en-US group
/// separators in the integer portion only (after a digit; later groups may
/// be empty or any width; a trailing comma kept; a leading comma, or a
/// comma in the fraction or the exponent, refused), and refuses the ASCII
/// `inf`/`infinity`/`nan` keyword family in every case and sign before
/// `f32::parse` — the reference culture refuses those spellings (the
/// probe's `FormatException` rows) and Rust's parser takes them. The
/// runtime parses the `Infinity` keyword family only under the invariant
/// culture, which Ferroan does not model.
///
/// The special-value fallback (`special_value`) then answers the words the
/// runtime reads as special values: a full Unicode whitespace trim
/// (`char.IsWhiteSpace` — U+00A0 and U+3000 padding included — and no NUL
/// strip, so a `NaN` with a trailing NUL throws as the probe records),
/// then case-insensitive `[+-]?nan` at the runtime's NaN bits
/// (`FFC00000` — .NET's NaN carries its sign bit under every spelling) and
/// the en-US infinity symbols the `NumberFormatInfo` carries: `∞`
/// (U+221E) with an optional `+` at `7F800000` and `-∞` at `FF800000`,
/// ASCII- or Unicode-whitespace padded on either side. The ASCII
/// `Infinity` family is not in the fallback — the reference culture
/// refuses it, and the numeric path above refuses it first.
///
/// Every spelling the probe recorded as `FormatException` is refused. It
/// is the shape `ferroan-physics`'s `invariant_float` gives the mesh
/// header's `Double.TryParse`, ported to this call's surface: f32, the
/// reference culture's spellings only.
///
/// A server running the pin under another locale reads other separators —
/// the de-DE probe reads `1.000` as 1000 and `1,5` as 1.5 — and Ferroan
/// models the reference culture alone, as docs/found/Q73.md records.
///
/// A missing attribute is the empty string, which throws, as does text
/// that is not a number.
fn to_single(text: Option<&str>) -> Option<f32> {
    let text = text?;
    if let Some(value) = parse_numeric(text) {
        return Some(value);
    }
    // The runtime's special-value fallback trims with the full Unicode
    // whitespace set and does not strip trailing NULs.
    special_value(text.trim())
}

/// The runtime's numeric path: trailing NULs, the numeric whitespace set,
/// the en-US group separators, and the ASCII keyword family refused
/// before Rust's parser sees it.
fn parse_numeric(text: &str) -> Option<f32> {
    let bytes = text.as_bytes();
    let mut end = bytes.len();
    while end > 0 && bytes[end - 1] == 0 {
        end -= 1;
    }
    while end > 0 && is_numeric_white(bytes[end - 1]) {
        end -= 1;
    }
    let mut start = 0;
    while start < end && is_numeric_white(bytes[start]) {
        start += 1;
    }
    if start == end {
        return None;
    }
    let trimmed = text.get(start..end)?;
    let plain = strip_en_us_groups(trimmed)?;
    if is_refused_keyword(&plain) {
        return None;
    }
    plain.parse::<f32>().ok()
}

/// The runtime's special-value fallback: `[+-]?nan` at the runtime's NaN
/// bits and the en-US infinity symbols at the runtime's infinity bits, on
/// the Unicode-trimmed text. The trim happened before this call and strips
/// no NULs, so `NaN\u{0}` is not a special word here and throws, as the
/// probe records.
fn special_value(trimmed: &str) -> Option<f32> {
    let (sign, word) = match trimmed.as_bytes().first() {
        Some(b'+') | Some(b'-') => (&trimmed[..1], &trimmed[1..]),
        _ => ("", trimmed),
    };
    if word.eq_ignore_ascii_case("nan") {
        // The runtime's NaN carries its sign bit under every spelling.
        return Some(f32::from_bits(0xFFC0_0000));
    }
    if word == "\u{221E}" {
        // The en-US `NumberFormatInfo` infinity symbols: an optional `+`
        // and a required `-`, as the probe records.
        return Some(f32::from_bits(if sign == "-" {
            0xFF80_0000
        } else {
            0x7F80_0000
        }));
    }
    None
}

/// Whitespace `NumberStyles.AllowLeadingWhite` and `AllowTrailingWhite`
/// accept. U+00A0 is not in this set.
fn is_numeric_white(byte: u8) -> bool {
    matches!(byte, b'\t' | b'\n' | 0x0B | 0x0C | b'\r' | b' ')
}

/// The en-US group separator, stripped the way the runtime's parser
/// strips it: a comma is a group separator only in the integer portion,
/// and only after a digit. Later groups may be empty or any width, and a
/// trailing comma is kept. A leading comma, or a comma in the fraction or
/// the exponent, fails.
fn strip_en_us_groups(text: &str) -> Option<String> {
    let bytes = text.as_bytes();
    let mut index = 0;
    let mut out = String::with_capacity(text.len());
    if bytes[0] == b'+' || bytes[0] == b'-' {
        out.push(bytes[0] as char);
        index = 1;
    }
    let mut seen_digit = false;
    while index < bytes.len() {
        let byte = bytes[index];
        if byte.is_ascii_digit() {
            seen_digit = true;
            out.push(byte as char);
            index += 1;
            continue;
        }
        if byte == b',' {
            if !seen_digit {
                return None;
            }
            index += 1;
            continue;
        }
        break;
    }
    if index < bytes.len() {
        let rest = &text[index..];
        if rest.as_bytes().contains(&b',') {
            return None;
        }
        out.push_str(rest);
    }
    if out.is_empty() || out == "+" || out == "-" {
        return None;
    }
    Some(out)
}

/// `[+-]?(inf|infinity|nan)` in any case: the ASCII keyword family the
/// runtime refuses under the reference culture and Rust's parser accepts,
/// so the numeric path refuses it before parsing. The words the runtime
/// does read as special values — the `nan` keyword on the Unicode-trimmed
/// text and the `∞` symbols — are the fallback's, not this family's: a
/// NUL-padded or otherwise malformed spelling never reaches them.
fn is_refused_keyword(text: &str) -> bool {
    let bare = match text.as_bytes().first() {
        Some(b'+') | Some(b'-') => &text[1..],
        _ => text,
    };
    bare.eq_ignore_ascii_case("inf")
        || bare.eq_ignore_ascii_case("infinity")
        || bare.eq_ignore_ascii_case("nan")
}

/// The per-object refusal alert's coordinate format: C#'s `{1:F3}` (and
/// its siblings) on the float coordinates under the reference culture
/// (`InventoryAccessModule.cs` 1194–1198 at Pin10
/// 7dbaf74dd6…). The probe (runtime 10.0.14, en-US) records .NET 10's F3
/// rounding exact ties to even — 0.0625 reads "0.062", 2.3125 "2.312",
/// 0.3125 "0.312" and 1048575.9375 "1048575.938" — exactly as Rust's
/// `{:.3}` does, and the two agree on every finite spelling of the
/// battery: the exact decimal expansions (1e20 reads
/// 100000002004087734272.000), the minimum subnormal, `-0.000` and the
/// maximum. The one divergence is the infinity symbols: the culture
/// carries "∞"/"-∞" (U+221E) where Rust writes "inf"/"-inf", and NaN
/// reads "NaN" on both. A coordinate reaches the alert non-finite through
/// an overflowed offset ("1e400" reads Infinity on both sides) or the `∞`
/// symbols `to_single` now accepts.
fn alert_coord(value: f32) -> String {
    if value.is_infinite() {
        return if value.is_sign_negative() {
            "-\u{221E}".to_owned()
        } else {
            "\u{221E}".to_owned()
        };
    }
    format!("{:.3}", value)
}

/// `GetAxisAlignedBoundingBox`: the box of every part's rotated half scale
/// around the group position, and the Z offset from the box centre to the
/// root.
pub fn bounding_box(group: &ObjectGroup) -> ([f32; 3], f32) {
    let (mut min, mut max) = ([f32::MAX; 3], [f32::MIN; 3]);
    let Some(root) = group.parts.first() else {
        return ([0.0; 3], 0.0);
    };
    let absolute = root.group_position;
    for (index, part) in group.parts.iter().enumerate() {
        // `GetWorldPosition` and `GetWorldRotation`: the root is its own
        // pose; a child is the root's pose plus its rotated offset.
        let (world, rotation) = if index == 0 {
            (root.group_position, root.rotation)
        } else {
            let turned = crate::motion::rotate_by_quat(part.offset, root.rotation);
            (
                [
                    absolute[0] + turned[0],
                    absolute[1] + turned[1],
                    absolute[2] + turned[2],
                ],
                crate::obb::quat_mul(root.rotation, part.rotation),
            )
        };
        let offset = [
            world[0] - absolute[0],
            world[1] - absolute[1],
            world[2] - absolute[2],
        ];
        let half = [
            part.shape.scale[0] * 0.5,
            part.shape.scale[1] * 0.5,
            part.shape.scale[2] * 0.5,
        ];
        for (axis, column) in matrix_axes(rotation).into_iter().enumerate() {
            let a = [column[0].abs(), column[1].abs(), column[2].abs()];
            let extent = a[0] * half[0] + a[1] * half[1] + a[2] * half[2];
            let low = offset[axis] - extent;
            if low < min[axis] {
                min[axis] = low;
            }
            let high = offset[axis] + extent;
            if high > max[axis] {
                max[axis] = high;
            }
        }
    }
    let bbox = [max[0] - min[0], max[1] - min[1], max[2] - min[2]];
    let lower = -min[2];
    let offset_height = if lower > max[2] {
        lower - 0.5 * bbox[2]
    } else if max[2] > lower {
        0.5 * bbox[2] - max[2]
    } else {
        0.0
    };
    (bbox, offset_height)
}

/// `Matrix4.CreateFromQuaternion(rot)`'s `AtAxis`, `LeftAxis` and `UpAxis`:
/// the columns `(M11, M21, M31)`, `(M12, M22, M32)` and `(M13, M23, M33)`.
fn matrix_axes(rot: [f32; 4]) -> [[f32; 3]; 3] {
    let [x, y, z, w] = rot;
    let (x2, y2, z2) = (x + x, y + y, z + z);
    let (wx2, wy2, wz2) = (w * x2, w * y2, w * z2);
    let (xx2, xy2, xz2) = (x * x2, x * y2, x * z2);
    let (yy2, yz2, zz2) = (y * y2, y * z2, z * z2);
    let m11 = 1.0 - yy2 - zz2;
    let m12 = xy2 + wz2;
    let m13 = xz2 - wy2;
    let m21 = xy2 - wz2;
    let m22 = 1.0 - xx2 - zz2;
    let m23 = yz2 + wx2;
    let m31 = xz2 + wy2;
    let m32 = yz2 - wx2;
    let m33 = 1.0 - xx2 - yy2;
    [[m11, m21, m31], [m12, m22, m32], [m13, m23, m33]]
}

/// `InventoryAccessModule.RezObject` (944–1135) from the asset check on, with
/// `attachment` false and a non-null item, then `DoPostRezWhenFromItem`.
pub fn plan_rez(rez: &RezFromInventory, scene: &mut impl RezScene) -> RezPlan {
    let mut plan = RezPlan::default();
    let item = &rez.item;
    // `assetID.IsZero()` (InventoryAccessModule.cs 950) answers before the
    // asset service is asked: a zero asset rezzes nothing and says nothing.
    if item.asset_id.is_nil() {
        return plan;
    }
    let data = match &rez.asset {
        RezAsset::Missing => {
            plan.agent_alert = Some(format!(
                "Unable to rez: could not find asset {} for item {}",
                item.asset_id, item.name
            ));
            return plan;
        }
        RezAsset::Data(data) if data.is_empty() => {
            plan.agent_alert = Some(format!(
                "Unable to rez: missing data in asset {}",
                item.asset_id
            ));
            return plan;
        }
        RezAsset::Data(data) => data,
    };
    let objects = objects_to_rez(data);
    // A broken coalesced member throws in C# before any object or item
    // changes, and an oversized asset is Ferroan's own refusal the pin has
    // no ceiling for; both return before the placement, the checks and
    // `DoPostRezWhenFromItem`, so a no-copy item is never consumed for an
    // asset this side could not read (docs/found/Q73.md).
    if objects.broken || objects.oversized {
        return plan;
    }
    let ObjectsToRez {
        single,
        mut groups,
        offsets,
        bbox,
        offset_height,
        ..
    } = objects;
    let mut pos = scene.place(bbox);
    if single {
        pos[2] += offset_height;
    } else {
        pos[0] -= bbox[0] / 2.0;
        pos[1] -= bbox[1] / 2.0;
        pos[2] -= bbox[2] / 2.0;
    }
    let count = groups.iter().map(|group| group.parts.len()).sum();
    // The client has already taken a no-copy item out of its folder; a refusal
    // puts it back (1020–1033) with no alert.
    if !scene.can_rez(count, pos) {
        plan.bulk_update = item.no_copy();
        return plan;
    }
    // `DoPreRezWhenFromItem` (1154–1312).
    let from_user_item = if !rez.bypass {
        if !item.no_copy() && !item.multiple() {
            item.id
        } else {
            Uuid::nil()
        }
    } else if !item.multiple() {
        item.id
    } else {
        Uuid::nil()
    };
    for (group, offset) in groups.iter().zip(&offsets) {
        if !scene.can_rez(group.parts.len(), add(pos, *offset)) {
            plan.bulk_update = item.no_copy();
            let parcel = scene
                .parcel_name(pos)
                .unwrap_or_else(|| "Unknown".to_owned());
            plan.alert = Some(format!(
                "Can't rez object '{}' at <{}, {}, {}> on parcel '{}' in region {}.",
                item.name,
                alert_coord(pos[0]),
                alert_coord(pos[1]),
                alert_coord(pos[2]),
                parcel,
                rez.region_name
            ));
            return plan;
        }
    }
    let lone = groups.len() == 1;
    for group in &mut groups {
        pre_rez_group(group, item, lone, from_user_item, rez.propagate);
    }
    // The placement loop (1038–1127).
    for (mut group, offset) in groups.into_iter().zip(offsets) {
        let Some(root) = group.parts.first_mut() else {
            continue;
        };
        if root.shape.state != 0 {
            root.attached_pos = root.group_position;
            root.shape.last_attach_point = root.shape.state;
        }
        reset_ids(&mut group);
        let selected = rez.rez_selected;
        if group
            .parts
            .first()
            .is_some_and(|root| root.shape.pcode == PCODE_PRIM)
        {
            for part in &mut group.parts {
                part.shape.state = 0;
            }
        }
        set_group(&mut group, rez.group);
        group.rez_parameter = None;
        let position = add(pos, offset);
        set_absolute_position(&mut group, position);
        plan.groups.push(RezzedGroup {
            group,
            selected,
            from_folder: item.folder,
        });
    }
    // `DoPostRezWhenFromItem` (1319–1330).
    plan.consume = !rez.bypass && item.no_copy();
    plan
}

/// The per-object half of `DoPreRezWhenFromItem` (1204–1309).
fn pre_rez_group(
    group: &mut ObjectGroup,
    item: &RezItem,
    lone: bool,
    from_user_item: Uuid,
    propagate: bool,
) {
    let Some(root) = group.parts.first_mut() else {
        return;
    };
    // Coalesced members keep their own names (1214–1221).
    if lone {
        root.name = item.name.clone();
        root.description = item.description.clone();
    }
    if item.flags & ITEM_FLAG_SLAM_SALE != 0 {
        root.sale_type = item.sale_type;
        root.sale_price = item.sale_price;
    }
    let slam = root.owner_id != item.owner
        || item.current_permissions & PERM_SLAM != 0
        || item.flags & ITEM_FLAG_SLAM_PERM != 0;
    if slam {
        root.sale_type = 0;
        root.sale_price = 10;
        if propagate {
            for part in &mut group.parts {
                part.group_mask = 0;
                if part.owner_id != part.group_id {
                    part.last_owner_id = part.owner_id;
                }
                part.owner_id = item.owner;
                part.rezzer_id = item.owner;
                change_inventory_owner(part, item.owner);
                let folded = item.base_permissions & PERM_FOLDED_MASK;
                part.next_owner_mask = if folded != 0 {
                    (folded << PERM_FOLDING_SHIFT) | PERM_MOVE
                } else {
                    item.next_permissions
                };
            }
            for part in &mut group.parts {
                apply_next_owner_permissions(part);
            }
            if !item.multiple() {
                for part in &mut group.parts {
                    part.group_mask = item.group_permissions & part.base_mask;
                    part.everyone_mask = item.everyone_permissions & part.base_mask;
                    part.next_owner_mask = item.next_permissions & part.base_mask;
                }
            }
        }
    } else {
        for part in &mut group.parts {
            part.from_user_inventory_item_id = from_user_item;
            if item.flags & ITEM_FLAG_OVERWRITE_EVERYONE != 0 {
                part.everyone_mask = item.everyone_permissions;
            }
            if item.flags & ITEM_FLAG_OVERWRITE_NEXT_OWNER != 0 {
                part.next_owner_mask = item.next_permissions;
            }
            if item.flags & ITEM_FLAG_OVERWRITE_GROUP != 0 {
                part.group_mask = item.group_permissions;
            }
        }
    }
    if let Some(root) = group.parts.first_mut() {
        trim_permissions(root);
    }
}

/// `SceneObjectPartInventory.ChangeInventoryOwner` (234–261).
fn change_inventory_owner(part: &mut ObjectPart, owner: Uuid) {
    for item in &mut part.items {
        if owner != item.owner_id {
            item.last_owner_id = item.owner_id;
        }
        item.owner_id = owner;
    }
}

/// `SceneObjectPart.ApplyNextOwnerPermissions` (5645–5657) with the
/// inventory's (1820–1831).
fn apply_next_owner_permissions(part: &mut ObjectPart) {
    part.base_mask &= part.next_owner_mask | PERM_EXPORT;
    part.owner_mask &= part.next_owner_mask;
    part.everyone_mask &= part.next_owner_mask | PERM_EXPORT;
    part.group_mask = 0;
    for item in &mut part.items {
        item.current_permissions &= item.next_permissions;
        item.base_permissions &= item.next_permissions;
        item.everyone_permissions &= item.next_permissions;
    }
}

/// `SceneObjectPart.TrimPermissions` (4759–4766), on the root only.
fn trim_permissions(part: &mut ObjectPart) {
    part.base_mask &= PERM_ALL | PERM_EXPORT;
    part.owner_mask &= PERM_ALL | PERM_EXPORT;
    part.group_mask &= PERM_ALL;
    part.everyone_mask &= PERM_ALL | PERM_EXPORT;
    part.next_owner_mask &= PERM_ALL;
}

/// `SceneObjectGroup.ResetIDs` (3971–3983): every part a random uuid and no
/// local id, link numbers kept, and every task item a random id parented to
/// its part's new uuid.
fn reset_ids(group: &mut ObjectGroup) {
    for part in &mut group.parts {
        part.uuid = Uuid::new_v4();
        part.local_id = 0;
        for item in &mut part.items {
            item.item_id = Uuid::new_v4();
            item.parent_id = part.uuid;
            item.parent_part_id = part.uuid;
        }
    }
}

/// `SceneObjectGroup.SetGroup` (6597–6617) with each part's inventory.
fn set_group(group: &mut ObjectGroup, group_id: Uuid) {
    for part in &mut group.parts {
        part.group_id = group_id;
        for item in &mut part.items {
            item.group_id = group_id;
        }
    }
}

/// `SceneObjectGroup.AbsolutePosition`'s setter: the root's group position,
/// which every part shares.
fn set_absolute_position(group: &mut ObjectGroup, position: [f32; 3]) {
    for part in &mut group.parts {
        part.group_position = position;
    }
}

fn add(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}

#[cfg(test)]
mod tests {
    //! Replays `fixtures/rez/cases.json`, written by `tools/rez-oracle` from
    //! the pinned `BasicInventoryAccessModule.RezObject` (`cargo xtask rez
    //! generate`). The "took" cases' items and assets are the ones the pinned
    //! `CopyToInventory` wrote, so they are what a C# region took; the other
    //! assets are the pinned serializer's output for hand-built groups.
    use super::*;
    use crate::obb::TracePart;
    use crate::rez::{Placement, rez_position};
    use serde_json::Value;

    const REZZER: &str = "00000000-0000-4000-8000-000000000001";

    fn fixture() -> Value {
        serde_json::from_str(include_str!("../../../fixtures/rez/cases.json"))
            .expect("the rez fixture parses")
    }

    fn uuid(value: &Value) -> Uuid {
        Uuid::parse_str(value.as_str().expect("a uuid string")).expect("a uuid")
    }

    fn u32_of(value: &Value) -> u32 {
        u32::try_from(value.as_u64().expect("a u32")).expect("fits u32")
    }

    fn vector(value: &Value) -> [f32; 3] {
        let list = value.as_array().expect("a vector");
        [0, 1, 2].map(|index| list[index].as_f64().expect("a float") as f32)
    }

    /// The scene the oracle built: no physics, a water height, the 2 by 2 by
    /// 1 target box at (128, 128, 22), and the `CanRezObject` hook.
    struct FixtureScene {
        rez: RezRay,
        deny_at_or_above_x: Option<f32>,
        checks: Vec<(usize, [f32; 3], bool)>,
    }

    struct RezRay {
        start: [f32; 3],
        end: [f32; 3],
        intersection: bool,
        target: bool,
        water: f32,
    }

    impl RezScene for FixtureScene {
        fn place(&mut self, scale: [f32; 3]) -> [f32; 3] {
            let target = TracePart {
                position: [128.0, 128.0, 22.0],
                rotation: [0.0, 0.0, 0.0, 1.0],
                scale: [2.0, 2.0, 1.0],
            };
            rez_position(Placement {
                ray_start: self.rez.start,
                ray_end: self.rez.end,
                ray_end_is_intersection: u8::from(self.rez.intersection),
                target_set: self.rez.target,
                known: self.rez.target.then_some(&target),
                scene: &[],
                water_height: self.rez.water,
                scale,
            })
        }

        fn can_rez(&mut self, count: usize, position: [f32; 3]) -> bool {
            let allowed = self
                .deny_at_or_above_x
                .is_none_or(|limit| position[0] < limit);
            self.checks.push((count, position, allowed));
            allowed
        }

        fn parcel_name(&self, _position: [f32; 3]) -> Option<String> {
            Some("Fixture Parcel".to_owned())
        }
    }

    fn item_of(value: &Value) -> RezItem {
        RezItem {
            id: uuid(&value["id"]),
            asset_id: uuid(&value["assetId"]),
            folder: uuid(&value["folder"]),
            // `RezObject` sets the owner to the rezzer before reading it.
            owner: Uuid::parse_str(REZZER).expect("rezzer"),
            name: value["name"].as_str().expect("name").to_owned(),
            description: value["description"]
                .as_str()
                .expect("description")
                .to_owned(),
            current_permissions: u32_of(&value["currentPermissions"]),
            base_permissions: u32_of(&value["basePermissions"]),
            next_permissions: u32_of(&value["nextPermissions"]),
            everyone_permissions: u32_of(&value["everyOnePermissions"]),
            group_permissions: u32_of(&value["groupPermissions"]),
            flags: u32_of(&value["flags"]),
            sale_type: u8::try_from(value["saleType"].as_u64().expect("sale type")).expect("u8"),
            sale_price: i32::try_from(value["salePrice"].as_i64().expect("price")).expect("i32"),
        }
    }

    fn asset_of(assets: &Value, key: &Value) -> RezAsset {
        let Some(key) = key.as_str() else {
            return RezAsset::Missing;
        };
        let asset = &assets[key];
        let mut data = asset["xml"]
            .as_str()
            .expect("asset xml")
            .as_bytes()
            .to_vec();
        if asset["nul"].as_bool().expect("nul flag") {
            data.push(0);
        }
        RezAsset::Data(data)
    }

    fn check_part(name: &str, part: &ObjectPart, want: &Value) {
        let text = |field: &str| want[field].as_str().expect("text").to_owned();
        assert!(
            want["uuidReset"].as_bool().expect("flag"),
            "{name}: C# reset ids"
        );
        assert_eq!(part.uuid.get_version_num(), 4, "{name}: a random uuid");
        assert_eq!(part.local_id, 0, "{name}: no local id before the scene");
        assert_eq!(
            part.link_num,
            want["linkNum"].as_i64().expect("link") as i32,
            "{name}: link"
        );
        assert_eq!(part.name, text("name"), "{name}: name");
        assert_eq!(part.description, text("description"), "{name}: description");
        assert_eq!(part.owner_id.to_string(), text("ownerId"), "{name}: owner");
        assert_eq!(
            part.last_owner_id.to_string(),
            text("lastOwnerId"),
            "{name}: last owner"
        );
        assert_eq!(
            part.rezzer_id.to_string(),
            text("rezzerId"),
            "{name}: rezzer"
        );
        assert_eq!(part.group_id.to_string(), text("groupId"), "{name}: group");
        assert_eq!(part.base_mask, u32_of(&want["baseMask"]), "{name}: base");
        assert_eq!(
            part.owner_mask,
            u32_of(&want["ownerMask"]),
            "{name}: owner mask"
        );
        assert_eq!(
            part.group_mask,
            u32_of(&want["groupMask"]),
            "{name}: group mask"
        );
        assert_eq!(
            part.everyone_mask,
            u32_of(&want["everyoneMask"]),
            "{name}: everyone"
        );
        assert_eq!(
            part.next_owner_mask,
            u32_of(&want["nextOwnerMask"]),
            "{name}: next owner"
        );
        assert_eq!(
            i64::from(part.sale_type),
            want["saleType"].as_i64().expect("sale"),
            "{name}: sale type"
        );
        assert_eq!(
            i64::from(part.sale_price),
            want["salePrice"].as_i64().expect("price"),
            "{name}: price"
        );
        assert_eq!(
            part.from_user_inventory_item_id.to_string(),
            text("fromUserInventoryItemId"),
            "{name}: from user inventory item"
        );
        assert_eq!(
            i64::from(part.shape.state),
            want["shapeState"].as_i64().expect("state"),
            "{name}: state"
        );
        assert_eq!(
            i64::from(part.shape.last_attach_point),
            want["lastAttachPoint"].as_i64().expect("point"),
            "{name}: last attach point"
        );
        assert_eq!(
            part.attached_pos,
            vector(&want["attachedPos"]),
            "{name}: attached pos"
        );
        assert_eq!(
            part.offset,
            vector(&want["offsetPosition"]),
            "{name}: offset"
        );
        assert_eq!(part.shape.scale, vector(&want["scale"]), "{name}: scale");
        let rotation = want["rotation"].as_array().expect("rotation");
        let rotation = [0, 1, 2, 3].map(|index| rotation[index].as_f64().expect("float") as f32);
        assert_eq!(part.rotation, rotation, "{name}: rotation");
        let items = want["items"].as_array().expect("items");
        assert_eq!(part.items.len(), items.len(), "{name}: task item count");
        for (item, want) in part.items.iter().zip(items) {
            assert!(
                want["idReset"].as_bool().expect("flag"),
                "{name}: C# reset item ids"
            );
            assert_eq!(item.item_id.get_version_num(), 4, "{name}: item id random");
            assert!(want["parentIsPart"].as_bool().expect("flag"));
            assert_eq!(item.parent_id, part.uuid, "{name}: item parent");
            assert_eq!(item.parent_part_id, part.uuid, "{name}: item parent part");
            assert_eq!(
                item.owner_id.to_string(),
                want["ownerId"].as_str().expect("owner"),
                "{name}: item owner"
            );
            assert_eq!(
                item.last_owner_id.to_string(),
                want["lastOwnerId"].as_str().expect("last"),
                "{name}: item last owner"
            );
            assert_eq!(
                item.group_id.to_string(),
                want["groupId"].as_str().expect("group"),
                "{name}: item group"
            );
            assert_eq!(
                item.current_permissions,
                u32_of(&want["currentPermissions"]),
                "{name}: item current"
            );
            assert_eq!(
                item.base_permissions,
                u32_of(&want["basePermissions"]),
                "{name}: item base"
            );
            assert_eq!(
                item.everyone_permissions,
                u32_of(&want["everyonePermissions"]),
                "{name}: item everyone"
            );
            assert_eq!(
                item.next_permissions,
                u32_of(&want["nextPermissions"]),
                "{name}: item next"
            );
            assert_eq!(
                item.group_permissions,
                u32_of(&want["groupPermissions"]),
                "{name}: item group perms"
            );
        }
    }

    #[test]
    fn the_rez_oracle_records_match_ferroan_s_plan() {
        let fixture = fixture();
        let assets = &fixture["assets"];
        let cases = fixture["cases"].as_array().expect("cases");
        assert_eq!(cases.len(), 26);
        for case in cases {
            let input = &case["input"];
            let want = &case["expected"];
            let name = input["name"].as_str().expect("name");
            // A missing item stops the worker before the frame: C# asks the
            // user inventory, then the library, and rezzes nothing.
            if want["item"].is_null() {
                assert_eq!(
                    want["calls"],
                    serde_json::json!(["getItem", "libraryItem"]),
                    "{name}"
                );
                assert!(
                    want["groups"].as_array().expect("groups").is_empty(),
                    "{name}"
                );
                continue;
            }
            let ray = &input["rez"];
            let group = if ray["group"].as_bool().expect("group flag") {
                Uuid::parse_str("00000000-0000-4000-8000-000000000005").expect("group")
            } else {
                Uuid::nil()
            };
            let rez = RezFromInventory {
                item: item_of(&want["item"]),
                asset: asset_of(assets, &want["asset"]),
                ray_start: vector(&ray["rayStart"]),
                ray_end: vector(&ray["rayEnd"]),
                ray_target: Uuid::nil(),
                ray_end_is_intersection: ray["rayEndIsIntersection"].as_bool().expect("flag"),
                rez_selected: ray["rezSelected"].as_bool().expect("flag"),
                group,
                propagate: ray["propagate"].as_bool().expect("flag"),
                bypass: ray["bypass"].as_bool().expect("flag"),
                region_name: "Fixture".to_owned(),
            };
            let mut scene = FixtureScene {
                rez: RezRay {
                    start: rez.ray_start,
                    end: rez.ray_end,
                    intersection: rez.ray_end_is_intersection,
                    target: ray["target"].as_bool().expect("flag"),
                    water: ray["waterHeight"].as_f64().expect("water") as f32,
                },
                deny_at_or_above_x: ray["denyAtOrAboveX"].as_f64().map(|limit| limit as f32),
                checks: Vec::new(),
            };
            let plan = plan_rez(&rez, &mut scene);

            let checks: Vec<(usize, [f32; 3], bool)> = want["rezChecks"]
                .as_array()
                .expect("checks")
                .iter()
                .map(|check| {
                    (
                        check["count"].as_u64().expect("count") as usize,
                        vector(&check["position"]),
                        check["allowed"].as_bool().expect("allowed"),
                    )
                })
                .collect();
            assert_eq!(scene.checks, checks, "{name}: CanRezObject calls");
            let alerts: Vec<String> =
                serde_json::from_value(want["alerts"].clone()).expect("alerts");
            assert_eq!(
                plan.alert.into_iter().collect::<Vec<_>>(),
                alerts,
                "{name}: alerts"
            );
            let agent_alerts: Vec<String> =
                serde_json::from_value(want["agentAlerts"].clone()).expect("agent alerts");
            assert_eq!(
                plan.agent_alert.into_iter().collect::<Vec<_>>(),
                agent_alerts,
                "{name}: agent alerts"
            );
            let bulk: Vec<String> =
                serde_json::from_value(want["bulkUpdates"].clone()).expect("bulk");
            let ours: Vec<String> = plan
                .bulk_update
                .then(|| rez.item.id.to_string())
                .into_iter()
                .collect();
            assert_eq!(ours, bulk, "{name}: bulk inventory update");
            let deleted: Vec<String> =
                serde_json::from_value(want["deleted"].clone()).expect("deleted");
            let ours: Vec<String> = plan
                .consume
                .then(|| format!("{REZZER}:{}", rez.item.id))
                .into_iter()
                .collect();
            assert_eq!(ours, deleted, "{name}: consumed item");

            let groups = want["groups"].as_array().expect("groups");
            assert_eq!(plan.groups.len(), groups.len(), "{name}: group count");
            for (rezzed, want) in plan.groups.iter().zip(groups) {
                assert_eq!(
                    rezzed.selected,
                    want["isSelected"].as_bool().expect("flag"),
                    "{name}: selected"
                );
                assert_eq!(
                    rezzed.from_folder.to_string(),
                    want["fromFolderId"].as_str().expect("folder"),
                    "{name}: from folder"
                );
                assert!(
                    !want["isAttachment"].as_bool().expect("flag"),
                    "{name}: not an attachment"
                );
                let root = rezzed.group.parts.first().expect("a root");
                assert_eq!(
                    root.group_position,
                    vector(&want["absolutePosition"]),
                    "{name}: position"
                );
                assert!(
                    rezzed.group.rez_parameter.is_none(),
                    "{name}: rez parameter cleared"
                );
                let parts = want["parts"].as_array().expect("parts");
                assert_eq!(rezzed.group.parts.len(), parts.len(), "{name}: part count");
                for (part, want) in rezzed.group.parts.iter().zip(parts) {
                    check_part(name, part, want);
                    // `CreateSelected` is the root's, and the frame sends it.
                    assert_eq!(
                        want["createSelected"].as_bool().expect("flag"),
                        rezzed.selected && part.link_num <= 1,
                        "{name}: create selected"
                    );
                }
            }
        }
    }

    /// The reverse direction. Every asset the C# rez read is written again by
    /// Ferroan's own serializer from what Ferroan read, byte for byte, so the
    /// asset a Ferroan take stores for these objects is the asset the C#
    /// region rezzed above. The take oracle's replay (`take.rs`) proves the
    /// take plan around that serializer against the pinned `CopyToInventory`.
    #[test]
    fn ferroan_writes_the_assets_the_csharp_rez_read() {
        let fixture = fixture();
        let assets = fixture["assets"].as_object().expect("assets");
        let mut written = 0;
        for (key, asset) in assets {
            let xml = asset["xml"].as_str().expect("xml");
            let ours = if xml.starts_with("<CoalescedObject") {
                let mut groups = crate::from_coalesced_xml(xml)
                    .unwrap_or_else(|| panic!("{key}: the coalesced asset reads"));
                for part in groups.iter_mut().flat_map(|group| group.parts.iter_mut()) {
                    part.inventory_serial = None;
                }
                crate::to_coalesced_xml(&groups).expect("the coalesced asset writes")
            } else if let Some(mut group) = crate::from_original_xml(xml) {
                for part in &mut group.parts {
                    part.inventory_serial = None;
                }
                crate::to_original_xml(&group)
            } else {
                // The empty and the truncated assets the refusal cases read.
                assert!(
                    xml.is_empty() || xml.ends_with("<RootPart>"),
                    "{key}: only the refusal assets fail to read"
                );
                continue;
            };
            assert!(
                asset["nul"].as_bool().expect("nul") || xml.starts_with("<CoalescedObject"),
                "{key}: C# stores the NUL"
            );
            assert_eq!(ours, xml, "{key}: Ferroan writes the asset C# rezzed");
            written += 1;
        }
        assert_eq!(written, 10);
    }

    /// Q73 self-review: a coalesced member whose offset does not parse is the
    /// pinned `IndexOutOfRangeException` corner. C# reads the member into the
    /// object list but not into `veclist`, and the per-object check
    /// (`InventoryAccessModule.cs` 1183–1184) indexes past `veclist` before
    /// any object or item changes: nothing is rezzed and nothing is deleted.
    /// Ferroan answers the same nothing — `objects_to_rez` marks the document
    /// `broken` at the member, and `plan_rez` returns before any check, so no
    /// group, no alert, no bulk update, and the item stays. The one corner
    /// that diverges — C#'s module-level refusal firing first sends the bulk
    /// update where Ferroan stays silent — is in docs/found/Q73.md; this pins
    /// Ferroan's side of it. The item is no-copy on purpose: were the plan to
    /// run to its end, `consume` would answer true and the assertion would
    /// catch it.
    #[test]
    fn a_broken_coalesced_member_rezzes_nothing_silently() {
        use crate::xml::blank_part;
        let member = |id: u128, name: &str| {
            let mut part = blank_part();
            part.uuid = Uuid::from_u128(id);
            part.name = name.into();
            part.owner_id = Uuid::parse_str(REZZER).expect("rezzer");
            part.shape.pcode = 9;
            part.shape.scale = [0.5; 3];
            ObjectGroup {
                from_item_id: Uuid::nil(),
                rez_parameter: None,
                parts: vec![part],
            }
        };
        let mut xml = crate::to_coalesced_xml(&[member(0x71, "First"), member(0x72, "Second")])
            .expect("the coalesced asset writes");
        // The second member's offset stops being a number: the pin's
        // `Convert.ToSingle` throws on it, and the member never reaches the
        // list the per-object check indexes. `offsetx` is written only on the
        // wrappers, so the last one is the second member's.
        let marker = "offsetx=\"";
        let at = xml.rfind(marker).expect("the second member's offset");
        let start = at + marker.len();
        let end = start + xml[start..].find('"').expect("the offset's close");
        xml.replace_range(start..end, "not-a-number");

        let objects = objects_to_rez(xml.as_bytes());
        assert!(objects.broken, "the member's offset did not parse");
        assert!(!objects.single, "a coalesced document");
        assert_eq!(objects.groups.len(), 1, "the first member was read");
        assert_eq!(
            objects.offsets.len(),
            1,
            "the second member's offset is lost"
        );

        let rez = RezFromInventory {
            item: RezItem {
                id: Uuid::from_u128(0x51),
                asset_id: Uuid::from_u128(0x52),
                folder: Uuid::from_u128(0x53),
                owner: Uuid::parse_str(REZZER).expect("rezzer"),
                name: "Coalesced".into(),
                description: String::new(),
                current_permissions: PERM_ALL & !PERM_COPY,
                base_permissions: PERM_ALL & !PERM_COPY,
                next_permissions: PERM_MOVE,
                everyone_permissions: 0,
                group_permissions: 0,
                flags: 0,
                sale_type: 0,
                sale_price: 0,
            },
            asset: RezAsset::Data(xml.into_bytes()),
            ray_start: [128.0, 128.0, 40.0],
            ray_end: [128.0, 128.0, 25.0],
            ray_target: Uuid::nil(),
            ray_end_is_intersection: false,
            rez_selected: false,
            group: Uuid::nil(),
            propagate: true,
            bypass: false,
            region_name: "Fixture".into(),
        };
        let mut scene = FixtureScene {
            rez: RezRay {
                start: rez.ray_start,
                end: rez.ray_end,
                intersection: false,
                target: false,
                water: 0.0,
            },
            deny_at_or_above_x: None,
            checks: Vec::new(),
        };
        let plan = plan_rez(&rez, &mut scene);
        assert!(plan.groups.is_empty(), "nothing is rezzed");
        assert!(
            plan.agent_alert.is_none(),
            "the handler throws, saying nothing"
        );
        assert!(plan.alert.is_none(), "no per-object refusal runs");
        assert!(!plan.bulk_update, "no refusal puts the item back");
        assert!(!plan.consume, "DoPostRezWhenFromItem never runs");
        assert!(scene.checks.is_empty(), "the plan returns before any check");
    }

    /// Q73 first-pass review fix: an asset past `MAX_OBJECT_XML_BYTES` is
    /// Ferroan's own refusal — `bounded` reports it under `object.xml-bytes`,
    /// whose reporting `object_xml_bounds_refuse_through_diagnostics` pins —
    /// not the pin's parse failure. The pin has no ceiling on the coalesced
    /// path and its single-object reader stops at 10,000,000 characters, so
    /// the shape must not read as a corrupt asset `DoPostRezWhenFromItem`
    /// would consume: `plan_rez` returns on the `oversized` flag before the
    /// placement, the checks and the consumption, the no-copy item stays in
    /// the folder, and the divergence is recorded in docs/found/Q73.md. The
    /// item is no-copy on purpose: were the plan to run to its end,
    /// `consume` would answer true and the assertion would catch it. The
    /// 26-case replay pins that a readable asset never takes the refusal.
    #[test]
    fn an_oversized_asset_rezzes_nothing_and_keeps_the_item() {
        let over =
            usize::try_from(crate::objects::MAX_OBJECT_XML_BYTES).expect("the ceiling fits") + 1;
        let data = vec![b' '; over];
        let objects = objects_to_rez(&data);
        assert!(objects.oversized, "the asset passed the byte ceiling");
        assert!(
            !objects.broken,
            "the refusal is not the broken-member corner"
        );
        assert!(objects.groups.is_empty(), "nothing was read");

        let rez = RezFromInventory {
            item: RezItem {
                id: Uuid::from_u128(0x51),
                asset_id: Uuid::from_u128(0x52),
                folder: Uuid::from_u128(0x53),
                owner: Uuid::parse_str(REZZER).expect("rezzer"),
                name: "Oversized".into(),
                description: String::new(),
                current_permissions: PERM_ALL & !PERM_COPY,
                base_permissions: PERM_ALL & !PERM_COPY,
                next_permissions: PERM_MOVE,
                everyone_permissions: 0,
                group_permissions: 0,
                flags: 0,
                sale_type: 0,
                sale_price: 0,
            },
            asset: RezAsset::Data(data),
            ray_start: [128.0, 128.0, 40.0],
            ray_end: [128.0, 128.0, 25.0],
            ray_target: Uuid::nil(),
            ray_end_is_intersection: false,
            rez_selected: false,
            group: Uuid::nil(),
            propagate: true,
            bypass: false,
            region_name: "Fixture".into(),
        };
        let mut scene = FixtureScene {
            rez: RezRay {
                start: rez.ray_start,
                end: rez.ray_end,
                intersection: false,
                target: false,
                water: 0.0,
            },
            deny_at_or_above_x: None,
            checks: Vec::new(),
        };
        let plan = plan_rez(&rez, &mut scene);
        assert!(plan.groups.is_empty(), "nothing is rezzed");
        assert!(
            plan.agent_alert.is_none(),
            "the refusal says nothing to the agent"
        );
        assert!(plan.alert.is_none(), "no per-object refusal runs");
        assert!(!plan.bulk_update, "no refusal puts the item back");
        assert!(!plan.consume, "DoPostRezWhenFromItem never runs");
        assert!(scene.checks.is_empty(), "the plan returns before any check");
    }

    /// Q73 self-review: the probe's record of `Convert.ToSingle(string)`
    /// under en-US — the culture the pin fixes (`Culture.cs`, applied by
    /// `ProcessSetupService` at startup and by the UDP server per thread)
    /// — on runtime 10.0.14, the version the pin ships, recorded
    /// 10 December 2026, the special-value and ∞ spellings re-recorded in
    /// the review round's probe. Every spelling and every answer below is
    /// the probe's, not hand-measured: the accepted table carries the
    /// probe's bits, the special-value spellings the runtime's own
    /// `FFC00000` and its infinity bits, and the refused table every
    /// spelling the probe answered `FormatException`. docs/found/Q73.md
    /// records the culture divergences the probe settled: the ASCII
    /// Infinity and inf families parse under the invariant culture and
    /// are refused here with the reference culture's answer, the en-US
    /// `∞` symbols the culture carries parse at the runtime's infinity
    /// bits, and a de-DE server reads other separators, which Ferroan
    /// does not model.
    #[test]
    fn the_to_single_grammar_matches_the_probe() {
        let accepted: &[(&str, u32)] = &[
            ("0", 0x0000_0000),
            ("5", 0x40A0_0000),
            ("-5", 0xC0A0_0000),
            ("+5", 0x40A0_0000),
            ("0.1", 0x3DCC_CCCD),
            ("-0.0", 0x8000_0000),
            ("1.5", 0x3FC0_0000),
            ("256.0", 0x4380_0000),
            ("12", 0x4140_0000),
            ("00012", 0x4140_0000),
            ("-0", 0x8000_0000),
            ("0.0000", 0x0000_0000),
            (".5", 0x3F00_0000),
            ("5.", 0x40A0_0000),
            ("1.", 0x3F80_0000),
            ("-.5", 0xBF00_0000),
            ("+.5", 0x3F00_0000),
            ("1,000", 0x447A_0000),
            ("1,02,4", 0x4480_0000),
            ("1,,024", 0x4480_0000),
            ("1024,", 0x4480_0000),
            ("1,000.5", 0x447A_2000),
            ("1,000e2", 0x47C3_5000),
            ("12,345.678", 0x4640_E6B6),
            ("1,000,000", 0x4974_2400),
            ("12,34,56,7", 0x4996_B438),
            ("1,000 ", 0x447A_0000),
            ("12,345.678e1", 0x47F1_2064),
            ("1,000.5e-2", 0x4120_147B),
            ("1e3", 0x447A_0000),
            ("1E3", 0x447A_0000),
            ("1e-3", 0x3A83_126F),
            ("1e+3", 0x447A_0000),
            ("1e400", 0x7F80_0000),
            ("-1e400", 0xFF80_0000),
            ("1e-400", 0x0000_0000),
            ("1e999", 0x7F80_0000),
            ("-1e-999", 0x8000_0000),
            ("1e999999999999999999999", 0x7F80_0000),
            ("1e308", 0x7F80_0000),
            ("1e309", 0x7F80_0000),
            ("3.4028235e38", 0x7F7F_FFFF),
            ("3.4028236e38", 0x7F80_0000),
            ("99999999999999999999", 0x60AD_78EC),
            ("1e-45", 0x0000_0001),
            ("5e-46", 0x0000_0000),
            ("1.4e-45", 0x0000_0001),
            (" 12 ", 0x4140_0000),
            ("\t12", 0x4140_0000),
            ("12\n", 0x4140_0000),
            ("\u{000B}12", 0x4140_0000),
            ("\u{000C}12", 0x4140_0000),
            ("\r12", 0x4140_0000),
            ("  12  ", 0x4140_0000),
            (" 1,000 ", 0x447A_0000),
            ("12\u{0000}", 0x4140_0000),
            ("12 \u{0000}", 0x4140_0000),
            ("1,024 \u{0000}", 0x4480_0000),
            // the review round's numeric edges, at the probe's bits
            ("12.0", 0x4140_0000),
            ("+0", 0x0000_0000),
            ("-5.", 0xC0A0_0000),
            ("0.000000000000000000000001", 0x179A_BE15),
        ];
        for (text, bits) in accepted {
            let got = to_single(Some(text)).unwrap_or_else(|| panic!("'{text}' must parse"));
            assert_eq!(got.to_bits(), *bits, "the probe's bits for '{text}'");
        }
        // The special-value fallback: NaN in every case, sign and
        // Unicode-or-ASCII-whitespace padding, at the runtime's own bits —
        // the runtime's NaN carries its sign bit under every spelling.
        for text in [
            "NaN",
            "nan",
            "Nan",
            "-NaN",
            "+NaN",
            "NAN",
            "nAn",
            "-nan",
            "+nan",
            "NaN ",
            " NaN",
            "  NaN  ",
            "NaN\t",
            "\tNaN",
            "NaN\r\n",
            "NaN\u{00A0}",
            "\u{3000}NaN",
            "\u{00A0}-NaN",
            "\u{00A0}+NaN",
        ] {
            let got = to_single(Some(text)).unwrap_or_else(|| panic!("'{text}' must parse"));
            assert!(got.is_nan(), "'{text}' is NaN");
            assert_eq!(
                got.to_bits(),
                0xFFC0_0000,
                "the runtime's NaN bits for '{text}'"
            );
        }
        // The en-US infinity symbols the NumberFormatInfo carries, with
        // the optional sign and the padding the probe recorded.
        for (text, bits) in [
            ("\u{221E}", 0x7F80_0000),
            ("+\u{221E}", 0x7F80_0000),
            ("-\u{221E}", 0xFF80_0000),
            (" \u{221E} ", 0x7F80_0000),
            ("\u{221E} ", 0x7F80_0000),
            (" \u{221E}", 0x7F80_0000),
            ("+\u{221E} ", 0x7F80_0000),
            ("-\u{221E}\u{00A0}", 0xFF80_0000),
            ("\u{00A0}\u{221E}", 0x7F80_0000),
            ("\u{3000}\u{221E}", 0x7F80_0000),
        ] {
            let got = to_single(Some(text)).unwrap_or_else(|| panic!("'{text}' must parse"));
            assert_eq!(got.to_bits(), bits, "the probe's bits for '{text}'");
        }
        let refused: &[&str] = &[
            // a leading comma, or a comma in the fraction
            ",1000",
            "1.000,5",
            // the Infinity keyword family, every case and sign
            "Infinity",
            "-Infinity",
            "+Infinity",
            "infinity",
            "INF",
            "Inf",
            "INFINITY",
            "InFiNiTy",
            "iNf",
            "+inf",
            "+Inf",
            "inf",
            "-inf",
            " Infinity",
            "Infinity ",
            // the NaN keyword must be the whole number
            "NaNx",
            "xNaN",
            // a special word with a NUL or a stray byte is not one: the
            // fallback trims Unicode whitespace and strips no NULs
            "NaN\u{0000}",
            "\u{0000}NaN",
            "NaN\n\u{0000}",
            "NaN\u{00A0}\u{0000}",
            // the ∞ symbols with the forms the probe throws on
            "\u{221E}\u{0000}",
            "\u{0000}\u{221E}",
            "+-\u{221E}",
            "--\u{221E}",
            "++\u{221E}",
            "+ \u{221E}",
            "- \u{221E}",
            "\u{221E}x",
            "\u{221E}12",
            "12\u{221E}",
            // not numbers at all
            "1_000",
            "0x10",
            "1d",
            "1f",
            "TRUE",
            "e3",
            ".e3",
            "1e",
            "1.5e",
            "1.2e3.4",
            "",
            " ",
            "-",
            ".",
            "1.2.3",
            "--1",
            "++1",
            ",",
            "12 12",
            // the NUL edges the probe recorded as refused
            "12\u{0000} ",
            "\u{0000}12",
            "1,024\u{0000} ",
            // whitespace the numeric set does not carry
            "\u{00A0}12",
            "12\u{00A0}",
            "\u{3000}12",
            "12\u{3000}",
            // digit shapes the reference culture does not read
            "\u{FF11}\u{FF12}\u{FF13}",
            "\u{0661}\u{0662}\u{0663}",
        ];
        for text in refused {
            assert!(to_single(Some(text)).is_none(), "'{text}' must be refused");
        }
        assert!(
            to_single(None).is_none(),
            "a missing attribute is the empty string"
        );
    }

    /// The same grammar through the production reader: a grouped member
    /// offset is the number the runtime reads, and a U+00A0-padded one is
    /// a spelling the runtime refuses — the document breaks at the member
    /// exactly as the pinned `Convert.ToSingle` throws.
    #[test]
    fn the_coalesced_reader_takes_the_runtime_s_number_spellings() {
        use crate::xml::blank_part;
        let member = |id: u128, name: &str| {
            let mut part = blank_part();
            part.uuid = Uuid::from_u128(id);
            part.name = name.into();
            part.owner_id = Uuid::parse_str(REZZER).expect("rezzer");
            part.shape.pcode = 9;
            part.shape.scale = [0.5; 3];
            ObjectGroup {
                from_item_id: Uuid::nil(),
                rez_parameter: None,
                parts: vec![part],
            }
        };
        let two_members = || {
            crate::to_coalesced_xml(&[member(0x71, "First"), member(0x72, "Second")])
                .expect("the coalesced asset writes")
        };
        let second_offset = |xml: &String| {
            // `offsetx` is written only on the wrappers, so the last one
            // is the second member's.
            let marker = "offsetx=\"";
            let at = xml.rfind(marker).expect("the second member's offset");
            let start = at + marker.len();
            let end = start + xml[start..].find('"').expect("the offset's close");
            start..end
        };

        let mut xml = two_members();
        let range = second_offset(&xml);
        xml.replace_range(range, "1,024");
        let objects = objects_to_rez(xml.as_bytes());
        assert!(!objects.broken, "the runtime reads a grouped offset");
        assert!(!objects.single, "a coalesced document");
        assert_eq!(objects.groups.len(), 2, "both members read");
        assert_eq!(objects.offsets.len(), 2, "both offsets read");
        assert_eq!(objects.offsets[1][0], 1024.0, "the grouped offset's value");

        let mut xml = two_members();
        let range = second_offset(&xml);
        xml.replace_range(range, "\u{A0}12");
        let objects = objects_to_rez(xml.as_bytes());
        assert!(objects.broken, "the runtime refuses a NBSP-padded offset");
        assert_eq!(objects.groups.len(), 1, "the first member was read");
        assert_eq!(
            objects.offsets.len(),
            1,
            "the second member's offset is lost"
        );

        // The en-US infinity symbols the review round's probe recorded:
        // the reader answers the bare symbol at the runtime's infinity
        // bits, and a NUL behind the symbol breaks the document exactly
        // as the runtime's throw does.
        let mut xml = two_members();
        let range = second_offset(&xml);
        xml.replace_range(range, "\u{221E}");
        let objects = objects_to_rez(xml.as_bytes());
        assert!(!objects.broken, "the runtime reads the infinity symbol");
        assert_eq!(objects.offsets.len(), 2, "both offsets read");
        assert!(
            objects.offsets[1][0].is_infinite() && objects.offsets[1][0] > 0.0,
            "the symbol reads +Infinity"
        );

        let mut xml = two_members();
        let range = second_offset(&xml);
        xml.replace_range(range, "\u{221E}\u{0000}");
        let objects = objects_to_rez(xml.as_bytes());
        assert!(objects.broken, "the runtime refuses a NUL-padded symbol");
    }

    /// The refusal alert's coordinate format: the probe's F3 recording
    /// under en-US on runtime 10.0.14, value by value at the probe's
    /// bits. The exact ties round to even on both sides — the review's
    /// away-from-zero reading of F3 fails these rows, and the probe's
    /// rows are the proof.
    #[test]
    #[allow(clippy::excessive_precision)]
    fn the_alert_coordinates_match_the_pinned_format() {
        let cases: &[(f32, &str)] = &[
            // the ties: u/16 with u odd, exact in f32
            (0.0625, "0.062"),
            (-0.0625, "-0.062"),
            (0.1875, "0.188"),
            (2.3125, "2.312"),
            (0.9375, "0.938"),
            (-2.3125, "-2.312"),
            (1000.0625, "1000.062"),
            (65535.9375, "65535.938"),
            (1048575.9375, "1048575.938"),
            (0.3125, "0.312"),
            (5.0625, "5.062"),
            // the finite battery at the probe's bits
            (f32::from_bits(0x3DCC_CCCD), "0.100"),
            (f32::from_bits(0x402B_3333), "2.675"),
            (f32::from_bits(0x8000_0000), "-0.000"),
            (0.0, "0.000"),
            (12.5, "12.500"),
            (f32::from_bits(0x3A03_126F), "0.001"),
            (f32::from_bits(0x60AD_78EC), "100000002004087734272.000"),
            (f32::from_bits(0x47F1_2065), "123456.789"),
            (f32::from_bits(0xC7F1_2065), "-123456.789"),
            (f32::MAX, "340282346638528859811704183484516925440.000"),
            (f32::from_bits(0x0000_0001), "0.000"),
            (-1.5, "-1.500"),
            (f32::from_bits(0x3F80_1062), "1.000"),
            // the divergence: the culture's infinity symbols, and NaN
            (f32::INFINITY, "\u{221E}"),
            (f32::NEG_INFINITY, "-\u{221E}"),
            (f32::from_bits(0xFFC0_0000), "NaN"),
            (f32::from_bits(0x7FC0_0000), "NaN"),
        ];
        for (value, want) in cases {
            assert_eq!(alert_coord(*value), *want, "the probe's F3 for {value:?}");
        }
    }

    /// The refusal alert end to end through `plan_rez`: the pinned alert
    /// template with the probe's coordinate format — the tie coordinates
    /// reading "0.062" and the non-finite ones "\u{221E}", "-\u{221E}"
    /// and "NaN" exactly as the pinned `string.Format` answers them under
    /// en-US (the probe's two ALERT rows, with the same item name, parcel
    /// and region).
    #[test]
    fn the_refusal_alert_matches_the_pinned_template() {
        use crate::xml::blank_part;

        struct AlertScene {
            placed: [f32; 3],
            allow_first: bool,
        }

        impl RezScene for AlertScene {
            fn place(&mut self, _scale: [f32; 3]) -> [f32; 3] {
                self.placed
            }
            fn can_rez(&mut self, _count: usize, _position: [f32; 3]) -> bool {
                let answer = self.allow_first;
                self.allow_first = false;
                answer
            }
            fn parcel_name(&self, _position: [f32; 3]) -> Option<String> {
                Some("Home".to_owned())
            }
        }

        let member = || {
            let mut part = blank_part();
            part.uuid = Uuid::from_u128(0x71);
            part.name = "Box".into();
            part.owner_id = Uuid::parse_str(REZZER).expect("rezzer");
            part.shape.pcode = 9;
            part.shape.scale = [0.5; 3];
            ObjectGroup {
                from_item_id: Uuid::nil(),
                rez_parameter: None,
                parts: vec![part],
            }
        };
        let xml = crate::to_coalesced_xml(&[member()]).expect("the coalesced asset writes");
        let objects = objects_to_rez(xml.as_bytes());
        assert!(!objects.broken, "the asset reads");
        assert!(!objects.single, "a coalesced document");
        assert_eq!(objects.groups.len(), 1, "the member reads");
        let bbox = objects.bbox;

        let rez = RezFromInventory {
            item: RezItem {
                id: Uuid::from_u128(0x101),
                asset_id: Uuid::from_u128(0x202),
                folder: Uuid::from_u128(0x303),
                owner: Uuid::parse_str(REZZER).expect("rezzer"),
                name: "Box".into(),
                description: String::new(),
                current_permissions: PERM_COPY,
                base_permissions: PERM_COPY,
                next_permissions: PERM_COPY,
                everyone_permissions: 0,
                group_permissions: 0,
                flags: 0,
                sale_type: 0,
                sale_price: 0,
            },
            asset: RezAsset::Data(xml.as_bytes().to_vec()),
            ray_start: [0.0; 3],
            ray_end: [0.0; 3],
            ray_target: Uuid::nil(),
            ray_end_is_intersection: false,
            rez_selected: false,
            group: Uuid::nil(),
            propagate: false,
            bypass: false,
            region_name: "Ferroan".into(),
        };

        // The tie case: the placed vector minus the coalesced bbox half is
        // the coordinate the alert prints; the round trip is exact in f32.
        let placed = [
            0.0625 + bbox[0] / 2.0,
            0.0625 + bbox[1] / 2.0,
            0.0625 + bbox[2] / 2.0,
        ];
        let back = [
            placed[0] - bbox[0] / 2.0,
            placed[1] - bbox[1] / 2.0,
            placed[2] - bbox[2] / 2.0,
        ];
        assert_eq!(back, [0.0625; 3], "the placement round trip is exact");
        let mut scene = AlertScene {
            placed,
            allow_first: true,
        };
        let plan = plan_rez(&rez, &mut scene);
        assert_eq!(
            plan.alert.as_deref(),
            Some(
                "Can't rez object 'Box' at <0.062, 0.062, 0.062> on parcel 'Home' in region Ferroan."
            ),
            "the probe's tie alert"
        );

        // The non-finite case: an overflowed or \u{221E}-spelled
        // coordinate reaches the alert as the culture's symbols.
        let mut scene = AlertScene {
            placed: [f32::INFINITY, f32::NEG_INFINITY, f32::NAN],
            allow_first: true,
        };
        let plan = plan_rez(&rez, &mut scene);
        assert_eq!(
            plan.alert.as_deref(),
            Some(
                "Can't rez object 'Box' at <\u{221E}, -\u{221E}, NaN> on parcel 'Home' in region Ferroan."
            ),
            "the probe's non-finite alert"
        );
    }
}
