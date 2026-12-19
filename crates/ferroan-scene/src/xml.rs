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
// Copyright (c) 2006-2016, openmetaverse.co
// All rights reserved.
//
// - Redistribution and use in source and binary forms, with or without
//   modification, are permitted provided that the following conditions are met:
//
// - Redistributions of source code must retain the above copyright notice, this
//   list of conditions and the following disclaimer.
// - Neither the name of the openmetaverse.co nor the names
//   of its contributors may be used to endorse or promote products derived from
//   this software without specific prior written permission.
//
// THIS SOFTWARE IS PROVIDED BY THE COPYRIGHT HOLDERS AND CONTRIBUTORS "AS IS"
// AND ANY EXPRESS OR IMPLIED WARRANTIES, INCLUDING, BUT NOT LIMITED TO, THE
// IMPLIED WARRANTIES OF MERCHANTABILITY AND FITNESS FOR A PARTICULAR PURPOSE
// ARE DISCLAIMED. IN NO EVENT SHALL THE COPYRIGHT OWNER OR CONTRIBUTORS BE
// LIABLE FOR ANY DIRECT, INDIRECT, INCIDENTAL, SPECIAL, EXEMPLARY, OR
// CONSEQUENTIAL DAMAGES (INCLUDING, BUT NOT LIMITED TO, PROCUREMENT OF
// SUBSTITUTE GOODS OR SERVICES; LOSS OF USE, DATA, OR PROFITS; OR BUSINESS
// INTERRUPTION) HOWEVER CAUSED AND ON ANY THEORY OF LIABILITY, WHETHER IN
// CONTRACT, STRICT LIABILITY, OR TORT (INCLUDING NEGLIGENCE OR OTHERWISE)
// ARISING IN ANY WAY OUT OF THE USE OF THIS SOFTWARE, EVEN IF ADVISED OF THE
// POSSIBILITY OF SUCH DAMAGE.
//
// Ported to Rust for Ferroan from SceneObjectSerializer.cs (the writer),
// SOPVehicle.ToXml2, PhysicsInertiaData.ToXml2, KeyframeMotion.Serialize,
// SceneObjectPart.SerializeAnimations, PrimitiveBaseShape extra params,
// MediaList.ToXml and RenderMaterialsOvrToRawBin, and DAMap.ToXml, at
// OpenSim-Tranquillity `dev-build`
// @ c401bceecd1684832ae8ba86a31b5ee01a4ded7b.
// PrimFlags, profile and hollow names, and MediaEntry.GetOSD follow
// libopenmetaverse
// @ a3596616c1c8cf23d2cfb9c71e0b0b4dd36d7d6b.
//
// Q677's addition follows SceneObjectSerializer.cs (SOPToXml2's `CreatorData`
// and `home` branch at 1652–1658, the four `wipe-owners` ids at 1718–1727,
// WriteTaskInventory and WriteUUID), ExternalRepresentationUtils.CalcCreatorData
// and UserManagementModule.GetUserName, at OpenSim-NGC/OpenSim-Tranquillity
// `develop`
// @ 7dbaf74dd6d4c520d31875b7e37a31fade29323a. `SceneObjectSerializer.cs` is a
// different blob at that revision from the `dev-build` one above; NOTICE.md
// records the blob comparison at Pin9 and Pin10, and which halves of
// `--publish` and `-home` are not ported here.
//
// Source/OpenSim.Region.Framework/Scenes/LinksetData.cs at
// c401bceecd1684832ae8ba86a31b5ee01a4ded7b has no licence header.
// LICENSE.txt at that revision says OpenSimulator-originated code is BSD
// (Copyright (c) Contributors, http://opensimulator.org/, the notice above)
// and new Tranquillity files are MPL-2.0:
//
// Copyright (c) 2025 Utopia Skye LLC
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.
//
// The file's history in Tranquillity starts in 2023, so which of the two
// applies is not certain. This port keeps both. Both allow the port to
// form part of Ferroan's MIT-licensed work.
// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT

//! XML2 and original-format object XML for a loaded [`ObjectGroup`].
//!
//! [`to_xml2`] and [`to_original_xml`] write a group. [`from_xml2`] and
//! [`from_original_xml`] read one back. A child element whose name is not in
//! the part, inventory or shape tables is skipped.
//!
//! Both forms omit the XML declaration and write no indentation. A part that
//! has task items has inventory serial 1. Folder id is the part id. Region
//! handle, category, ownership cost, buoyancy, force and torque are zero.
//! Sound queueing is false, unsitting is allowed, and a scripted sit is not
//! required. Local id and parent id are the loaded values. An extra-params
//! blob whose entry count is zero is one zero byte, and the flexi, light and
//! sculpt fields stay at the unset defaults. Sit-target state is written when
//! it is not the state the offset and rotation already give. Animation
//! sequence numbers are clocks and are not written. Linkset JSON names
//! `Password` before `Value`.
//!
//! [`to_xml2`] and [`to_xml2_in_region`] write the stored owners and the stored
//! creator data, as does [`to_original_xml`]. [`to_xml2_with`] and
//! [`to_xml2_in_region_with`] write the two XML2 forms under the options
//! `save oar` sets — `--publish` and `-home` — which
//! `SceneObjectSerializer.SOPToXml2` and `WriteTaskInventory` read from the same
//! dictionary `ArchiveWriteRequest` hands them. `--publish` writes the zero id
//! for a part's group, owner, last owner and rezzer and for a task item's group,
//! last owner and owner; `-home` writes a `CreatorData` for a part or item whose
//! own is empty, built from the option and the creator's name. Neither option
//! reaches anything else in the document. The pin asks whether the
//! `wipe-owners` key is *present* and never what it holds, so
//! [`ObjectXmlOptions::wipe_owners`] keeps both halves of that answer and every
//! form that puts the key in the dictionary — `--publish`, `--publish+` and
//! `--publish-` — writes the zero ids.
//!
//! The original format has no option-aware form. `ToOriginalXmlFormat` takes
//! no options dictionary at any of its five declarations — 164, 175, 193, 198
//! and the private implementation at 223 — so nothing on the pin's side reads
//! the two options in that shape, and `ArchiveWriteRequest.Save` writes an
//! `objects/` member as XML2 at 624.

#[path = "xml_float.rs"]
mod xml_float;

use ferroan_diag::{EXTRA_BYTES, Kind};
use ferroan_llsd::{Llsd, Map, to_xml_spaced, to_xml_string};
use ferroan_types::{MAX_EXTRA_BYTES, WireError};
use uuid::Uuid;

use crate::objects::{InventoryItem, ObjectGroup, ObjectPart, ObjectShape};
use crate::payloads::{
    DynAttrs, Keyframe, KeyframeMotion, LinksetData, MediaFace, ObjectAnimation, PhysicsInertia,
    RenderMaterials, Vehicle,
};
pub(crate) use xml_float::format_f32;
use xml_float::format_f64;

#[path = "xml_read.rs"]
mod xml_read;
pub use xml_read::{blank_item, blank_part};

#[path = "coalesced.rs"]
mod coalesced;
pub use coalesced::{
    CoalescedRead, first_stored_group, from_coalesced_xml, from_coalesced_xml_data, read_coalesced,
    to_coalesced_xml,
};

pub(crate) use coalesced::check_prim_count;
pub(crate) use xml_read::{bounded, read_original, sanitize_xml, unix_now};
pub use xml_read::{from_original_xml, from_xml2};

/// `ExternalRepresentation.SanitizeXml`, shared with an OAR object-asset rewrite.
pub(crate) fn sanitize_object_xml(xml: &str) -> String {
    xml_read::sanitize_xml(xml)
}

/// The creator name `SOPToXml2` asks the user management module for when it has
/// to build a `CreatorData` (`IUserManagement.GetUserName`).
///
/// The writer asks only for a part or item whose own `CreatorData` is empty,
/// and only when [`ObjectXmlOptions::home`] is set. A miss is [`None`], which
/// the pin answers `UnknownUMM2 <uuid>`; that text is built here so one place
/// holds it.
pub trait CreatorNames {
    /// The user the module holds for `id`, as `FirstName LastName`.
    fn user_name(&self, id: Uuid) -> Option<String>;
}

/// The two `save oar` options `SceneObjectSerializer` reads from the dictionary
/// `ArchiveWriteRequest` hands `SerializeGroupToXml2`.
///
/// [`ObjectXmlOptions::default`] is the empty dictionary, which is what
/// [`to_xml2`], [`to_xml2_in_region`] and [`to_original_xml`] write under.
#[derive(Clone, Debug, Default)]
pub struct ObjectXmlOptions {
    /// `options["wipe-owners"]`, which `save oar --publish` sets
    /// (`ArchiverModule.cs` 286). The zero id goes out for the owners the pin
    /// zeroes, so a later load gives every parcel and object to the estate
    /// owner.
    ///
    /// `None` is an absent key and `Some(_)` a present one, and **only the
    /// presence is read**. Every one of the pin's eleven reads of the key is an
    /// `options.ContainsKey("wipe-owners")` test: seven write `UUID.Zero` for a
    /// part's or an item's group, owner and last owner and, for the part, its
    /// rezzer (`SceneObjectSerializer.cs` 1718, 1721, 1724, 1727, 1920, 1928 and
    /// 1934), one negates `item.OwnerChanged` at 1944, and three belong to
    /// `LandDataSerializer.cs` (200, 203 and 225), which is P5.66's member and
    /// not written here. The value the handler stores, `v != null` at
    /// `ArchiverModule.cs` 286, is read nowhere: those three files are the only
    /// ones in the pin's `Source/` tree that name the key at all, and the one
    /// `["wipe-owners"]` subscript between them is the write. So
    /// `save oar --publish-` — which NDesk leaves as the key present with
    /// `false`, the grammar case `publish-minus` in `fixtures/oar-save/save.json`
    /// recording it from the pin's own parse and `all-minus` having recorded the
    /// same shape first for the identically-registered `all` — still zeroes every
    /// id, and [`ObjectXmlOptions::wipes_owners`] is the field's only reader.
    ///
    /// The archive's own two flags are the opposite case and stay plain `bool`s
    /// in [`crate::oar::save_console::SaveOarOptions`]: `ArchiveWriteRequest.cs`
    /// 136 and 140 read them as `options.ContainsKey("all") && (bool)options["all"]`,
    /// presence *and* value, which a `bool` already carries.
    pub wipe_owners: Option<bool>,
    /// `options["home"]`, which `save oar -home` sets (`ArchiverModule.cs` 283).
    /// A part or item whose `CreatorData` is empty gains one built from this and
    /// the creator's name. `None` is an absent key.
    ///
    /// The pin's dictionary can also hold a null value here, which
    /// `save oar --home-` leaves; [`crate::oar::save_console::SaveOarOptions::home`]
    /// reports that as `None` too, so a save written through that form leaves
    /// the element out where the pin writes `;<name>`. The divergence is
    /// recorded as [D200](../../../docs/DECISIONS.md), which keeps the parser
    /// row's two-state mapping until a row gives the field a third state;
    /// [docs/found/Q677.md](../../../docs/found/Q677.md) records how it was
    /// found and why reversing it here is not this row's.
    pub home: Option<String>,
}

/// `UserManagementModule.GetUserName`'s answer for an id it holds no user for.
fn unknown_creator_name(id: Uuid) -> String {
    format!("UnknownUMM2 {id}")
}

impl ObjectXmlOptions {
    /// The empty dictionary. `ObjectXmlOptions::default` is the same value and is
    /// not a `const fn`, which [`PLAIN`] needs.
    const fn empty() -> Self {
        Self {
            wipe_owners: None,
            home: None,
        }
    }

    /// `options.ContainsKey("wipe-owners")`, the test every one of the pin's
    /// eleven reads makes. The stored value is not part of the answer, so this
    /// — and not the field — is what a writer asks.
    pub fn wipes_owners(&self) -> bool {
        self.wipe_owners.is_some()
    }
}

/// `ExternalRepresentationUtils.CalcCreatorData`, the `home_url;name` form.
fn calc_creator_data(home: &str, name: &str) -> String {
    format!("{home};{name}")
}

/// What one write reads the two options and the names through.
struct Write<'a> {
    options: &'a ObjectXmlOptions,
    names: &'a dyn CreatorNames,
}

/// No creator names. Only [`ObjectXmlOptions::default`] reaches it, which never
/// asks: with `home` absent the writer has nothing to build.
struct NoCreatorNames;

impl CreatorNames for NoCreatorNames {
    fn user_name(&self, _id: Uuid) -> Option<String> {
        None
    }
}

/// The empty dictionary and no names, which is what the three plain writers run
/// under.
const PLAIN: Write<'static> = Write {
    options: &ObjectXmlOptions::empty(),
    names: &NoCreatorNames,
};

/// XML2 of a group in no scene: `RegionHandle` is 0. No script state.
pub fn to_xml2(group: &ObjectGroup) -> String {
    write_group(group, false, 0, &PLAIN)
}

/// XML2 the form a crossing sends: each part carries the `RegionHandle` of
/// the scene it is in (`SceneObjectPart.RegionHandle`, set as the group is
/// attached). No script state.
pub fn to_xml2_in_region(group: &ObjectGroup, region_handle: u64) -> String {
    write_group(group, false, region_handle, &PLAIN)
}

/// Original XML: the form inventory stores. A loaded group has no script state,
/// so none is written.
pub fn to_original_xml(group: &ObjectGroup) -> String {
    write_group(group, true, 0, &PLAIN)
}

/// [`to_xml2`] under `options`, with `names` answering the creator lookups the
/// `home` option needs. This is the form `ArchiveWriteRequest.Save` writes an
/// `objects/` member with: `serializer.SerializeGroupToXml2(sceneObject,
/// m_options)` at `ArchiveWriteRequest.cs` 624.
pub fn to_xml2_with(
    group: &ObjectGroup,
    options: &ObjectXmlOptions,
    names: &dyn CreatorNames,
) -> String {
    write_group(group, false, 0, &Write { options, names })
}

/// [`to_xml2_in_region`] under `options`, with `names` as [`to_xml2_with`] takes
/// them.
pub fn to_xml2_in_region_with(
    group: &ObjectGroup,
    region_handle: u64,
    options: &ObjectXmlOptions,
    names: &dyn CreatorNames,
) -> String {
    write_group(group, false, region_handle, &Write { options, names })
}

/// The original-format xml of a group that stands in a region. The pin's
/// serializer writes each part's `RegionHandle` (SceneObjectSerializer.cs
/// 1672), and `AttachToScene` stamps it from the scene's `RegionInfo`
/// (SceneObjectGroup.cs 2381) — the copy branch's asset carries the handle
/// of the region the group stands in. [`to_original_xml`] is the no-scene
/// form: the zero handle, as the store-loaded parts and the crossing XML2
/// of a group out of any region carry.
pub fn to_original_xml_in_region(group: &ObjectGroup, region_handle: u64) -> String {
    write_group(group, true, region_handle, &PLAIN)
}

fn write_group(
    group: &ObjectGroup,
    original: bool,
    region_handle: u64,
    write: &Write<'_>,
) -> String {
    let mut out = Out::default();
    let Some(root) = group.parts.first() else {
        return String::new();
    };
    out.start("SceneObjectGroup");
    if original {
        out.start("RootPart");
        write_part(&mut out, root, root, region_handle, write);
        out.end("RootPart");
    } else {
        write_part(&mut out, root, root, region_handle, write);
    }
    out.start("OtherParts");
    for part in group.parts.iter().skip(1) {
        if part.uuid == root.uuid {
            continue;
        }
        if original {
            out.start("Part");
            write_part(&mut out, part, root, region_handle, write);
            out.end("Part");
        } else {
            write_part(&mut out, part, root, region_handle, write);
        }
    }
    out.end("OtherParts");
    if let Some(motion) = &root.keyframe {
        out.base64("KeyframeMotion", &keyframe_bytes(motion));
    }
    if let Some(text) = &group.rez_parameter {
        out.elem("StartStr", text);
    }
    out.end("SceneObjectGroup");
    out.s
}

fn write_part(
    out: &mut Out,
    part: &ObjectPart,
    root: &ObjectPart,
    region_handle: u64,
    write: &Write<'_>,
) {
    let is_root = part.uuid == root.uuid;
    out.start_part();
    out.bool("AllowedDrop", part.allowed_drop);
    let (creator, creator_data) = if let Some(raw) = &part.xml_creator_data {
        let (id, _) = part_creator(&part.creator_id);
        (id, Some(raw.clone()))
    } else {
        part_creator(&part.creator_id)
    };
    out.uuid("CreatorID", creator);
    write_creator_data(out, creator, creator_data.as_deref(), write);
    out.uuid("FolderID", part.uuid);
    let serial = part
        .inventory_serial
        .unwrap_or(if part.items.is_empty() { 0 } else { 1 });
    out.display("InventorySerial", serial);
    write_inventory(out, part, write);
    out.uuid("UUID", part.uuid);
    out.display("LocalId", part.local_id);
    out.elem("Name", &part.name);
    out.display("Material", part.material);
    out.bool("PassTouches", part.pass_touches);
    out.bool("PassCollisions", part.pass_collisions);
    out.display("RegionHandle", region_handle);
    out.display("ScriptAccessPin", part.script_access_pin);
    out.vec3(
        "GroupPosition",
        if part.parent_id == 0 {
            part.group_position
        } else {
            root.group_position
        },
    );
    out.vec3("OffsetPosition", part.offset);
    out.quat("RotationOffset", part.rotation);
    out.vec3("Velocity", part.velocity);
    out.vec3("AngularVelocity", part.angular_velocity);
    out.vec3("Acceleration", part.acceleration);
    out.elem("Description", &part.description);
    write_color(out, part.color);
    out.elem("Text", &part.text);
    out.elem("SitName", &part.sit_name);
    out.elem("TouchName", &part.touch_name);
    out.display("LinkNum", part.link_num);
    out.display("ClickAction", part.click_action);
    write_shape(out, &part.shape);
    out.vec3("Scale", part.shape.scale);
    out.quat("SitTargetOrientation", part.sit_target_rotation);
    out.vec3("SitTargetPosition", part.sit_target_position);
    out.vec3("SitTargetPositionLL", part.sit_target_position);
    out.quat("SitTargetOrientationLL", part.sit_target_rotation);
    if part.stand_offset.iter().any(|value| *value != 0.0) {
        out.vec3("StandTarget", part.stand_offset);
    }
    out.display("ParentID", part.parent_id);
    out.display("CreationDate", part.creation_date);
    out.elem("Category", "0");
    out.display("SalePrice", part.sale_price);
    out.display("ObjectSaleType", part.sale_type);
    out.elem("OwnershipCost", "0");
    // `SceneObjectSerializer.cs` 1718–1727: `--publish` writes the zero id for
    // each of the four, and `WriteUUID` keeps its `<UUID>` child either way.
    out.uuid("GroupID", wipe_owner(write.options, part.group_id));
    out.uuid("OwnerID", wipe_owner(write.options, part.owner_id));
    out.uuid("LastOwnerID", wipe_owner(write.options, part.last_owner_id));
    out.uuid("RezzerID", wipe_owner(write.options, part.rezzer_id));
    out.display("BaseMask", part.base_mask);
    out.display("OwnerMask", part.owner_mask);
    out.display("GroupMask", part.group_mask);
    out.display("EveryoneMask", part.everyone_mask);
    out.display("NextOwnerMask", part.next_owner_mask);
    out.elem("Flags", &prim_flags(part.flags));
    out.uuid("CollisionSound", part.collision_sound);
    out.float("CollisionSoundVolume", part.collision_sound_volume);
    if !part.media_url.is_empty() {
        out.elem("MediaUrl", &part.media_url);
    }
    out.vec3("AttachedPos", part.attached_pos);
    if let Some(attrs) = part
        .dyn_attrs
        .as_ref()
        .filter(|attrs| !attrs.namespaces.is_empty())
    {
        out.start("DynAttrs");
        out.raw(&dyn_xml(attrs));
        out.end("DynAttrs");
    }
    out.base64("TextureAnimation", &part.texture_animation);
    out.base64("ParticleSystem", &part.particles);
    for (index, price) in part.pay_price.iter().enumerate() {
        out.display(&format!("PayPrice{index}"), *price);
    }
    out.float("Buoyancy", 0.0);
    out.vec3("Force", [0.0; 3]);
    out.vec3("Torque", [0.0; 3]);
    out.bool("VolumeDetectActive", part.volume_detect);
    if let Some(vehicle) = &part.vehicle {
        write_vehicle(out, vehicle);
    }
    if let Some(inertia) = &part.phys_inertia {
        write_inertia(out, inertia);
    }
    if is_root && part.rotation_axis_locks != 0 {
        out.display("RotationAxisLocks", part.rotation_axis_locks);
    }
    out.display("PhysicsShapeType", part.physics_shape_type);
    if part.density != 1000.0 {
        out.float("Density", part.density);
    }
    if part.friction != 0.6 {
        out.float("Friction", part.friction);
    }
    if part.restitution != 0.5 {
        out.float("Bounce", part.restitution);
    }
    if part.gravity_modifier != 1.0 {
        out.float("GravityModifier", part.gravity_modifier);
    }
    out.vec3("CameraEyeOffset", part.camera_eye);
    out.vec3("CameraAtOffset", part.camera_at);
    out.uuid("SoundID", part.sound);
    out.elem("SoundGain", &format_f64(part.sound_gain));
    out.display("SoundFlags", part.sound_flags);
    out.elem("SoundRadius", &format_f64(part.sound_radius));
    // `SceneObjectSerializer.cs` 1817 writes `SoundQueueing.ToString().ToLower()`,
    // so the stored value goes out as it stands; before Q612 this emitted a
    // fixed `false` and the reader dropped the element, which lost the flag an
    // archive carried.
    out.bool("SoundQueueing", part.sound_queueing);
    if let Some(anims) = &part.animations {
        let bytes = animation_bytes(anims);
        if !bytes.is_empty() {
            out.elem("SOPAnims", &base64(&bytes));
        }
    }
    if part.sit_active_range.abs() > 1e-5 {
        out.float("SitActRange", part.sit_active_range);
    }
    if let Some(text) = part.linkset.as_ref().and_then(linkset_json) {
        out.elem("LinksetData", &text);
    }
    out.bool("AllowUnsit", part.allow_unsit);
    out.bool("ScriptedSitOnly", part.scripted_sit_only);
    let derived = sit_derived(part.sit_target_position, part.sit_target_rotation);
    if part.sit_target_active != derived {
        out.bool("SitTargetActive", part.sit_target_active);
    }
    out.end("SceneObjectPart");
}

fn write_color(out: &mut Out, color: u32) {
    out.start("Color");
    out.display("R", (color >> 16) & 0xff);
    out.display("G", (color >> 8) & 0xff);
    out.display("B", color & 0xff);
    out.display("A", (color >> 24) & 0xff);
    out.end("Color");
}

/// `--publish`'s zero id, or the stored one. `SceneObjectSerializer.cs` reads
/// `options.ContainsKey("wipe-owners")` at each of the sites this replaces and
/// never the value beside it, so the question asked here is the key's presence
/// and not what `save oar --publish-` left in it.
fn wipe_owner(options: &ObjectXmlOptions, id: Uuid) -> Uuid {
    if options.wipes_owners() {
        Uuid::nil()
    } else {
        id
    }
}

/// `SOPToXml2` 1652–1658 and `WriteTaskInventory` 1907–1914: the part's or the
/// item's own `CreatorData` when it has one, and otherwise one built from the
/// `home` option and the creator's name when that option is set. With neither,
/// the element is not written at all.
fn write_creator_data(out: &mut Out, creator: Uuid, stored: Option<&str>, write: &Write<'_>) {
    if let Some(data) = stored.filter(|text| !text.is_empty()) {
        out.elem("CreatorData", data);
        return;
    }
    let Some(home) = write.options.home.as_deref() else {
        return;
    };
    let name = write
        .names
        .user_name(creator)
        .unwrap_or_else(|| unknown_creator_name(creator));
    out.elem("CreatorData", &calc_creator_data(home, &name));
}

fn write_inventory(out: &mut Out, part: &ObjectPart, write: &Write<'_>) {
    if part.items.is_empty() {
        return;
    }
    out.start("TaskInventory");
    for item in &part.items {
        write_item(out, item, write);
    }
    out.end("TaskInventory");
}

fn write_item(out: &mut Out, item: &InventoryItem, write: &Write<'_>) {
    out.start("TaskInventoryItem");
    out.uuid("AssetID", item.asset_id);
    out.display("BasePermissions", item.base_permissions);
    out.display("CreationDate", item.creation_date);
    let (creator, creator_data) = if let Some(raw) = &item.xml_creator_data {
        let (id, _) = item_creator(&item.creator_id);
        (id, Some(raw.clone()))
    } else {
        item_creator(&item.creator_id)
    };
    out.uuid("CreatorID", creator);
    write_creator_data(out, creator, creator_data.as_deref(), write);
    out.elem("Description", &item.description);
    out.display("EveryonePermissions", item.everyone_permissions);
    out.display("Flags", item.flags);
    // `SceneObjectSerializer.cs` 1920, 1928 and 1934. `OwnerChanged` at 1944 is
    // `!wipe-owners && item.OwnerChanged`; this model keeps no `OwnerChanged`,
    // so the writer answers false and the published form is the pin's. The
    // divergence is recorded as [D207](../../../docs/DECISIONS.md), which keeps
    // the constant until the model row gives `InventoryItem` the field.
    out.uuid("GroupID", wipe_owner(write.options, item.group_id));
    out.display("GroupPermissions", item.group_permissions);
    out.display("InvType", item.inv_type);
    out.uuid("ItemID", item.item_id);
    out.uuid("OldItemID", Uuid::nil());
    out.uuid("LastOwnerID", wipe_owner(write.options, item.last_owner_id));
    out.elem("Name", &item.name);
    out.display("NextPermissions", item.next_permissions);
    out.uuid("OwnerID", wipe_owner(write.options, item.owner_id));
    out.display("CurrentPermissions", item.current_permissions);
    out.uuid("ParentID", item.parent_id);
    out.uuid("ParentPartID", item.parent_part_id);
    out.uuid("PermsGranter", Uuid::nil());
    out.elem("PermsMask", "0");
    out.display("Type", item.asset_type);
    out.bool("OwnerChanged", false);
    if !item.experience_id.is_nil() {
        out.uuid("ExperienceID", item.experience_id);
    }
    out.end("TaskInventoryItem");
}

fn write_shape(out: &mut Out, shape: &ObjectShape) {
    let extras = decode_extras(&shape.extra_params);
    out.start("Shape");
    out.display("ProfileCurve", shape.profile_curve);
    out.base64("TextureEntry", &shape.texture);
    out.base64("ExtraParams", &extras.bytes);
    out.display("PathBegin", shape.path_begin);
    out.display("PathCurve", shape.path_curve);
    out.display("PathEnd", shape.path_end);
    out.display("PathRadiusOffset", shape.path_radius_offset);
    out.display("PathRevolutions", shape.path_revolutions);
    out.display("PathScaleX", shape.path_scale_x);
    out.display("PathScaleY", shape.path_scale_y);
    out.display("PathShearX", shape.path_shear_x);
    out.display("PathShearY", shape.path_shear_y);
    out.display("PathSkew", shape.path_skew);
    out.display("PathTaperX", shape.path_taper_x);
    out.display("PathTaperY", shape.path_taper_y);
    out.display("PathTwist", shape.path_twist);
    out.display("PathTwistBegin", shape.path_twist_begin);
    out.display("PCode", shape.pcode);
    out.display("ProfileBegin", shape.profile_begin);
    out.display("ProfileEnd", shape.profile_end);
    out.display("ProfileHollow", shape.profile_hollow);
    out.display("State", shape.state);
    out.display("LastAttachPoint", shape.last_attach_point);
    out.elem("ProfileShape", profile_shape(shape.profile_curve));
    out.elem("HollowShape", hollow_shape(shape.profile_curve));
    out.uuid("SculptTexture", extras.sculpt_texture);
    out.display("SculptType", extras.sculpt_type);
    out.display("FlexiSoftness", extras.softness);
    out.float("FlexiTension", extras.tension);
    out.float("FlexiDrag", extras.drag);
    out.float("FlexiGravity", extras.gravity);
    out.float("FlexiWind", extras.wind);
    out.float("FlexiForceX", extras.force[0]);
    out.float("FlexiForceY", extras.force[1]);
    out.float("FlexiForceZ", extras.force[2]);
    out.float("LightColorR", extras.light[0]);
    out.float("LightColorG", extras.light[1]);
    out.float("LightColorB", extras.light[2]);
    out.float("LightColorA", extras.light_a);
    out.float("LightRadius", extras.radius);
    out.float("LightCutoff", extras.cutoff);
    out.float("LightFalloff", extras.falloff);
    out.float("LightIntensity", extras.intensity);
    out.bool("FlexiEntry", extras.flexi);
    out.bool("LightEntry", extras.light_on);
    out.bool("SculptEntry", extras.sculpt);
    if let Some(faces) = shape
        .media_entries
        .as_deref()
        .filter(|faces| !faces.is_empty())
    {
        out.elem("Media", &media_xml(faces));
    }
    if let Some(materials) = &shape.materials {
        out.base64("MatOvrd", &materials_bin(materials));
    }
    out.end("Shape");
}

fn write_vehicle(out: &mut Out, vehicle: &Vehicle) {
    out.start("Vehicle");
    out.display("TYPE", vehicle.kind);
    out.display("FLAGS", vehicle.flags);
    out.vec3("LMDIR", vehicle.linear_motor_direction);
    out.vec3("LMFTIME", vehicle.linear_friction_timescale);
    out.float("LMDTIME", vehicle.linear_motor_decay_timescale);
    out.float("LMTIME", vehicle.linear_motor_timescale);
    out.vec3("LMOFF", vehicle.linear_motor_offset);
    if let Some(value) = vehicle.linear_motor_timescale_axes {
        out.vec3("LMTIMEV", value);
    }
    if let Some(value) = vehicle.linear_motor_decay_timescale_axes {
        out.vec3("LMDTIMEV", value);
    }
    out.vec3("AMDIR", vehicle.angular_motor_direction);
    out.float("AMTIME", vehicle.angular_motor_timescale);
    out.float("AMDTIME", vehicle.angular_motor_decay_timescale);
    out.vec3("AMFTIME", vehicle.angular_friction_timescale);
    if let Some(value) = vehicle.angular_motor_timescale_axes {
        out.vec3("AMTIMEV", value);
    }
    if let Some(value) = vehicle.angular_motor_decay_timescale_axes {
        out.vec3("AMDTIMEV", value);
    }
    out.float("ADEFF", vehicle.angular_deflection_efficiency);
    out.float("ADTIME", vehicle.angular_deflection_timescale);
    out.float("LDEFF", vehicle.linear_deflection_efficiency);
    out.float("LDTIME", vehicle.linear_deflection_timescale);
    out.float("BEFF", vehicle.banking_efficiency);
    out.float("BMIX", vehicle.banking_mix);
    out.float("BTIME", vehicle.banking_timescale);
    out.float("HHEI", vehicle.hover_height);
    out.float("HEFF", vehicle.hover_efficiency);
    out.float("HTIME", vehicle.hover_timescale);
    out.float("VBUO", vehicle.buoyancy);
    out.float("VAEFF", vehicle.vertical_attraction_efficiency);
    out.float("VATIME", vehicle.vertical_attraction_timescale);
    out.float("MLAZ", vehicle.mouselook_azimuth);
    out.float("MLALT", vehicle.mouselook_altitude);
    out.float("BAZ", vehicle.banking_azimuth);
    out.float("DMABOVE", vehicle.disable_motors_above);
    out.float("DMAFTER", vehicle.disable_motors_after);
    out.float("IBMOD", vehicle.inverted_banking_modifier);
    if let Some(value) = vehicle.linear_wind_efficiency {
        out.vec3("LWEFF", value);
    }
    if let Some(value) = vehicle.angular_wind_efficiency {
        out.vec3("AWEFF", value);
    }
    if let Some(value) = vehicle.linear_motor_run_age {
        out.float("LMRAGE", value);
    }
    if let Some(value) = vehicle.linear_motor_run_direction {
        out.vec3("LMRDIR", value);
    }
    if let Some(value) = vehicle.linear_motor_run_target {
        out.vec3("LMRTGT", value);
    }
    if let Some(value) = vehicle.angular_motor_run_age {
        out.float("AMRAGE", value);
    }
    if let Some(value) = vehicle.angular_motor_run_direction {
        out.vec3("AMRDIR", value);
    }
    if let Some(value) = vehicle.angular_motor_run_target {
        out.vec3("AMRTGT", value);
    }
    out.quat("REF_FRAME", vehicle.reference_frame);
    out.end("Vehicle");
}

fn write_inertia(out: &mut Out, inertia: &PhysicsInertia) {
    out.start("PhysicsInertia");
    out.float("MASS", inertia.mass);
    out.vec3("CM", inertia.center);
    out.vec3("INERTIA", inertia.inertia);
    out.quat("IROT", inertia.rotation);
    out.end("PhysicsInertia");
}

/// The `PhysInertia` column's cell text for one stored override:
/// `PhysicsInertiaData.ToXml2`, which `SQLiteSimulationData` writes to the
/// column (or `String.Empty` for a null override — a cleared override never
/// comes through here, the column writer spells that empty).
pub(crate) fn inertia_cell(inertia: &PhysicsInertia) -> String {
    let mut out = Out {
        s: String::new(),
        open: Vec::new(),
    };
    write_inertia(&mut out, inertia);
    out.s
}

fn dyn_xml(attrs: &DynAttrs) -> String {
    to_xml_string(&Llsd::Map(attrs.namespaces.clone()))
}

/// `PrimitiveBaseShape.MediaList.ToXml` (libopenmetaverse
/// `a3596616c1c8cf23d2cfb9c71e0b0b4dd36d7d6b` `PrimitiveBaseShape.cs`
/// 1593–1622 at Pin10): a null entry is written as `new OSD()`, and the array
/// goes through `SerializeLLSDXmlString` — the spaced form, which renders an
/// undef `<undef />`. The two entry points write every other value alike
/// ([docs/found/Q608.md](../../../docs/found/Q608.md) measured it), so the
/// form moves here only for the nulls a media write stores; a list the object
/// reader built, which carries no null, comes out byte-identical.
fn media_xml(faces: &[Option<MediaFace>]) -> String {
    let items = faces.iter().map(|face| match face {
        Some(face) => Llsd::Map(media_face_osd(face)),
        None => Llsd::Undef,
    });
    let mut text = String::from(r#"<OSMedia type="sl" version="0.1"><OSData>"#);
    // The writer emits UTF-8 text and its escaping never splits a character,
    // so the bytes are valid UTF-8 by construction.
    text.push_str(&String::from_utf8_lossy(&to_xml_spaced(&Llsd::Array(
        items.collect::<Vec<_>>(),
    ))));
    text.push_str("</OSData></OSMedia>");
    text
}

/// `MediaEntry.GetOSD` at libopenmetaverse `a3596616c1c8cf23d2cfb9c71e0b0b4dd36d7d6b`:
/// one face as the LLSD map the object writer and the `ObjectMedia` reply both
/// carry, in the order the pin's serializer writes it.
pub fn media_face_osd(face: &MediaFace) -> Map {
    let mut map = Map::new();
    map.insert(
        "alt_image_enable".to_owned(),
        Llsd::Boolean(face.alt_image_enable),
    );
    map.insert("auto_loop".to_owned(), Llsd::Boolean(face.auto_loop));
    map.insert("auto_play".to_owned(), Llsd::Boolean(face.auto_play));
    map.insert("auto_scale".to_owned(), Llsd::Boolean(face.auto_scale));
    map.insert("auto_zoom".to_owned(), Llsd::Boolean(face.auto_zoom));
    map.insert("controls".to_owned(), Llsd::Integer(face.controls));
    map.insert(
        "current_url".to_owned(),
        Llsd::String(face.current_url.clone().unwrap_or_default()),
    );
    map.insert(
        "first_click_interact".to_owned(),
        Llsd::Boolean(face.first_click_interact),
    );
    map.insert(
        "height_pixels".to_owned(),
        Llsd::Integer(face.height_pixels),
    );
    map.insert(
        "home_url".to_owned(),
        Llsd::String(face.home_url.clone().unwrap_or_default()),
    );
    map.insert(
        "perms_control".to_owned(),
        Llsd::Integer(face.perms_control),
    );
    map.insert(
        "perms_interact".to_owned(),
        Llsd::Integer(face.perms_interact),
    );
    let whitelist = face.whitelist.clone().unwrap_or_default();
    map.insert(
        "whitelist".to_owned(),
        Llsd::Array(whitelist.into_iter().map(Llsd::String).collect()),
    );
    map.insert(
        "whitelist_enable".to_owned(),
        Llsd::Boolean(face.whitelist_enable),
    );
    map.insert("width_pixels".to_owned(), Llsd::Integer(face.width_pixels));
    map
}

fn materials_bin(materials: &RenderMaterials) -> Vec<u8> {
    let Some(overrides) = &materials.overrides else {
        return vec![0];
    };
    let kept: Vec<_> = overrides
        .iter()
        .filter(|item| !item.data.is_empty())
        .collect();
    if kept.is_empty() {
        return vec![0];
    }
    let mut out = Vec::new();
    out.push(kept.len() as u8);
    for item in kept {
        let len = item.data.encode_utf16().count();
        out.push(item.te_index);
        out.push(len as u8);
        out.push((len >> 8) as u8);
        out.extend(item.data.as_bytes());
    }
    out
}

/// The render-material entries — the face and the material id — that the
/// `0x80` MaterialsEP block of `extra_params` carries, in stored order. Empty
/// when the part has none. This is `Primitive.RenderMaterials.entries`
/// (`GetBytes`/the `RenderMaterials(byte[], pos, size)` reader), which the
/// script render-material bindings read and write (Q505); the GLTF overrides
/// ride the `MatOvrd` column and [`RenderMaterials`], not this block.
pub(crate) fn material_entries(extra_params: &[u8]) -> Vec<(u8, Uuid)> {
    decode_extras(extra_params).materials
}

/// `PrimitiveBaseShape.SculptTexture` and `ProjectionTextureUUID`, the two
/// texture ids the extra-parameter blocks carry: the `0x30` SculptEP block's
/// texture and the projection block's. `UuidGatherer` reads both when it
/// gathers the assets a part reaches (`Scenes/UuidGatherer.cs` 399–403) and
/// reads the projection one again from a stored object's `ExtraParams`
/// element (1112). Decoding once serves both, and the sculpt type is not
/// returned because the gatherer does not read it.
pub(crate) fn shape_texture_ids(extra_params: &[u8]) -> (Uuid, Uuid) {
    let extras = decode_extras(extra_params);
    let projection = extras
        .projection
        .map_or(Uuid::nil(), |projection| projection.texture);
    (extras.sculpt_texture, projection)
}

/// Rewrites the `0x80` MaterialsEP block with `entries`, keeping every other
/// extra parameter, and re-encodes the block under the same `MAX_EXTRA_BYTES`
/// bound [`apply_extra_param`] runs. An empty `entries` clears the block, as
/// `RenderMaterials.GetBytes` answers `[0]` for none.
pub(crate) fn set_material_entries(
    extra_params: &[u8],
    entries: &[(u8, Uuid)],
) -> Result<Vec<u8>, WireError> {
    let mut extras = decode_extras(extra_params);
    extras.materials = entries.to_vec();
    let encoded = encode_extras(&extras);
    if encoded.len() > MAX_EXTRA_BYTES {
        return Err(extra_limit(encoded.len()));
    }
    Ok(encoded)
}

/// The `MatOvrd` column bytes for `materials`: `None` when the materials
/// object was never created (`RenderMaterialsOvrToRawBin` answers null), else
/// [`materials_bin`] — `[0]` for a materials object with no overrides, kept so
/// an outdated viewer cache updates, and the serialized list otherwise.
pub(crate) fn materials_mat_ovrd(materials: &Option<RenderMaterials>) -> Option<Vec<u8>> {
    materials.as_ref().map(materials_bin)
}

pub(crate) fn linkset_json(data: &LinksetData) -> Option<String> {
    let entries = data
        .entries
        .as_ref()
        .filter(|entries| !entries.is_empty())?;
    let mut out = String::from("{\"Data\":{");
    for (index, entry) in entries.iter().enumerate() {
        if index > 0 {
            out.push(',');
        }
        push_json_string(&entry.key, &mut out);
        out.push_str(":{\"Password\":");
        push_json_option(entry.password.as_deref(), &mut out);
        out.push_str(",\"Value\":");
        push_json_option(entry.value.as_deref(), &mut out);
        out.push('}');
    }
    out.push_str("},\"BytesFree\":");
    out.push_str(&data.bytes_free.to_string());
    out.push_str(",\"BytesUsed\":");
    out.push_str(&data.bytes_used.to_string());
    out.push('}');
    Some(out)
}

fn keyframe_bytes(motion: &KeyframeMotion) -> Vec<u8> {
    let mut out = Vec::new();
    out.extend(b"KFM1");
    out.extend(1u32.to_le_bytes());
    push_vec3(&mut out, motion.serialized_position);
    push_vec3(&mut out, motion.base_position);
    push_quat(&mut out, motion.base_rotation);
    push_keyframe(&mut out, &motion.current_frame);
    push_i32(&mut out, i32_len(motion.frames.len()));
    for frame in &motion.frames {
        push_keyframe(&mut out, frame);
    }
    match &motion.keyframes {
        None => push_i32(&mut out, -1),
        Some(frames) => {
            push_i32(&mut out, i32_len(frames.len()));
            for frame in frames {
                push_keyframe(&mut out, frame);
            }
        }
    }
    push_i32(&mut out, motion.mode);
    push_i32(&mut out, motion.data);
    out.push(u8::from(motion.running));
    push_i32(&mut out, motion.iterations);
    push_i32(&mut out, motion.skip_loops);
    out
}

fn push_keyframe(out: &mut Vec<u8>, frame: &Keyframe) {
    match frame.position {
        Some(value) => {
            out.push(1);
            push_vec3(out, value);
        }
        None => out.push(0),
    }
    match frame.rotation {
        Some(value) => {
            out.push(1);
            push_quat(out, value);
        }
        None => out.push(0),
    }
    push_quat(out, frame.start_rotation);
    push_i32(out, frame.time_ms);
    push_i32(out, frame.time_total);
    push_vec3(out, frame.angular_velocity);
    push_vec3(out, frame.start_position);
}

fn push_vec3(out: &mut Vec<u8>, value: [f32; 3]) {
    for component in value {
        out.extend(component.to_le_bytes());
    }
}

fn push_quat(out: &mut Vec<u8>, value: [f32; 4]) {
    for component in value {
        out.extend(component.to_le_bytes());
    }
}

fn push_i32(out: &mut Vec<u8>, value: i32) {
    out.extend(value.to_le_bytes());
}

fn i32_len(len: usize) -> i32 {
    i32::try_from(len).unwrap_or(i32::MAX)
}

/// The `sopanims` blob for one part's live animation list: `SerializeAnimations`
/// (`SceneObjectPart.cs` 6118-6150 at Pin10) in the store's own format — the
/// `{0}` byte for the emptied list, the u16 count, then each entry's id, the
/// name's length byte and its UTF-8 bytes capped at 63 (the pin's
/// `Util.StringToBytes(value, 64)` with `len = str.Length - 1` caps at the
/// same 63). `write_part` emits it for the object XML; the backup binds it
/// over the live list as the pin's backup binds `SerializeAnimations()`
/// (Q477, docs/found/Q477.md).
pub(crate) fn animation_bytes(anims: &[ObjectAnimation]) -> Vec<u8> {
    if anims.is_empty() {
        return vec![0];
    }
    let mut out = Vec::new();
    let count = u16::try_from(anims.len()).unwrap_or(u16::MAX);
    out.extend(count.to_le_bytes());
    for anim in anims.iter().take(usize::from(count)) {
        out.extend(anim.id.as_bytes());
        if anim.name.is_empty() {
            out.push(0);
            continue;
        }
        let bytes = utf8_limit(&anim.name, 63);
        let len = u8::try_from(bytes.len()).unwrap_or(u8::MAX);
        out.push(len);
        out.extend(&bytes[..usize::from(len)]);
    }
    out
}

fn utf8_limit(text: &str, max: usize) -> Vec<u8> {
    let mut out = Vec::new();
    for ch in text.chars() {
        let mut buf = [0u8; 4];
        let encoded = ch.encode_utf8(&mut buf);
        if out.len() + encoded.len() > max {
            break;
        }
        out.extend(encoded.as_bytes());
    }
    out
}

pub(crate) fn part_creator(identification: &str) -> (Uuid, Option<String>) {
    if identification.is_empty() {
        return (Uuid::nil(), None);
    }
    let mut parts = identification.split(';');
    let id = parts.next().map(crate::omv_uuid).unwrap_or(Uuid::nil());
    let Some(home) = parts.next() else {
        return (id, None);
    };
    let mut data = home.to_owned();
    if !data.ends_with('/') {
        data.push('/');
    }
    data.push(';');
    data.push_str(parts.next().unwrap_or("Unknown User"));
    (id, Some(data))
}

pub(crate) fn item_creator(identification: &str) -> (Uuid, Option<String>) {
    if identification.is_empty() {
        return (Uuid::nil(), None);
    }
    if !identification.contains(';') {
        return (crate::omv_uuid(identification), None);
    }
    let mut parts = identification.split(';');
    let id = parts.next().map(crate::omv_uuid).unwrap_or(Uuid::nil());
    let home = parts.next().unwrap_or("");
    let name = parts.next().unwrap_or("Unknown User");
    (id, Some(format!("{home};{name}")))
}

fn sit_derived(offset: [f32; 3], rotation: [f32; 4]) -> bool {
    offset.iter().any(|value| *value != 0.0)
        || rotation[0] != 0.0
        || rotation[1] != 0.0
        || rotation[2] != 0.0
}

const PRIM_FLAG_NAMES: &[(u32, &str)] = &[
    (0x0000_0001, "Physics"),
    (0x0000_0002, "CreateSelected"),
    (0x0000_0004, "ObjectModify"),
    (0x0000_0008, "ObjectCopy"),
    (0x0000_0010, "ObjectAnyOwner"),
    (0x0000_0020, "ObjectYouOwner"),
    (0x0000_0040, "Scripted"),
    (0x0000_0080, "Touch"),
    (0x0000_0100, "ObjectMove"),
    (0x0000_0200, "Money"),
    (0x0000_0400, "Phantom"),
    (0x0000_0800, "InventoryEmpty"),
    (0x0000_1000, "JointHinge"),
    (0x0000_2000, "JointP2P"),
    (0x0000_4000, "JointLP2P"),
    (0x0000_8000, "JointWheel"),
    (0x0001_0000, "AllowInventoryDrop"),
    (0x0002_0000, "ObjectTransfer"),
    (0x0004_0000, "ObjectGroupOwned"),
    (0x0008_0000, "ObjectYouOfficer"),
    (0x0010_0000, "CameraDecoupled"),
    (0x0020_0000, "AnimSource"),
    (0x0040_0000, "CameraSource"),
    (0x0080_0000, "CastShadows"),
    (0x0100_0000, "DieAtEdge"),
    (0x0200_0000, "ReturnAtEdge"),
    (0x0400_0000, "Sandbox"),
    (0x0800_0000, "Flying"),
    (0x1000_0000, "ObjectOwnerModify"),
    (0x2000_0000, "TemporaryOnRez"),
    (0x4000_0000, "Temporary"),
    (0x8000_0000, "ZlibCompressed"),
];

fn prim_flags(value: u32) -> String {
    flag_names(value, PRIM_FLAG_NAMES).replace(',', "")
}

fn flag_names(value: u32, names: &[(u32, &str)]) -> String {
    if value == 0 {
        return "None".to_owned();
    }
    let mut left = value;
    let mut chosen = Vec::new();
    for &(bit, name) in names.iter().rev() {
        if bit != 0 && left & bit == bit {
            left -= bit;
            chosen.insert(0, name);
        }
    }
    if left != 0 {
        return value.to_string();
    }
    chosen.join(", ")
}

fn profile_shape(curve: u8) -> &'static str {
    match curve & 0x0f {
        0 => "Circle",
        1 => "Square",
        2 => "IsometricTriangle",
        3 => "EquilateralTriangle",
        4 => "RightTriangle",
        5 => "HalfCircle",
        _ => "Square",
    }
}

fn hollow_shape(curve: u8) -> &'static str {
    match curve & 0xf0 {
        0 => "Same",
        16 => "Circle",
        32 => "Square",
        48 => "Triangle",
        _ => "Same",
    }
}

struct Extras {
    bytes: Vec<u8>,
    softness: i32,
    tension: f32,
    drag: f32,
    gravity: f32,
    wind: f32,
    force: [f32; 3],
    light: [f32; 3],
    light_a: f32,
    radius: f32,
    cutoff: f32,
    falloff: f32,
    intensity: f32,
    flexi: bool,
    light_on: bool,
    sculpt: bool,
    sculpt_texture: Uuid,
    sculpt_type: u8,
    projection: Option<Projection>,
    mesh_flags: Option<u32>,
    probe: Option<Probe>,
    materials: Vec<(u8, Uuid)>,
}

struct Projection {
    texture: Uuid,
    fov: f32,
    focus: f32,
    ambiance: f32,
}

struct Probe {
    ambiance: f32,
    clip: f32,
    flags: u8,
}

impl Extras {
    fn blank() -> Self {
        Self {
            bytes: Vec::new(),
            softness: 0,
            tension: 0.0,
            drag: 0.0,
            gravity: 0.0,
            wind: 0.0,
            force: [0.0; 3],
            light: [0.0; 3],
            light_a: 1.0,
            radius: 0.0,
            cutoff: 0.0,
            falloff: 0.0,
            intensity: 1.0,
            flexi: false,
            light_on: false,
            sculpt: false,
            sculpt_texture: Uuid::nil(),
            sculpt_type: 0,
            projection: None,
            mesh_flags: None,
            probe: None,
            materials: Vec::new(),
        }
    }
}

/// The same shape getter supplies the XML writer and the full LLUDP block.
pub(crate) fn shape_update_extras(data: &[u8]) -> (u8, Vec<u8>) {
    let extras = decode_extras(data);
    (extras.sculpt_type, extras.bytes)
}

pub(crate) fn shape_update_entries(data: &[u8]) -> (bool, bool) {
    let mut extras = Extras::blank();
    if data.first().is_some_and(|count| *count != 0) {
        parse_extras(&mut extras, data);
    }
    (extras.mesh_flags.is_some(), extras.probe.is_some())
}

/// Sculpt type when `SculptEntry` is set. A mesh written as type `0x60` is
/// still this entry. Absent means the geometric side count.
pub(crate) fn extra_sculpt(data: &[u8]) -> Option<u8> {
    let mut extras = Extras::blank();
    if data.first().is_some_and(|count| *count != 0) {
        parse_extras(&mut extras, data);
    }
    extras.sculpt.then_some(extras.sculpt_type)
}

/// `ReadInUpdateExtraParam`, then `ExtraParamsToBytes`. A short probe or
/// materials payload leaves the previous entry. A short mesh-flags payload
/// stores flags zero. Either blob past `extra.bytes` is refused.
pub(crate) fn apply_extra_param(
    existing: &[u8],
    kind: u16,
    in_use: bool,
    data: &[u8],
) -> Result<Vec<u8>, WireError> {
    if existing.len() > MAX_EXTRA_BYTES {
        return Err(extra_limit(existing.len()));
    }
    if data.len() > MAX_EXTRA_BYTES {
        return Err(extra_limit(data.len()));
    }
    let mut extras = Extras::blank();
    if existing.len() > 1 && existing.first().is_some_and(|count| *count != 0) {
        parse_extras(&mut extras, existing);
    }
    match kind {
        0x10 => {
            if in_use {
                read_flexi(&mut extras, data, 0);
            } else {
                extras.flexi = false;
            }
        }
        0x20 => {
            if in_use {
                read_light(&mut extras, data, 0);
            } else {
                extras.light_on = false;
            }
        }
        0x30 | 0x60 => {
            if in_use {
                read_sculpt(&mut extras, data, 0);
            } else {
                extras.sculpt = false;
            }
        }
        0x40 => {
            if in_use {
                read_projection(&mut extras, data, 0);
            } else {
                extras.projection = None;
            }
        }
        0x70 => {
            if in_use {
                extras.mesh_flags = Some(le_u32(data, 0).unwrap_or(0));
            } else {
                extras.mesh_flags = None;
            }
        }
        0x90 => {
            if in_use {
                read_probe(&mut extras, data, 0);
            } else {
                extras.probe = None;
            }
        }
        0x80 => {
            if in_use {
                if data.len() > 17 {
                    read_material_entries(&mut extras, data, 0, data.len() as i32);
                }
            } else {
                extras.materials.clear();
            }
        }
        _ => {}
    }
    let encoded = encode_extras(&extras);
    if encoded.len() > MAX_EXTRA_BYTES {
        return Err(extra_limit(encoded.len()));
    }
    Ok(encoded)
}

fn extra_limit(got: usize) -> WireError {
    ferroan_diag::refuse(
        EXTRA_BYTES,
        Kind::Hard,
        MAX_EXTRA_BYTES as u64,
        got as u64,
        "prim appearance",
    );
    WireError::Limit {
        limit: MAX_EXTRA_BYTES,
        got,
    }
}

fn decode_extras(data: &[u8]) -> Extras {
    let mut extras = Extras::blank();
    if data.len() > 1 && data[0] != 0 {
        parse_extras(&mut extras, data);
    }
    extras.bytes = encode_extras(&extras);
    extras
}

fn parse_extras(extras: &mut Extras, data: &[u8]) {
    let count = usize::from(data[0]);
    let mut index = 1usize;
    for _ in 0..count {
        let Some(kind) = data.get(index).copied() else {
            break;
        };
        match kind {
            0x10 => {
                if !advance(&mut index, 6) {
                    break;
                }
                read_flexi(extras, data, index);
                if !advance(&mut index, 16) {
                    break;
                }
            }
            0x20 => {
                if !advance(&mut index, 6) {
                    break;
                }
                read_light(extras, data, index);
                if !advance(&mut index, 16) {
                    break;
                }
            }
            0x30 | 0x60 => {
                if !advance(&mut index, 6) {
                    break;
                }
                read_sculpt(extras, data, index);
                if !advance(&mut index, 17) {
                    break;
                }
            }
            0x40 => {
                if !advance(&mut index, 6) {
                    break;
                }
                read_projection(extras, data, index);
                if !advance(&mut index, 28) {
                    break;
                }
            }
            0x70 => {
                if !advance(&mut index, 6) {
                    break;
                }
                extras.mesh_flags = Some(le_u32(data, index).unwrap_or(0));
                if !advance(&mut index, 4) {
                    break;
                }
            }
            0x90 => {
                if !advance(&mut index, 6) {
                    break;
                }
                read_probe(extras, data, index);
                if !advance(&mut index, 9) {
                    break;
                }
            }
            0x80 => {
                if !advance(&mut index, 2) {
                    break;
                }
                let Some(size) = le_i32(data, index) else {
                    break;
                };
                if !advance(&mut index, 4) {
                    break;
                }
                if size > 17 {
                    read_material_entries(extras, data, index, size);
                }
                if size < 0 || !advance(&mut index, size as usize + 4) {
                    break;
                }
            }
            _ => break,
        }
    }
}

fn advance(index: &mut usize, count: usize) -> bool {
    match index.checked_add(count) {
        Some(next) => {
            *index = next;
            true
        }
        None => false,
    }
}

fn read_flexi(extras: &mut Extras, data: &[u8], pos: usize) {
    if data.len().saturating_sub(pos) < 16 {
        extras.flexi = false;
        extras.softness = 0;
        extras.tension = 0.0;
        extras.drag = 0.0;
        extras.gravity = 0.0;
        extras.wind = 0.0;
        extras.force = [0.0; 3];
        return;
    }
    let first = data[pos];
    let second = data[pos + 1];
    extras.flexi = true;
    extras.softness = i32::from((first & 0x80) >> 6) | i32::from((second & 0x80) >> 7);
    extras.tension = f32::from(first & 0x7f) / 10.0;
    extras.drag = f32::from(second & 0x7f) / 10.0;
    extras.gravity = f32::from(data[pos + 2]) / 10.0 - 10.0;
    extras.wind = f32::from(data[pos + 3]) / 10.0;
    extras.force = [
        le_f32(data, pos + 4),
        le_f32(data, pos + 8),
        le_f32(data, pos + 12),
    ];
}

fn read_light(extras: &mut Extras, data: &[u8], pos: usize) {
    extras.light_a = 1.0;
    if data.len().saturating_sub(pos) < 16 {
        extras.light_on = false;
        extras.light = [0.0; 3];
        extras.radius = 0.0;
        extras.cutoff = 0.0;
        extras.falloff = 0.0;
        extras.intensity = 0.0;
        return;
    }
    let quanta = 1.0 / 255.0;
    extras.light_on = true;
    extras.light = [
        f32::from(data[pos]) * quanta,
        f32::from(data[pos + 1]) * quanta,
        f32::from(data[pos + 2]) * quanta,
    ];
    extras.intensity = f32::from(data[pos + 3]) * quanta;
    extras.radius = le_f32(data, pos + 4);
    extras.cutoff = le_f32(data, pos + 8);
    extras.falloff = le_f32(data, pos + 12);
}

fn read_sculpt(extras: &mut Extras, data: &[u8], pos: usize) {
    if data.len().saturating_sub(pos) < 17 {
        extras.sculpt = false;
        extras.sculpt_texture = Uuid::nil();
        extras.sculpt_type = 0;
        return;
    }
    extras.sculpt = true;
    extras.sculpt_texture = uuid_at(data, pos);
    extras.sculpt_type = data[pos + 16];
}

fn read_projection(extras: &mut Extras, data: &[u8], pos: usize) {
    if data.len().saturating_sub(pos) < 28 {
        extras.projection = None;
        return;
    }
    extras.projection = Some(Projection {
        texture: uuid_at(data, pos),
        fov: le_f32(data, pos + 16),
        focus: le_f32(data, pos + 20),
        ambiance: le_f32(data, pos + 24),
    });
}

fn read_probe(extras: &mut Extras, data: &[u8], pos: usize) {
    if data.len().saturating_sub(pos) < 9 {
        return;
    }
    extras.probe = Some(Probe {
        ambiance: le_f32(data, pos).clamp(0.0, 100.0),
        clip: le_f32(data, pos + 4).clamp(0.0, 1024.0),
        flags: data[pos + 8],
    });
}

fn read_material_entries(extras: &mut Extras, data: &[u8], pos: usize, size: i32) {
    let Some(count) = data.get(pos).copied() else {
        return;
    };
    let count = usize::from(count);
    let need = 1usize.saturating_add(17usize.saturating_mul(count));
    if (size as usize) < need || data.len().saturating_sub(pos) < need {
        return;
    }
    let mut entries = Vec::with_capacity(count);
    let mut cursor = pos + 1;
    for _ in 0..count {
        let te_index = data[cursor];
        cursor += 1;
        entries.push((te_index, uuid_at(data, cursor)));
        cursor += 16;
    }
    extras.materials = entries;
}

fn encode_extras(extras: &Extras) -> Vec<u8> {
    let mut body = Vec::new();
    let mut count = 0u8;
    if extras.flexi {
        count += 1;
        push_entry(&mut body, 0x10, &flexi_bytes(extras));
    }
    if extras.light_on {
        count += 1;
        push_entry(&mut body, 0x20, &light_bytes(extras));
    }
    if extras.sculpt {
        count += 1;
        push_entry(&mut body, 0x30, &sculpt_bytes(extras));
    }
    if let Some(projection) = &extras.projection {
        count += 1;
        push_entry(&mut body, 0x40, &projection_bytes(projection));
    }
    if let Some(flags) = extras.mesh_flags {
        count += 1;
        push_entry(&mut body, 0x70, &flags.to_le_bytes());
    }
    if let Some(probe) = &extras.probe {
        count += 1;
        push_entry(&mut body, 0x90, &probe_bytes(probe));
    }
    if !extras.materials.is_empty() {
        count += 1;
        push_entry(&mut body, 0x80, &extra_materials(extras));
    }
    if count == 0 {
        return vec![0];
    }
    let mut out = Vec::with_capacity(1 + body.len());
    out.push(count);
    out.extend(body);
    out
}

fn push_entry(out: &mut Vec<u8>, kind: u8, data: &[u8]) {
    out.push(kind);
    out.push(0);
    let len = u32::try_from(data.len()).unwrap_or(u32::MAX);
    out.extend(len.to_le_bytes());
    out.extend(data);
}

fn flexi_bytes(extras: &Extras) -> [u8; 16] {
    let mut data = [0u8; 16];
    let tension = (extras.tension * 10.01) as u8;
    let drag = (extras.drag * 10.01) as u8;
    data[0] = (((extras.softness & 2) as u8) << 6) | (tension & 0x7f);
    data[1] = (((extras.softness & 1) as u8) << 7) | (drag & 0x7f);
    data[2] = ((extras.gravity + 10.0) * 10.01) as u8;
    data[3] = (extras.wind * 10.01) as u8;
    data[4..8].copy_from_slice(&extras.force[0].to_le_bytes());
    data[8..12].copy_from_slice(&extras.force[1].to_le_bytes());
    data[12..16].copy_from_slice(&extras.force[2].to_le_bytes());
    data
}

fn light_bytes(extras: &Extras) -> [u8; 16] {
    let mut data = [0u8; 16];
    data[0] = unit_byte(extras.light[0]);
    data[1] = unit_byte(extras.light[1]);
    data[2] = unit_byte(extras.light[2]);
    data[3] = unit_byte(extras.intensity);
    data[4..8].copy_from_slice(&extras.radius.to_le_bytes());
    data[8..12].copy_from_slice(&extras.cutoff.to_le_bytes());
    data[12..16].copy_from_slice(&extras.falloff.to_le_bytes());
    data
}

fn sculpt_bytes(extras: &Extras) -> [u8; 17] {
    let mut data = [0u8; 17];
    data[..16].copy_from_slice(extras.sculpt_texture.as_bytes());
    data[16] = extras.sculpt_type;
    data
}

fn projection_bytes(projection: &Projection) -> [u8; 28] {
    let mut data = [0u8; 28];
    data[..16].copy_from_slice(projection.texture.as_bytes());
    data[16..20].copy_from_slice(&projection.fov.to_le_bytes());
    data[20..24].copy_from_slice(&projection.focus.to_le_bytes());
    data[24..28].copy_from_slice(&projection.ambiance.to_le_bytes());
    data
}

fn probe_bytes(probe: &Probe) -> [u8; 9] {
    let mut data = [0u8; 9];
    data[..4].copy_from_slice(&probe.ambiance.to_le_bytes());
    data[4..8].copy_from_slice(&probe.clip.to_le_bytes());
    data[8] = probe.flags;
    data
}

fn extra_materials(extras: &Extras) -> Vec<u8> {
    let mut data = Vec::with_capacity(1 + 17 * extras.materials.len());
    data.push(extras.materials.len() as u8);
    for (te_index, id) in &extras.materials {
        data.push(*te_index);
        data.extend(id.as_bytes());
    }
    data
}

fn unit_byte(value: f32) -> u8 {
    if value <= 0.0 {
        0
    } else if value >= 1.0 {
        255
    } else {
        (255.0 * value) as u8
    }
}

fn le_f32(data: &[u8], index: usize) -> f32 {
    le_u32(data, index).map(f32::from_bits).unwrap_or(0.0)
}

fn le_u32(data: &[u8], index: usize) -> Option<u32> {
    let bytes = data.get(index..index + 4)?;
    let bytes = <[u8; 4]>::try_from(bytes).ok()?;
    Some(u32::from_le_bytes(bytes))
}

fn le_i32(data: &[u8], index: usize) -> Option<i32> {
    le_u32(data, index).map(|bits| i32::from_le_bytes(bits.to_le_bytes()))
}

fn uuid_at(data: &[u8], index: usize) -> Uuid {
    let Some(bytes) = data.get(index..index + 16) else {
        return Uuid::nil();
    };
    let Ok(bytes) = <[u8; 16]>::try_from(bytes) else {
        return Uuid::nil();
    };
    Uuid::from_bytes(bytes)
}

fn push_json_option(value: Option<&str>, out: &mut String) {
    match value {
        None => out.push_str("null"),
        Some(text) => push_json_string(text, out),
    }
}

pub(crate) fn push_json_string(text: &str, out: &mut String) {
    out.push('"');
    for ch in text.chars() {
        match ch {
            '\\' => out.push_str("\\\\"),
            '\u{0008}' => out.push_str("\\b"),
            '\u{000c}' => out.push_str("\\f"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            other
                if (other as u32) < 0x20
                    || matches!(other, '"' | '\'' | '+' | '`' | '<' | '>' | '&')
                    || (other as u32) >= 0x7f =>
            {
                let mut units = [0u16; 2];
                let encoded = other.encode_utf16(&mut units);
                for unit in &*encoded {
                    out.push_str(&format!("\\u{unit:04X}"));
                }
            }
            other => out.push(other),
        }
    }
    out.push('"');
}

/// `XmlTextWriter.WriteBase64` and `Convert.ToBase64String` on the pin's
/// runtime emit one continuous string. No 76-column line break.
fn base64(data: &[u8]) -> String {
    const TABLE: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::new();
    let mut index = 0usize;
    while index < data.len() {
        let first = data[index];
        let second = data.get(index + 1).copied();
        let third = data.get(index + 2).copied();
        let value = (u32::from(first) << 16)
            | (u32::from(second.unwrap_or(0)) << 8)
            | u32::from(third.unwrap_or(0));
        let chars = [
            TABLE[((value >> 18) & 0x3f) as usize],
            TABLE[((value >> 12) & 0x3f) as usize],
            if second.is_some() {
                TABLE[((value >> 6) & 0x3f) as usize]
            } else {
                b'='
            },
            if third.is_some() {
                TABLE[(value & 0x3f) as usize]
            } else {
                b'='
            },
        ];
        for byte in chars {
            out.push(byte as char);
        }
        index += 3;
    }
    out
}

struct Open {
    start: usize,
    empty: bool,
}

#[derive(Default)]
struct Out {
    s: String,
    /// Open elements. An element that receives no content is rewritten to
    /// `<Name />`, which is how XmlTextWriter spells an empty
    /// `WriteElementString` and an empty element pair.
    open: Vec<Open>,
}

impl Out {
    fn note_content(&mut self) {
        if let Some(frame) = self.open.last_mut() {
            frame.empty = false;
        }
    }

    fn start(&mut self, name: &str) {
        self.note_content();
        self.open.push(Open {
            start: self.s.len(),
            empty: true,
        });
        self.s.push('<');
        self.s.push_str(name);
        self.s.push('>');
    }

    fn start_part(&mut self) {
        self.note_content();
        self.open.push(Open {
            start: self.s.len(),
            empty: true,
        });
        self.s.push_str(
            "<SceneObjectPart xmlns:xsi=\"http://www.w3.org/2001/XMLSchema-instance\" xmlns:xsd=\"http://www.w3.org/2001/XMLSchema\">",
        );
    }

    fn end(&mut self, name: &str) {
        let Some(frame) = self.open.pop() else {
            return;
        };
        if frame.empty {
            self.s.truncate(frame.start);
            self.s.push('<');
            self.s.push_str(name);
            self.s.push_str(" />");
            return;
        }
        self.s.push_str("</");
        self.s.push_str(name);
        self.s.push('>');
    }

    fn elem(&mut self, name: &str, text: &str) {
        self.start(name);
        if !text.is_empty() {
            self.note_content();
            escape(text, &mut self.s);
        }
        self.end(name);
    }

    fn display(&mut self, name: &str, value: impl std::fmt::Display) {
        self.elem(name, &value.to_string());
    }

    fn bool(&mut self, name: &str, value: bool) {
        self.elem(name, if value { "true" } else { "false" });
    }

    fn float(&mut self, name: &str, value: f32) {
        self.elem(name, &format_f32(value));
    }

    fn uuid(&mut self, name: &str, id: Uuid) {
        self.start(name);
        self.elem("UUID", &id.to_string());
        self.end(name);
    }

    fn vec3(&mut self, name: &str, value: [f32; 3]) {
        self.start(name);
        self.float("X", value[0]);
        self.float("Y", value[1]);
        self.float("Z", value[2]);
        self.end(name);
    }

    fn quat(&mut self, name: &str, value: [f32; 4]) {
        self.start(name);
        self.float("X", value[0]);
        self.float("Y", value[1]);
        self.float("Z", value[2]);
        self.float("W", value[3]);
        self.end(name);
    }

    fn base64(&mut self, name: &str, data: &[u8]) {
        // WriteBase64 always opens and closes a full element, even when the
        // encoded text is empty.
        self.start(name);
        self.note_content();
        self.s.push_str(&base64(data));
        self.end(name);
    }

    fn raw(&mut self, text: &str) {
        if !text.is_empty() {
            self.note_content();
        }
        self.s.push_str(text);
    }
}

fn escape(text: &str, out: &mut String) {
    for ch in text.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '\0'..='\u{8}' | '\u{b}' | '\u{c}' | '\u{e}'..='\u{1f}' | '\u{fffe}' | '\u{ffff}' => {
                use std::fmt::Write as _;
                let _ = write!(out, "&#x{:X};", ch as u32);
            }
            other => out.push(other),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{
        CreatorNames, ObjectXmlOptions, blank_item, blank_part, from_xml2, to_original_xml,
        to_xml2, to_xml2_in_region, to_xml2_in_region_with, to_xml2_with, unknown_creator_name,
    };
    use crate::objects::{ObjectGroup, ObjectStoreKind};
    use crate::open_objects;
    use crate::test_store::CopiedStore;
    use uuid::Uuid;

    const REGION: &str = "11111111-1111-1111-1111-111111111111";
    const PIN: &str = "41f18f983bb2bfc82e033fed410d361ba57d5aa4";

    fn fixture_dir() -> std::path::PathBuf {
        std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/regionstore")
    }

    fn assert_same(label: &str, got: &str, expected: &str) {
        if got == expected {
            return;
        }
        let at = got
            .bytes()
            .zip(expected.bytes())
            .position(|(left, right)| left != right)
            .unwrap_or(got.len().min(expected.len()));
        let window = 160;
        panic!(
            "{label} differs at byte {at} (got {}, expected {})\n got {:?}\n exp {:?}",
            got.len(),
            expected.len(),
            got.get(at..got.len().min(at + window)).unwrap_or(""),
            expected
                .get(at..expected.len().min(at + window))
                .unwrap_or("")
        );
    }

    /// Q573: the `PhysInertia` column text in both directions. `inertia_cell`
    /// must reproduce, byte for byte, the `PhysicsInertiaData.ToXml2` text
    /// the pin recorded for the parsed values, and `parse_inertia` must
    /// return the values the pin parsed from the same text — including the
    /// empty cell and the truncated cell the store can hand us. The fixture's
    /// `text_hex` is the UTF-8 bytes of the text itself.
    #[test]
    fn inertia_cell_text_and_parse_match_the_recorded_pin_values() {
        let fixture: serde_json::Value = serde_json::from_str(
            &std::fs::read_to_string(fixture_dir().join("inertia.json")).unwrap(),
        )
        .unwrap();
        let le = |hex: &str| {
            let bytes: Vec<u8> = (0..hex.len() / 2)
                .map(|i| u8::from_str_radix(&hex[2 * i..2 * i + 2], 16).unwrap())
                .collect();
            f32::from_bits(u32::from_le_bytes(bytes.try_into().unwrap()))
        };
        let le3 = |values: &serde_json::Value| {
            let array = values.as_array().unwrap();
            [
                le(array[0].as_str().unwrap()),
                le(array[1].as_str().unwrap()),
                le(array[2].as_str().unwrap()),
            ]
        };
        let le4 = |values: &serde_json::Value| {
            let array = values.as_array().unwrap();
            [
                le(array[0].as_str().unwrap()),
                le(array[1].as_str().unwrap()),
                le(array[2].as_str().unwrap()),
                le(array[3].as_str().unwrap()),
            ]
        };
        let entries = fixture["xml"].as_array().unwrap();
        assert_eq!(entries.len(), 6, "the probe recorded six xml cases");
        for entry in entries {
            let name = entry["name"].as_str().unwrap();
            let text = entry["text"].as_str().unwrap();
            if let Some(hex) = entry["text_hex"].as_str() {
                let bytes: Vec<u8> = (0..hex.len() / 2)
                    .map(|i| u8::from_str_radix(&hex[2 * i..2 * i + 2], 16).unwrap())
                    .collect();
                assert_eq!(
                    bytes,
                    text.as_bytes(),
                    "{name}: text_hex is the text's bytes"
                );
            }
            // The FromXml direction: the recorded parsed values.
            let parsed = crate::payloads::parse_inertia(text);
            match &entry["parsed"] {
                serde_json::Value::Null => {
                    assert!(parsed.unwrap().is_none(), "{name}: the empty cell");
                }
                recorded => {
                    let Some(got) = parsed.unwrap() else {
                        panic!("{name}: the recorded cell must parse");
                    };
                    assert_eq!(
                        got.mass.to_bits(),
                        le(recorded["mass"].as_str().unwrap()).to_bits(),
                        "{name}: mass"
                    );
                    assert_eq!(
                        got.center.map(f32::to_bits),
                        le3(&recorded["center"]).map(f32::to_bits),
                        "{name}: centre"
                    );
                    assert_eq!(
                        got.inertia.map(f32::to_bits),
                        le3(&recorded["inertia"]).map(f32::to_bits),
                        "{name}: inertia"
                    );
                    assert_eq!(
                        got.rotation.map(f32::to_bits),
                        le4(&recorded["aux"]).map(f32::to_bits),
                        "{name}: aux"
                    );
                }
            }
            // The ToXml direction: the three complete cells, rebuilt from
            // their recorded parsed values, must serialize byte for byte.
            if entry["text_hex"].is_string() {
                let recorded = &entry["parsed"];
                let data = crate::PhysicsInertia {
                    mass: le(recorded["mass"].as_str().unwrap()),
                    center: le3(&recorded["center"]),
                    inertia: le3(&recorded["inertia"]),
                    rotation: le4(&recorded["aux"]),
                };
                assert_same(name, &super::inertia_cell(&data), text);
            }
        }
    }

    #[test]
    fn regionstore_coalesced_matches_pin8_in_both_directions() {
        let text = std::fs::read_to_string(fixture_dir().join("coalesced.json")).unwrap();
        let fixture: serde_json::Value = serde_json::from_str(&text).unwrap();
        assert_eq!(fixture["pin"], PIN);
        let groups: Vec<_> = fixture["inputs"]
            .as_array()
            .unwrap()
            .iter()
            .map(|input| super::from_original_xml(input.as_str().unwrap()).unwrap())
            .collect();
        for (label, members) in [
            ("xml", &groups[..]),
            ("single", &groups[..1]),
            ("empty", &[][..]),
        ] {
            assert_same(
                label,
                &super::to_coalesced_xml(members).unwrap(),
                fixture[label].as_str().unwrap(),
            );
        }
        let xml = fixture["xml"].as_str().unwrap();
        let expected = fixture["readBack"].as_str().unwrap();
        let check = |members: Vec<crate::ObjectGroup>| {
            assert_eq!(members.len(), groups.len());
            assert_same(
                "readBack",
                &super::to_coalesced_xml(&members).unwrap(),
                expected,
            );
        };
        check(super::from_coalesced_xml(xml).unwrap());
        assert_eq!(
            fixture["noShapeWriteError"], "NullReferenceException",
            "TB103"
        );
        let no_shape = super::from_coalesced_xml(fixture["noShape"].as_str().unwrap()).unwrap();
        assert_eq!(no_shape.len(), 1);
        assert!(
            super::to_coalesced_xml(&no_shape)
                .unwrap()
                .contains("<Shape>")
        );
        assert_eq!(fixture["skipsBadMember"], true);
        let bad_member =
            to_original_xml(&groups[1]).replace("<KeyframeMotion>", "<KeyframeMotion>!");
        let changed = xml
            .replacen("offsety=\"", "offsety=\"invalid", 1)
            .replacen(" x=\"", " x=\"invalid", 1)
            .replacen(
                "><SceneObjectGroup",
                &format!("><SceneObjectGroup>{bad_member}</SceneObjectGroup><SceneObjectGroup"),
                1,
            );
        check(super::from_coalesced_xml(&changed).unwrap());
        for row in fixture["reads"].as_array().unwrap() {
            let input = row["input"].as_str().unwrap();
            let count = super::from_coalesced_xml(input).map(|members| members.len() as u64);
            assert_eq!(count, row["count"].as_u64(), "{input}");
        }
        assert_eq!(
            fixture["readBytes"], false,
            "TB102: the unused byte overload now accepts valid bytes"
        );
        assert_eq!(
            fixture["readBytesWithNul"], false,
            "TB102: revisit the terminated case"
        );
        let mut bytes = xml.as_bytes().to_vec();
        check(super::from_coalesced_xml_data(&bytes).unwrap());
        bytes.push(0);
        check(super::from_coalesced_xml_data(&bytes).unwrap());
        bytes.push(0);
        assert!(super::from_coalesced_xml_data(&bytes).is_none());
        assert!(super::from_coalesced_xml_data(&[0xff; 40]).is_none());
        assert!(
            super::from_coalesced_xml_data(b"<CoalescedObject />")
                .unwrap()
                .is_empty()
        );
        let mut damaged = xml
            .replace("<Name>link-restore<", "<Name>xmlns:xmlns:broken!name<")
            .into_bytes();
        let marker = damaged.windows(6).position(|b| b == b"!name<").unwrap();
        damaged[marker] = 0xc3;
        let members = super::from_coalesced_xml_data(&damaged).unwrap();
        let names: Vec<_> = members.iter().map(|g| &g.parts[0].name).collect();
        assert_eq!(serde_json::json!(names), fixture["repairedNames"]);
    }

    #[test]
    fn regionstore_extra_item_id_matches_pin8() {
        let text = std::fs::read_to_string(fixture_dir().join("coalesced.json")).unwrap();
        let fixture: serde_json::Value = serde_json::from_str(&text).unwrap();
        let mut group = super::from_original_xml(fixture["inputs"][0].as_str().unwrap()).unwrap();
        for row in fixture["extra"].as_array().unwrap() {
            group.from_item_id = group.parts[0].uuid;
            let input = row["input"].as_str().unwrap();
            group.extra_from_xml_string(input).unwrap();
            assert_eq!(group.from_item_id.to_string(), row["id"], "{input}");
            assert_eq!(group.extra_to_xml_string(), row["xml"], "{input}");
        }
    }

    #[tokio::test]
    async fn regionstore_xml_matches_the_serializer_oracle() {
        let text = std::fs::read_to_string(fixture_dir().join("objects-xml.json")).unwrap();
        let dump: serde_json::Value = serde_json::from_str(&text).unwrap();
        assert_eq!(dump["pin"], PIN);
        assert_eq!(dump["region"], REGION);
        let store = CopiedStore::new("regionstore/objects.db");
        let groups = open_objects(
            &store.connection(),
            Uuid::parse_str(REGION).unwrap(),
            ObjectStoreKind::Sqlite,
        )
        .await
        .unwrap();
        let rows = dump["groups"].as_array().unwrap();
        assert_eq!(groups.len(), rows.len());
        assert_eq!(groups.len(), 4);
        for (group, row) in groups.iter().zip(rows) {
            let id = group.parts[0].uuid.to_string();
            assert_eq!(row["id"].as_str().unwrap(), id);
            assert_same(
                &format!("{id} xml2"),
                &to_xml2(group),
                row["xml2"].as_str().unwrap(),
            );
            assert_same(
                &format!("{id} original"),
                &to_original_xml(group),
                row["original"].as_str().unwrap(),
            );
        }
        let seed = &dump["writer_probe"];
        for gain in seed["gains"].as_array().unwrap() {
            let bits = u64::from_str_radix(gain["bits"].as_str().unwrap(), 16).unwrap();
            assert_eq!(
                super::format_f64(f64::from_bits(bits)),
                gain["text"].as_str().unwrap()
            );
        }
        let mut group = groups
            .into_iter()
            .find(|g| g.parts[0].uuid.to_string() == seed["id"].as_str().unwrap())
            .unwrap();
        let part = &mut group.parts[0];
        part.description = seed["description"].as_str().unwrap().to_owned();
        part.sound_gain = f64::from(0.1_f32);
        part.allow_unsit = false;
        part.scripted_sit_only = true;
        part.shape.extra_params = serde_json::from_value(seed["extra"].clone()).unwrap();
        part.linkset = Some(crate::payloads::LinksetData {
            entries: Some(vec![crate::payloads::LinksetEntry {
                key: "key".into(),
                password: Some(String::new()),
                value: Some(part.description.clone()),
            }]),
            bytes_used: seed["bytes_used"].as_i64().unwrap().try_into().unwrap(),
            bytes_free: seed["bytes_free"].as_i64().unwrap().try_into().unwrap(),
        });
        assert_same(
            "writer probe xml2",
            &to_xml2(&group),
            seed["xml2"].as_str().unwrap(),
        );
        assert_same(
            "writer probe original",
            &to_original_xml(&group),
            seed["original"].as_str().unwrap(),
        );
    }
    // ------------------------------------------------------------ publish/home

    /// A creator name table for the tests: the ids it holds answer, and every
    /// other id is a miss the pin answers `UnknownUMM2 <uuid>`.
    struct Named(Vec<(Uuid, String)>);

    impl CreatorNames for Named {
        fn user_name(&self, id: Uuid) -> Option<String> {
            self.0
                .iter()
                .find(|(known, _)| *known == id)
                .map(|(_, name)| name.clone())
        }
    }

    const NO_NAMES: Named = Named(Vec::new());

    const GROUP_TEXT: &str = "11111111-1111-4111-8111-111111111111";
    const OWNER_TEXT: &str = "22222222-2222-4222-8222-222222222222";
    const LAST_TEXT: &str = "33333333-3333-4333-8333-333333333333";
    const REZZER_TEXT: &str = "44444444-4444-4444-8444-444444444444";
    const CREATOR_TEXT: &str = "55555555-5555-4555-8555-555555555555";
    const PART_TEXT: &str = "66666666-6666-4666-8666-666666666666";
    const ASSET_TEXT: &str = "77777777-7777-4777-8777-777777777777";
    const ITEM_TEXT: &str = "88888888-8888-4888-8888-888888888888";
    const PARENT_TEXT: &str = "99999999-9999-4999-8999-999999999999";
    const ZERO_TEXT: &str = "00000000-0000-0000-0000-000000000000";
    const HOME: &str = "https://grid.example/agent/";

    fn id(text: &str) -> Uuid {
        Uuid::parse_str(text).unwrap()
    }

    /// One part whose four owner fields are each a different non-zero id and
    /// whose creator identification carries no name, so the `home` option has
    /// something to build.
    fn owned_group() -> ObjectGroup {
        let mut part = blank_part();
        part.uuid = id(PART_TEXT);
        part.creator_id = CREATOR_TEXT.to_owned();
        part.group_id = id(GROUP_TEXT);
        part.owner_id = id(OWNER_TEXT);
        part.last_owner_id = id(LAST_TEXT);
        part.rezzer_id = id(REZZER_TEXT);
        ObjectGroup {
            from_item_id: Uuid::nil(),
            rez_parameter: None,
            parts: vec![part],
        }
    }

    /// The same part with one task item that carries the same bare creator id.
    fn owned_group_with_item() -> ObjectGroup {
        let mut group = owned_group();
        let mut item = blank_item(1_700_000_000);
        item.item_id = id(ITEM_TEXT);
        item.asset_id = id(ASSET_TEXT);
        item.parent_id = id(PARENT_TEXT);
        item.parent_part_id = id(PART_TEXT);
        item.group_id = id(GROUP_TEXT);
        item.owner_id = id(OWNER_TEXT);
        item.last_owner_id = id(LAST_TEXT);
        item.creator_id = CREATOR_TEXT.to_owned();
        group.parts[0].items.push(item);
        group
    }

    /// The text of one `<Name><UUID>…</UUID></Name>` element, or `None` when the
    /// document holds no such element.
    fn uuid_element(xml: &str, name: &str) -> Option<String> {
        uuid_elements(xml, name).into_iter().next()
    }

    /// Every `<Name><UUID>…</UUID></Name>` text for one name, in order.
    fn uuid_elements(xml: &str, name: &str) -> Vec<String> {
        let open = format!("<{name}><UUID>");
        let mut found = Vec::new();
        let mut at = 0;
        while let Some(start) = xml[at..].find(&open) {
            let from = at + start + open.len();
            let Some(end) = xml[from..].find("</UUID>") else {
                break;
            };
            found.push(xml[from..from + end].to_owned());
            at = from + end;
        }
        found
    }

    /// Every `<Name>text</Name>` for one name, in order. An element written
    /// empty is `<Name />`, which holds no text and is not in this list.
    fn text_elements(xml: &str, name: &str) -> Vec<String> {
        let open = format!("<{name}>");
        let close = format!("</{name}>");
        let mut found = Vec::new();
        let mut at = 0;
        while let Some(start) = xml[at..].find(&open) {
            let from = at + start + open.len();
            let Some(end) = xml[from..].find(&close) else {
                break;
            };
            found.push(xml[from..from + end].to_owned());
            at = from + end;
        }
        found
    }

    fn has_element(xml: &str, name: &str) -> bool {
        xml.contains(&format!("<{name}>"))
    }

    /// The writer's two options, with the first half spelled the way the pin's
    /// dictionary spells it: `None` is the absent key and `Some(_)` a present
    /// one, whatever the value beside it.
    fn options(wipe_owners: Option<bool>, home: Option<&str>) -> ObjectXmlOptions {
        ObjectXmlOptions {
            wipe_owners,
            home: home.map(str::to_owned),
        }
    }

    fn resident() -> Named {
        Named(vec![(id(CREATOR_TEXT), "Resident One".to_owned())])
    }

    /// `SceneObjectSerializer.cs` 1718–1727: `--publish` writes the zero id for
    /// the part's group, owner, last owner and rezzer, and for nothing else. The
    /// loop over the five names it leaves alone is what tells a correct port from
    /// one that zeroes every uuid in the document, and the second loop over the
    /// same four names tells it from one that always zeroes them.
    #[test]
    fn publish_zeroes_the_four_part_owners_and_nothing_else() {
        let group = owned_group();
        let published = to_xml2_with(&group, &options(Some(true), None), &NO_NAMES);
        let plain = to_xml2(&group);
        for (name, stored) in [
            ("GroupID", GROUP_TEXT),
            ("OwnerID", OWNER_TEXT),
            ("LastOwnerID", LAST_TEXT),
            ("RezzerID", REZZER_TEXT),
        ] {
            assert_eq!(
                uuid_element(&published, name).as_deref(),
                Some(ZERO_TEXT),
                "{name} is not the zero id under --publish"
            );
            assert_eq!(
                uuid_element(&plain, name).as_deref(),
                Some(stored),
                "{name} is not the stored id without --publish"
            );
        }
        for name in ["CreatorID", "FolderID", "UUID", "CollisionSound", "SoundID"] {
            assert_eq!(
                uuid_element(&published, name),
                uuid_element(&plain, name),
                "{name} changed under --publish"
            );
        }
    }

    /// `SceneObjectSerializer.cs` 1920, 1928 and 1934, reached because
    /// `SOPToXml2` hands the same dictionary to `WriteTaskInventory` at 1664.
    /// Each of the three names occurs twice, once for the part and once for the
    /// item, and a writer that reached only the part leaves the item's stored.
    #[test]
    fn publish_zeroes_the_task_item_owners_and_nothing_else() {
        let group = owned_group_with_item();
        let published = to_xml2_with(&group, &options(Some(true), None), &NO_NAMES);
        let plain = to_xml2(&group);
        for (name, stored) in [
            ("GroupID", GROUP_TEXT),
            ("OwnerID", OWNER_TEXT),
            ("LastOwnerID", LAST_TEXT),
        ] {
            let found = uuid_elements(&published, name);
            assert_eq!(found.len(), 2, "{name} occurs {found:?}");
            // `write_part` puts the task inventory after `InventorySerial` and
            // before the part's own owners, so the item's element comes first in
            // the document. Measured, not assumed: a mutant that unwiped only
            // the item's id failed on the first of these two, and the labels
            // below were the other way round until it did.
            assert_eq!(found[0], ZERO_TEXT, "the task item's {name}");
            assert_eq!(found[1], ZERO_TEXT, "the part's {name}");
            let plain_found = uuid_elements(&plain, name);
            assert_eq!(
                plain_found,
                vec![stored.to_owned(), stored.to_owned()],
                "{name} is not the stored id without --publish"
            );
        }
        // The item's own ids are not owners.
        for name in ["AssetID", "ItemID", "ParentID", "ParentPartID", "CreatorID"] {
            assert_eq!(
                uuid_elements(&published, name),
                uuid_elements(&plain, name),
                "{name} changed under --publish"
            );
        }
    }

    /// `SceneObjectSerializer.cs` 1718–1727, 1920, 1928, 1934 and 1944: every one
    /// of the pin's eleven reads of the key is `options.ContainsKey("wipe-owners")`
    /// and the value beside it is read nowhere in the pin, so `save oar --publish-`
    /// — which NDesk leaves as the key present with `false`, the grammar case
    /// `publish-minus` in `fixtures/oar-save/save.json` recording it from the
    /// pin's own parse and `all-minus` having recorded the shape first for the
    /// identically-registered `all` — writes the document `--publish` writes, and
    /// both differ from the absent key.
    ///
    /// A writer that branched on the value rather than on the presence is the
    /// mutant this kills, and before this test nothing in the module held: every
    /// other case here passed `Some(true)` or `None`, so the two readings agreed
    /// on all of them. `the_object_writer_matches_the_pin_under_publish_and_home`
    /// kills it against the recording as well, from the `wipe-owners-false` case.
    #[test]
    fn a_present_false_wipe_owners_writes_what_a_present_true_writes() {
        let group = owned_group_with_item();
        let absent = to_xml2_with(&group, &options(None, None), &NO_NAMES);
        let on = to_xml2_with(&group, &options(Some(true), None), &NO_NAMES);
        let off = to_xml2_with(&group, &options(Some(false), None), &NO_NAMES);

        // One document for the two present forms, byte for byte: nothing else in
        // the writer reads the value.
        assert_eq!(
            off, on,
            "--publish- wrote a different document than --publish"
        );
        assert_ne!(off, absent, "a present false wiped nothing at all");

        // The part's four owners, zeroed under the present false and stored under
        // the absent key.
        for (name, stored) in [
            ("GroupID", GROUP_TEXT),
            ("OwnerID", OWNER_TEXT),
            ("LastOwnerID", LAST_TEXT),
            ("RezzerID", REZZER_TEXT),
        ] {
            assert_eq!(
                uuid_element(&off, name).as_deref(),
                Some(ZERO_TEXT),
                "{name} is not the zero id under a present false"
            );
            assert_eq!(
                uuid_element(&absent, name).as_deref(),
                Some(stored),
                "{name} is not the stored id under an absent key"
            );
        }
        // The item's three are reached by the same presence reading. `write_part`
        // puts the task inventory before the part's own owners, so the item's
        // element comes first in the document.
        for name in ["GroupID", "OwnerID", "LastOwnerID"] {
            assert_eq!(
                uuid_elements(&off, name),
                vec![ZERO_TEXT.to_owned(), ZERO_TEXT.to_owned()],
                "{name} is not zeroed in both the task item and the part"
            );
        }
        assert_eq!(
            uuid_elements(&off, "RezzerID").len(),
            1,
            "the placed group has one part, so one RezzerID"
        );
        // Neither form reaches the creator data, and neither reaches an id that
        // is not an owner.
        assert!(
            !off.contains("<CreatorData>"),
            "a present false built creator data: {off}"
        );
        for name in [
            "AssetID",
            "ItemID",
            "ParentID",
            "ParentPartID",
            "CreatorID",
            "UUID",
        ] {
            assert_eq!(
                uuid_elements(&off, name),
                uuid_elements(&absent, name),
                "{name} changed under a present false"
            );
        }
    }

    /// `SceneObjectSerializer.cs` 1652–1658: the part's own `CreatorData` when
    /// it has one, one built from `home` and the creator's name when it does
    /// not, and nothing at all when neither applies.
    #[test]
    fn home_writes_creator_data_only_where_the_part_has_none() {
        let group = owned_group();

        // A bare creator id: the stored identification carries no name, so the
        // element is built from the option.
        let built = to_xml2_with(&group, &options(None, Some(HOME)), &resident());
        assert_eq!(
            text_elements(&built, "CreatorData"),
            vec![format!("{HOME};Resident One")],
            "the built creator data is not what CalcCreatorData gives"
        );

        // The same part with no option: the element is not written.
        assert!(
            !has_element(&to_xml2(&group), "CreatorData"),
            "the element was written with no home option"
        );

        // A stored identification that already carries creator data: the option
        // does not replace it.
        let mut kept = owned_group();
        kept.parts[0].creator_id = format!("{CREATOR_TEXT};https://stored.example/;Stored Name");
        let stored = to_xml2_with(&kept, &options(None, Some(HOME)), &resident());
        assert_eq!(
            text_elements(&stored, "CreatorData"),
            vec!["https://stored.example/;Stored Name"],
            "the stored creator data was replaced"
        );

        // A miss: the pin answers `UnknownUMM2 <uuid>`.
        let missed = to_xml2_with(&group, &options(None, Some(HOME)), &NO_NAMES);
        assert_eq!(
            text_elements(&missed, "CreatorData"),
            vec![format!("{HOME};UnknownUMM2 {CREATOR_TEXT}")],
            "the miss form is not the pin's"
        );
    }

    /// D200's claim about `save oar --home=`, which the fixture's `home-empty`
    /// grammar case records from the pin's own parse: the key present with the
    /// empty string. `ExternalRepresentationUtils.CalcCreatorData` 386–389 is
    /// `homeURL + ";" + name`, so an empty URL concatenates as empty and the
    /// element is `;<name>` and not `<name>` alone. The pin's document for that
    /// dictionary is the fixture's `home-empty` serialise case, which
    /// [`the_object_writer_matches_the_pin_under_publish_and_home`] compares byte
    /// for byte; this test states the same form on the writer's side alone, so a
    /// change that dropped the element or the separator fails here too.
    #[test]
    fn home_present_with_the_empty_string_writes_a_leading_semicolon() {
        let group = owned_group();
        let built = to_xml2_with(&group, &options(None, Some("")), &resident());
        assert_eq!(
            text_elements(&built, "CreatorData"),
            vec![";Resident One".to_owned()],
            "the empty home did not produce the `;<name>` form D200 states"
        );

        // The miss text follows the separator, which is what the concatenation
        // answers when the module has never seen the creator.
        let missed = to_xml2_with(&group, &options(None, Some("")), &NO_NAMES);
        assert_eq!(
            text_elements(&missed, "CreatorData"),
            vec![format!(";UnknownUMM2 {CREATOR_TEXT}")],
            "the miss form is not the pin's for an empty home"
        );

        // An empty string is a present key and not the absent one D200 records as
        // the divergent form: the no-option document writes no element at all.
        assert!(
            !has_element(&to_xml2(&group), "CreatorData"),
            "the no-option document wrote a CreatorData element, so the empty and \
             the absent state are not told apart"
        );
    }

    /// `SceneObjectSerializer.cs` 1907–1914, the item half of the same option.
    /// The part and the item carry the same bare creator id here, so both gain
    /// an element: a writer that reached only the part leaves one out.
    #[test]
    fn home_writes_creator_data_for_a_task_item_too() {
        let group = owned_group_with_item();
        let built = to_xml2_with(&group, &options(None, Some(HOME)), &resident());
        assert_eq!(
            text_elements(&built, "CreatorData"),
            vec![format!("{HOME};Resident One"); 2],
            "the task item did not gain the creator data"
        );

        // An item whose identification already carries creator data keeps it,
        // while the part beside it, with the same bare creator id, still gains
        // one: the option is per part, not per document.
        let mut kept = owned_group();
        let mut item = blank_item(1_700_000_000);
        item.creator_id = format!("{CREATOR_TEXT};https://stored.example/;Stored Name");
        kept.parts[0].items.push(item);
        let text = to_xml2_with(&kept, &options(None, Some(HOME)), &resident());
        assert_eq!(
            text_elements(&text, "CreatorData"),
            vec![
                format!("{HOME};Resident One"),
                "https://stored.example/;Stored Name".to_owned()
            ]
        );
    }

    /// `SceneObjectSerializer.cs` 1652 and 1907 are both
    /// `!string.IsNullOrEmpty`, so a stored `CreatorData` that is the empty
    /// string is the same as none and the `home` option builds one over it.
    /// Ferroan reaches that through a loaded `xml_creator_data` rather than
    /// through `part_creator`, which answers `None` for a bare identification,
    /// so the two paths are not the same test.
    #[test]
    fn home_builds_over_an_empty_stored_creator_data() {
        let mut group = owned_group_with_item();
        group.parts[0].xml_creator_data = Some(String::new());
        group.parts[0].items[0].xml_creator_data = Some(String::new());

        // Without the option neither is written, as `IsNullOrEmpty` answers.
        let plain = to_xml2(&group);
        assert!(
            !has_element(&plain, "CreatorData"),
            "an empty stored creator data was written with no home option"
        );

        // With it, the part and the item each gain one built from the option.
        let built = to_xml2_with(&group, &options(None, Some(HOME)), &resident());
        assert_eq!(
            text_elements(&built, "CreatorData"),
            vec![format!("{HOME};Resident One"); 2],
            "an empty stored creator data was not built over"
        );

        // `--publish` alone is still the empty dictionary for this element.
        let published = to_xml2_with(&group, &options(Some(true), None), &resident());
        assert!(
            !has_element(&published, "CreatorData"),
            "--publish built creator data over an empty stored one"
        );
    }

    /// The three plain writers are the empty dictionary, so a group they wrote
    /// before this row comes out byte for byte the same, and an option they
    /// cannot see stays out of their text.
    #[test]
    fn the_plain_writers_are_the_empty_dictionary() {
        let group = owned_group_with_item();
        let empty = ObjectXmlOptions::default();
        assert_eq!(
            to_xml2(&group),
            to_xml2_with(&group, &empty, &resident()),
            "the plain writer and the empty dictionary disagree"
        );
        assert_eq!(
            to_xml2_in_region(&group, 42),
            to_xml2_in_region_with(&group, 42, &empty, &resident()),
            "the in-region plain writer and the empty dictionary disagree"
        );
        let plain = to_xml2(&group);
        assert!(
            !plain.contains("Resident One"),
            "the plain writer consulted the names"
        );
        assert!(
            !plain.contains("UnknownUMM2"),
            "the plain writer built creator data with no home option"
        );
        for name in ["GroupID", "OwnerID", "LastOwnerID", "RezzerID"] {
            for found in uuid_elements(&plain, name) {
                assert_ne!(found, ZERO_TEXT, "{name} was zeroed without --publish");
            }
        }
        // The original format has no option-aware form, so it writes the stored
        // owners and no built creator data whatever the options hold.
        let original = to_original_xml(&group);
        assert!(
            !original.contains("Resident One"),
            "the original-format writer consulted the names"
        );
        assert!(
            !original.contains("UnknownUMM2"),
            "the original-format writer built creator data"
        );
        for name in ["GroupID", "OwnerID", "LastOwnerID", "RezzerID"] {
            for found in uuid_elements(&original, name) {
                assert_ne!(found, ZERO_TEXT, "{name} was zeroed in the original form");
            }
        }
    }

    /// The `fixtures/oar-save` document, with the two bindings that keep it from
    /// standing in for another oracle's recording: its pin is the one
    /// [REFERENCES.md](../../../docs/REFERENCES.md) records for
    /// `OpenSim-Tranquillity`, and it names the sources the recorded values came
    /// from, this row's three among them.
    fn oar_save_fixture() -> serde_json::Value {
        let dir =
            std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/oar-save");
        let text = std::fs::read_to_string(dir.join("save.json")).unwrap();
        let document: serde_json::Value = serde_json::from_str(&text).unwrap();
        let references = std::fs::read_to_string(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../docs/REFERENCES.md"),
        )
        .unwrap();
        let pin = document["pin"].as_str().unwrap();
        assert!(
            references.contains(&format!("`{pin}`")),
            "{pin} missing from REFERENCES.md"
        );
        let sources = document["sources"].as_array().unwrap();
        for expected in [
            "Source/OpenSim.Region.Framework/Scenes/Serialization/SceneObjectSerializer.cs",
            "Source/OpenSim.Framework.Serialization/External/ExternalRepresentationUtils.cs",
            "Source/OpenSim.Region.CoreModules/Framework/UserManagement/UserManagementModule.cs",
        ] {
            assert!(
                sources
                    .iter()
                    .any(|source| source.as_str() == Some(expected)),
                "{expected} missing from the fixture's sources"
            );
        }
        document
    }

    /// The object XML Pin10's own serializer writes for the recorded prim under
    /// the option dictionaries `save oar --publish`, `save oar --publish-` and
    /// `-home` fill.
    ///
    /// `ArchiveWriteRequest.Save` 624 calls
    /// `serializer.SerializeGroupToXml2(sceneObject, m_options)`, and the
    /// fixture's `serialise` group records the document that call answered for
    /// each dictionary — that is the expected side, from the pin and not from
    /// this writer. The input side is the pin's own no-option document read back
    /// with [`from_xml2`], and the test requires that read to write back byte for
    /// byte before it compares anything: a difference there belongs to the
    /// reader and would otherwise pass for one here. The handle that write-back
    /// needs is the one the fixture recorded for the part, because the pin reads
    /// it off the part and Ferroan's model does not carry it.
    ///
    /// The name each case feeds is the one the fixture recorded
    /// `IUserManagement.GetUserName` answering for that creator, so the
    /// comparison is of `CalcCreatorData`'s result and not of a name this test
    /// chose. The block also records the miss answer for an id the module has
    /// never seen, which is what [`unknown_creator_name`] has to reproduce.
    #[test]
    fn the_object_writer_matches_the_pin_under_publish_and_home() {
        let document = oar_save_fixture();
        let block = &document["serialise"];
        assert!(
            block["setup_error"].is_null(),
            "the harness could not seed the part: {}",
            block["setup_error"]
        );
        let cases = block["cases"].as_array().unwrap();
        assert_eq!(cases.len(), 6, "the fixture records {cases:?}");
        assert!(
            document["prim"]["added"].as_bool().unwrap(),
            "the pin did not place the prim the cases serialise"
        );
        // What the recording is about, bound to what the fixture says it placed.
        // The oracle's caller takes the first `SceneObjectGroup` out of
        // `GetEntities()`, so without these two the six documents below are
        // about an object nothing in the block names, and a scene that yielded
        // another group first would still match every case. `root_id` and
        // `part_count` come from the group the oracle serialised and `prim.id`
        // and `prim.parts` from the group `PlacePrim` placed, so they are equal
        // only if the same object was picked.
        assert_eq!(
            block["root_id"].as_str().unwrap(),
            document["prim"]["id"].as_str().unwrap(),
            "the recorded documents are not of the prim the fixture placed"
        );
        assert_eq!(
            block["part_count"].as_u64().unwrap(),
            document["prim"]["parts"].as_u64().unwrap(),
            "the recorded group holds a different part count from the prim placed"
        );

        // The miss answer, which is the text the writer falls back to.
        let unseen = block["unseen_id"].as_str().unwrap();
        assert!(
            block["unseen_error"].is_null(),
            "GetUserName threw for an unseen id: {}",
            block["unseen_error"]
        );
        assert_eq!(
            block["unseen_name"].as_str().unwrap(),
            unknown_creator_name(Uuid::parse_str(unseen).unwrap()),
            "the pin's miss answer is not the one this writer falls back to"
        );

        let plain_case = cases
            .iter()
            .find(|case| case["name"].as_str() == Some("plain"))
            .expect("the fixture records no plain case");
        let plain = plain_case["xml"].as_str().unwrap();
        assert!(
            plain.starts_with("<SceneObjectGroup"),
            "the recorded plain document does not start with the root element"
        );
        // `SOPToXml2` 1672 writes the part's own handle, which for a part in a
        // scene is the scene's and is not zero. Ferroan's writer takes it as a
        // parameter because `ObjectPart` does not carry one, so the comparison
        // passes the recorded value. Requiring it to be non-zero keeps the round
        // trip below from passing on a default that says nothing about it.
        let handle = plain_case["region_handle"].as_u64().unwrap();
        assert_ne!(handle, 0, "the recorded part has no region handle to carry");
        let group = from_xml2(plain).expect("the pin's own XML2 does not read back");
        // The round trip the comparison rests on.
        assert_same(
            "plain round trip",
            &to_xml2_in_region(&group, handle),
            plain,
        );

        let mut saw_wipe = false;
        let mut saw_wipe_false = false;
        let mut saw_home = false;
        let mut saw_home_empty = false;
        // The documents the two present-value cases produced, compared for
        // identity after the loop: the pin never reads the value beside the key,
        // so `true` and `false` have to write the same bytes.
        let mut by_value: Vec<(&str, String)> = Vec::new();
        for case in cases {
            let name = case["name"].as_str().unwrap();
            assert!(
                case["thrown"].is_null(),
                "{name}: the pin threw {}",
                case["thrown"]
            );
            let expected = case["xml"].as_str().unwrap();
            assert!(
                expected.starts_with("<SceneObjectGroup"),
                "{name}: the recorded document does not start with the root element"
            );
            let options = &case["options"];
            // The pin asks `ContainsKey` and never the value, so the comparison
            // feeds the writer the same answer and keeps the recorded value
            // beside it. A case whose value is `false` and whose document still
            // holds the zero ids is what tells the two readings apart, and
            // `saw_wipe_false` below requires the recording to carry one.
            let recorded_wipe = options.get("wipe-owners");
            let wipe = recorded_wipe.is_some();
            let wipe_value = recorded_wipe.and_then(|value| value.as_bool());
            let home = options
                .get("home")
                .and_then(|value| value.as_str())
                .map(str::to_owned);
            let has_home = home.is_some();
            saw_wipe |= wipe;
            saw_wipe_false |= wipe && wipe_value == Some(false);
            // Only the cases with no `home` beside it: one holding both options
            // writes a `CreatorData` the others do not, and that difference is
            // the `-home` half's, not the value's.
            if wipe && !has_home {
                by_value.push((name, expected.to_owned()));
            }
            saw_home |= has_home;
            saw_home_empty |= has_home && home.as_deref() == Some("");

            let case_handle = case["region_handle"].as_u64().unwrap();
            assert_eq!(
                case_handle, handle,
                "{name}: the cases do not serialise one part"
            );
            let creator = Uuid::parse_str(case["creator_id"].as_str().unwrap()).unwrap();
            let names: Box<dyn CreatorNames> = match case["user_name"].as_str() {
                Some(answered) => {
                    // Every case runs after the seed, so the module answers the
                    // name it was loaded with. A case that answered anything else
                    // would be a harness change, not a pin one.
                    assert_eq!(
                        answered,
                        block["seeded_name"].as_str().unwrap(),
                        "{name}: the module did not answer the seeded name"
                    );
                    // The comparison above measures the recording against a
                    // literal the harness writes beside it, so the two move
                    // together when the harness changes: a fixture regenerated
                    // after `AddCreatorUser` failed to load, with the constant
                    // recorded as the seeded name changed to the miss answer,
                    // passes it and passes every document below. The miss text
                    // is not the harness's own — `unseen_name` pins it to what
                    // the pin answered for an id the module has never seen — so
                    // requiring the seeded creator's answer to differ from it is
                    // a second, independent statement that the seed took.
                    assert_ne!(
                        answered,
                        unknown_creator_name(creator),
                        "{name}: the module answered its miss form for the seeded \
                         creator, so the seed did not load and this case compares \
                         a miss"
                    );
                    Box::new(Named(vec![(creator, answered.to_owned())]))
                }
                None => {
                    assert!(
                        case["name_error"].is_null(),
                        "{name}: GetUserName threw {}",
                        case["name_error"]
                    );
                    Box::new(NO_NAMES)
                }
            };
            assert!(
                !wipe || wipe_value.is_some(),
                "{name}: the pin holds a non-boolean wipe-owners, which its own \
                 delegate at ArchiverModule.cs 286 cannot produce"
            );
            let written = ObjectXmlOptions {
                wipe_owners: wipe_value,
                home,
            };
            assert_same(
                name,
                &to_xml2_in_region_with(&group, case_handle, &written, names.as_ref()),
                expected,
            );

            if wipe {
                // Not vacuous: the plain document holds the four owners the pin
                // zeroed, and every one of them comes out as the zero id.
                for element in ["GroupID", "OwnerID", "LastOwnerID", "RezzerID"] {
                    assert_eq!(
                        uuid_element(plain, element).as_deref(),
                        Some(case[element_name(element)].as_str().unwrap()),
                        "{name}: the plain document does not carry the part's {element}"
                    );
                    assert_ne!(
                        uuid_element(plain, element).as_deref(),
                        Some(ZERO_TEXT),
                        "{name}: the plain document already had the zero id for {element}, \
                         so this case cannot show the wipe"
                    );
                    assert_eq!(
                        uuid_element(expected, element).as_deref(),
                        Some(ZERO_TEXT),
                        "{name}: {element} is not the zero id the pin wrote"
                    );
                }
            }
            if has_home {
                // Not vacuous: the recorded part carries no stored `CreatorData`,
                // so the pin's home branch had to build the element, and the
                // expected document holds one the plain document does not. A part
                // carrying stored data would have the pin write it in the plain
                // document too — `SOPToXml2` 1652 tests `IsNullOrEmpty` before
                // the `home` branch — and every comparison for this case would
                // pass without testing the branch the `-home` half of this row
                // exists for. The oracle records the stored value per case, and
                // every recorded case carries the empty string.
                let stored = case["creator_data"].as_str().unwrap();
                assert!(
                    stored.is_empty(),
                    "{name}: the recorded part carries stored creator data \
                     {stored:?}, so this home case compares a stored element \
                     and proves nothing about the built one"
                );
                assert!(
                    expected.contains("<CreatorData>"),
                    "{name}: the pin's home document holds no CreatorData \
                     element"
                );
                assert!(
                    !plain.contains("<CreatorData>"),
                    "{name}: the plain document holds a CreatorData element, \
                     so no home case can show the built one"
                );
            }
        }
        assert!(saw_wipe, "no recorded case sets wipe-owners");
        // The fixture has to carry a case whose recorded value is `false`, or
        // nothing here distinguishes the pin's `ContainsKey` reading from a test
        // of the value: every present case could hold `true` and both readings
        // would agree on all of them.
        assert!(
            saw_wipe_false,
            "no recorded case holds wipe-owners present with false, so this fixture \
             cannot tell the pin's ContainsKey reading from a value test"
        );
        // And the two values have to write the same bytes. `save oar --publish`
        // and `save oar --publish-` leave the key present with `true` and `false`
        // respectively, the pin's eleven reads all ask `ContainsKey`, and so the
        // documents are one document; a writer that branched on the value differs
        // here and at the case comparison above.
        let wipe_names: Vec<&str> = by_value.iter().map(|(name, _)| *name).collect();
        assert!(
            by_value.len() >= 2,
            "the recording holds one wipe-owners case with no home ({wipe_names:?}), \
             so the two values cannot be compared"
        );
        for pair in by_value.windows(2) {
            assert_eq!(
                pair[0].1, pair[1].1,
                "{} and {} differ, so the value beside wipe-owners reached its \
                 document; every one of the pin's eleven reads is a ContainsKey",
                pair[0].0, pair[1].0
            );
        }
        assert!(saw_home, "no recorded case sets home");
        // D200 states that every string form of this option is faithful here and
        // that the null form alone diverges. The recording has to carry the empty
        // string beside the non-empty one, or that sentence has no bytes behind
        // it: a writer that collapsed an empty home onto the absent state would
        // still match every case above, because the only case holding a home would
        // be the non-empty one.
        assert!(
            saw_home_empty,
            "no recorded case holds home present with the empty string, so D200's \
             claim about `--home=` has no recording beside it"
        );
    }

    /// The fixture field holding one part's recorded id for an element name.
    fn element_name(element: &str) -> &'static str {
        match element {
            "GroupID" => "group_id",
            "OwnerID" => "owner_id",
            "LastOwnerID" => "last_owner_id",
            "RezzerID" => "rezzer_id",
            other => panic!("no recorded id for {other}"),
        }
    }

    /// The column writer's null arm, exercised: `media_xml` renders a null
    /// entry the way the pin's `MediaList.ToXml` does — a null is `new OSD()`
    /// and the array goes through `SerializeLLSDXmlString`, which writes an
    /// undef `<undef />` (`PrimitiveBaseShape.cs` 1593–1622 at the
    /// libopenmetaverse pin; [Q608](../../../docs/found/Q608.md) measured the
    /// two entry points writing identical bytes for every value except undef,
    /// `<undef />` from the spaced form and `<undef/>` from the bytes form).
    /// The bytes form `to_xml` mirrors would write `<undef/>`, so this pins
    /// the spaced form the pin's own entry point writes for the nulls a media
    /// write stores; the object reader's `parse_media` reads such an item back
    /// as a default face, the shape the pin's reader gives the same item.
    #[test]
    fn media_xml_renders_null_entries_as_the_pins_spaced_undef() {
        let faces: Vec<Option<crate::payloads::MediaFace>> = vec![None, None];
        let xml = super::media_xml(&faces);
        assert_eq!(xml.matches("<undef />").count(), 2, "{xml}");
        assert!(!xml.contains("<undef/>"), "{xml}");
        assert!(
            xml.starts_with(r#"<OSMedia type="sl" version="0.1"><OSData>"#)
                && xml.ends_with("</OSData></OSMedia>"),
            "{xml}"
        );
    }

    /// The name cap against the probe's measured bytes, every name the
    /// serialized-name-path probe ran (`tools/object-animation-oracle`, the
    /// transcript [docs/found/Q477.md](../../../docs/found/Q477.md)
    /// quotes): 70 ASCII characters cut to 63 at the cap, 40 CJK to 21 of
    /// them, 40 ASCII plus 10 CJK to 40 plus 7, 40 é to 31, the empty name
    /// to the serializer's own 0 byte — and the brace names verbatim, the
    /// pin's active path running no format step (the string+format overload
    /// is commented out at Pin10, and the probe source-checks that it stays
    /// so). A cap that miscounts by one, that cuts a character in half, or
    /// that formats the name fails here on the bytes the pin wrote.
    #[test]
    fn the_name_cap_writes_the_probed_pin_bytes() {
        fn rep(unit: &[u8], times: usize) -> Vec<u8> {
            let mut out = Vec::new();
            for _ in 0..times {
                out.extend_from_slice(unit);
            }
            out
        }
        let id = Uuid::from_u128(0x4770_00a1);
        let cases: Vec<(&str, String, Vec<u8>, u8)> = vec![
            ("ascii70", "a".repeat(70), rep(&[0x61], 63), 63),
            ("cjk40", "中".repeat(40), rep(&[0xE4, 0xB8, 0xAD], 21), 63),
            (
                "mixed",
                format!("{}{}", "a".repeat(40), "中".repeat(10)),
                [&rep(&[0x61], 40)[..], &rep(&[0xE4, 0xB8, 0xAD], 7)[..]].concat(),
                61,
            ),
            ("eacute40", "é".repeat(40), rep(&[0xC3, 0xA9], 31), 62),
            ("brace-word", "{walk}".to_owned(), b"{walk}".to_vec(), 6),
            ("bracepair", "{{a}}".to_owned(), b"{{a}}".to_vec(), 5),
            ("empty-name", String::new(), Vec::new(), 0),
        ];
        for (label, name, want_name, len) in &cases {
            let anim = crate::payloads::ObjectAnimation {
                id,
                name: name.clone(),
                sequence: 0,
            };
            // The blob the pin's serializer writes for this one entry: the
            // u16 count, the id, the name's length byte and its bytes — the
            // `len = str.Length - 1` step dropping the NUL the cap reserves.
            let mut want = vec![1, 0];
            want.extend_from_slice(id.as_bytes());
            want.push(*len);
            want.extend_from_slice(want_name);
            assert_eq!(super::animation_bytes(&[anim]), want, "the {label} name");
        }
    }
}
