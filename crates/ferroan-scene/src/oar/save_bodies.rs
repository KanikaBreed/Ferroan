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
//   Source/OpenSim.Region.CoreModules/World/Archiver/ArchiveWriteRequest.cs
//     (ArchiveOneRegion 218–251, CanUserArchiveObject 352–421,
//      Save's terrain and object members 603–627)
//   Source/OpenSim.Region.CoreModules/World/Terrain/TerrainModule.cs
//     (SaveToStream 562–578)
//   Source/OpenSim.Region.CoreModules/World/Terrain/FileLoaders/RAW32.cs
//     (SaveStream 159–174)
//   Source/OpenSim.Region.Framework/Scenes/TerrainChannel.cs (MaxHeight 174–186)
//   Source/OpenSim.Region.Framework/Scenes/SceneObjectGroup.cs
//     (IsAttachment 315–330, IsTemporary 518–529, Name 592–599,
//      AbsolutePosition 929–935, inTransit 828, UUID 2033–2036)
//   Source/OpenSim.Region.Framework/Scenes/SceneObjectPart.cs
//     (CreatorID 567–571, BaseMask 1564–1569, Flags 1605–1613)
//   Source/OpenSim.Region.Framework/Scenes/EntityBase.cs (IsDeleted 90)
//   Source/OpenSim.Region.Framework/Interfaces/IPermissionsModule.cs
//     (PermissionClass 32–41)
//   Source/OpenSim.Region.CoreModules/World/Permissions/PermissionsModule.cs
//     (GetPermissionClass 903–930)
//   OpenSim-NGC/OpenSim-Tranquillity @ 7dbaf74dd6d4c520d31875b7e37a31fade29323a
// Ferroan changes: Copyright (c) 2026 Ferroan contributors,
// SPDX-License-Identifier: MIT

//! The `terrains/` and `objects/` member bodies a saved OAR holds (P5.64).
//!
//! [`save_oar`] takes a body for each planned member from the caller; these
//! are the two this row's members take. [`terrain_body`] is
//! `RAW32.SaveStream`, the loader `TerrainModule.SaveToStream` selects for a
//! `.r32` member name, and it carries the [TB198](../../../../docs/TRANQUILLITY_BUGS.md)
//! gate's [D180](../../../../docs/DECISIONS.md) deviation: the pin writes no
//! bytes at all for a region whose highest cell reaches 4095 m, and an archive
//! holding that member fails to load, while Ferroan writes the member its own
//! reader and the pin's both load.
//!
//! [`archivable`] is `ArchiveOneRegion`'s entity filter: a deleted, attached,
//! temporary or in-transit group is omitted before any permission check, and
//! with `--perm` a group the estate owner may not archive is omitted too —
//! [`can_archive_object`] is `CanUserArchiveObject`, which reads the class
//! `IPermissionsModule.GetPermissionClass` answers and the part's three masks.
//! The friends, group and admin work behind that class is the permissions
//! module's own; the region supplies it through [`ArchivePermissions`].
//!
//! [`object_body`] is `Save`'s `SerializeGroupToXml2`: XML2 of the group in
//! its scene, the form Phase 2's object load already reads, with the
//! `RegionHandle` element carrying the handle the scene assigned the part.
//! [`save_object`] derives the three inputs `ArchiveHelpers.CreateObjectPath`
//! names the member from the group it keeps.

use ferroan_types::{PERM_COPY, PERM_TRANSFER};
use uuid::Uuid;

use crate::Heightmap;
use crate::objects::{ObjectGroup, ObjectPart};
use crate::prim_flags::TEMPORARY_ON_REZ;
use crate::xml::{part_creator, to_xml2_in_region};

use super::save::SaveObject;

/// `RAW32.SaveStream` (RAW32.cs 159–174), the loader
/// `TerrainModule.SaveToStream` (562–578) selects for a `.r32` member name:
/// one little-endian float per cell, Y outer and X inner — the order
/// [`Heightmap`] stores — each the cell's own bits, as `(float)map[x, y]`
/// writes them.
///
/// TB198, D180: the pin's gate is `SupportedHeight > MaxHeight` (566–571) and
/// `MaxHeight` is `(int)max + 1` (TerrainChannel.cs 174–186), so a region
/// whose highest cell reaches 4095 m fails `4096 > 4096` and the pin writes
/// the member with no bytes, which the load then meets as an
/// `EndOfStreamException` that aborts the whole read loop. Ferroan writes the
/// member regardless: these are the bytes the pin's own `RAW32.LoadStream`
/// reads back, which is the deviation D180 records. Every other region takes
/// the same bytes the pin writes, the gate passing for it.
pub fn terrain_body(map: &Heightmap) -> Vec<u8> {
    let mut body = Vec::with_capacity(map.cells().len() * 4);
    for value in map.cells() {
        body.extend_from_slice(&value.to_le_bytes());
    }
    body
}

/// `IPermissionsModule.PermissionClass` (IPermissionsModule.cs 32–41): which
/// set of permissions the user holds on the part.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PermissionClass {
    /// The owner, an administrator, or a friend with modify rights on a
    /// non-attachment (PermissionsModule.cs 912–922).
    Owner,
    /// A member of the part's group, on a non-attachment (925–926).
    Group,
    /// Everyone else, and every state an attachment answers (929).
    Everyone,
}

/// The permission answer `CanUserArchiveObject` takes from the scene's
/// `IPermissionsModule` (ArchiveWriteRequest.cs 231 and 369).
pub trait ArchivePermissions {
    /// `GetPermissionClass(user, part)` — the class one part answers for one
    /// user (PermissionsModule.cs 903–930).
    fn get_permission_class(&self, user: Uuid, part: &ObjectPart) -> PermissionClass;
}

/// `CanUserArchiveObject` (352–421): whether the estate owner may archive the
/// whole group under `filter_content`, the letters `C` and `T` asking for copy
/// and transfer on every part. No filter answers true (354–355), and neither
/// does a missing permissions module (357–358, "this shouldn't happen").
///
/// Per part, the class picks the mask (366–382): the owner's `BaseMask`, a
/// group member's `GroupMask | EveryoneMask`, everyone else's `EveryoneMask`.
/// Copy is that mask's Copy bit; Transfer is its Transfer bit, and for every
/// class but the owner's an Everyone-Copy also answers Transfer (384–393). A
/// part missing either letter the filter asks for omits the group (395–399,
/// 411–415) — unless the estate owner created the part, which is always
/// permitted (401–404).
pub fn can_archive_object(
    estate_owner: Uuid,
    group: &ObjectGroup,
    filter_content: Option<&str>,
    permissions: Option<&dyn ArchivePermissions>,
) -> bool {
    let Some(filter_content) = filter_content else {
        return true;
    };
    let Some(permissions) = permissions else {
        return true;
    };
    for part in &group.parts {
        let class = permissions.get_permission_class(estate_owner, part);
        let perm = match class {
            PermissionClass::Owner => part.base_mask,
            PermissionClass::Group => part.group_mask | part.everyone_mask,
            PermissionClass::Everyone => part.everyone_mask,
        };
        let can_copy = perm & PERM_COPY != 0;
        let mut can_transfer = perm & PERM_TRANSFER != 0;
        // Special case, 387–393: if Everyone can copy the object then this
        // implies it can also be transferred, for every class but the owner's.
        if class != PermissionClass::Owner {
            can_transfer |= part.everyone_mask & PERM_COPY != 0;
        }
        let mut part_permitted = true;
        if filter_content.contains('C') && !can_copy {
            part_permitted = false;
        }
        if filter_content.contains('T') && !can_transfer {
            part_permitted = false;
        }
        // 401–404: the estate owner's own creation is always archivable.
        // The pin compares `CreatorID` UUIDs; the stored field is the string
        // the serializer reads the id from.
        let creator = part_creator(&part.creator_id).0 == estate_owner;
        if creator {
            part_permitted = true;
        }
        if !part_permitted {
            return false;
        }
    }
    true
}

/// One group the archive filter sees: the group itself plus the three live
/// states `ArchiveOneRegion` (238) reads off the `SceneObjectGroup`. The
/// fourth, `IsTemporary` (518–529), is the root part's `TemporaryOnRez` flag
/// and [`ArchiveCandidate::is_temporary`] reads it from the group.
pub struct ArchiveCandidate<'a> {
    /// The group `Save` serializes when the filter keeps it.
    pub group: &'a ObjectGroup,
    /// `EntityBase.IsDeleted` (EntityBase.cs 90).
    pub is_deleted: bool,
    /// `SceneObjectGroup.IsAttachment` (315–330).
    pub is_attachment: bool,
    /// `SceneObjectGroup.inTransit` (828).
    pub in_transit: bool,
}

impl ArchiveCandidate<'_> {
    /// `SceneObjectGroup.IsTemporary` (518–529; the getter at 523–526 reads
    /// `RootPart.Flags` alone): the root part's `TemporaryOnRez` bit — a
    /// child part's does not make the group temporary.
    pub fn is_temporary(&self) -> bool {
        self.group
            .parts
            .first()
            .is_some_and(|root| root.flags & TEMPORARY_ON_REZ != 0)
    }
}

/// `ArchiveOneRegion`'s filter (232–251): the groups the archive holds, in the
/// order the entities came. A group that is deleted, an attachment, temporary
/// or in transit is skipped before any permission check (238); past that, a
/// group the estate owner may not archive is skipped when a filter is given
/// (240–248), [`can_archive_object`] answering true with no filter or no
/// permissions module (354–358).
///
/// `Save`'s object loop (619–627) skips `IsDeleted || inTransit` a second
/// time; that re-check cannot observe anything here: this filter already
/// dropped both states, and nothing between 251 and 619 changes them.
pub fn archivable<'a>(
    candidates: &'a [ArchiveCandidate<'a>],
    estate_owner: Uuid,
    filter_content: Option<&str>,
    permissions: Option<&dyn ArchivePermissions>,
) -> Vec<&'a ObjectGroup> {
    let mut kept = Vec::new();
    for candidate in candidates {
        if candidate.is_deleted
            || candidate.is_attachment
            || candidate.is_temporary()
            || candidate.in_transit
        {
            continue;
        }
        if can_archive_object(estate_owner, candidate.group, filter_content, permissions) {
            kept.push(candidate.group);
        }
    }
    kept
}

/// `Save`'s object member body (624): `SerializeGroupToXml2`, XML2 of the
/// group in its scene — the form Phase 2's object load already reads
/// ([`crate::xml::from_xml2`]). The `RegionHandle` element carries the part's,
/// which is the scene's handle assigned when the group was added
/// (SceneObjectGroup.cs 2381), so the caller supplies it and
/// [`crate::xml::to_xml2_in_region`] writes it; every other field is the
/// serializer P2.S1 already matches against the pin byte for byte.
pub fn object_body(group: &ObjectGroup, region_handle: u64) -> String {
    to_xml2_in_region(group, region_handle)
}

/// `ArchiveHelpers.CreateObjectPath`'s three inputs (ArchiveHelpers.cs
/// 47–50): `sog.Name` is the root part's name (SceneObjectGroup.cs 592–599),
/// `sog.UUID` the root part's (2033–2036), and `sog.AbsolutePosition` the
/// root part's `GroupPosition` (929–935). The group is a single part in every
/// archive the save writes here; a linkset names its member by its root, as
/// the pin does. `None` for a group with no parts, which the serializer would
/// write as an empty document and `Save` never reaches.
pub fn save_object(group: &ObjectGroup) -> Option<SaveObject> {
    let root = group.parts.first()?;
    Some(SaveObject {
        name: root.name.clone(),
        id: root.uuid,
        position: root.group_position,
    })
}

#[cfg(test)]
mod tests {
    use std::io::Read;
    use std::path::Path;

    use sha2::{Digest, Sha256};

    use super::*;
    use crate::oar::save::{MemberKind, OBJECTS_PATH, SaveRegion, object_path, save_oar_to_file};
    use crate::oar::save_console::SaveOarParse;
    use crate::xml::{blank_part, from_xml2};

    /// The Q676 fixture, whose pin must be the one REFERENCES.md records.
    fn document() -> serde_json::Value {
        let doc: serde_json::Value =
            serde_json::from_str(include_str!("../../../../fixtures/oar-save/save.json")).unwrap();
        let references = std::fs::read_to_string(
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../../docs/REFERENCES.md"),
        )
        .unwrap();
        let pin = doc["pin"].as_str().unwrap();
        assert!(
            references.contains(&format!("`{pin}`")),
            "{pin} missing from REFERENCES.md"
        );
        doc
    }

    fn digest(body: &[u8]) -> String {
        Sha256::digest(body)
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect()
    }

    fn uuid(text: &serde_json::Value) -> Uuid {
        Uuid::parse_str(text.as_str().unwrap()).unwrap()
    }

    fn bits(text: &serde_json::Value) -> u32 {
        u32::from_str_radix(text.as_str().unwrap(), 16).unwrap()
    }

    /// The recorded terrain as a [`Heightmap`]: the constant everywhere, the
    /// overrides at their cells, `y * width + x` as the fixture indexes them.
    fn heightmap(terrain: &serde_json::Value) -> Heightmap {
        let width = terrain["width"].as_u64().unwrap() as i32;
        let constant = f32::from_bits(bits(&terrain["constant_bits"]));
        let mut cells = vec![constant; (width as usize) * (width as usize)];
        for override_cell in terrain["overrides"].as_array().unwrap() {
            let x = override_cell[0].as_u64().unwrap() as usize;
            let y = override_cell[1].as_u64().unwrap() as usize;
            cells[y * width as usize + x] = f32::from_bits(bits(&override_cell[2]));
        }
        Heightmap::from_cells(width, width, cells)
    }

    /// One recorded entity as a one-part group: the ids, positions, masks,
    /// creator and root flags the recording carries. The mask arithmetic and
    /// the member name read nothing else.
    fn recorded_group(entity: &serde_json::Value) -> ObjectGroup {
        let mut part = blank_part();
        part.uuid = uuid(&entity["id"]);
        part.name = entity["name"].as_str().unwrap().to_owned();
        let position = entity["position"].as_array().unwrap();
        part.group_position = [
            position[0].as_f64().unwrap() as f32,
            position[1].as_f64().unwrap() as f32,
            position[2].as_f64().unwrap() as f32,
        ];
        part.flags = entity["root_flags"].as_u64().unwrap() as u32;
        if let Some(owner) = entity.get("owner") {
            part.owner_id = uuid(owner);
        }
        if let Some(group) = entity.get("group_id") {
            part.group_id = uuid(group);
        }
        if let Some(creator) = entity.get("creator") {
            part.creator_id = creator.as_str().unwrap().to_owned();
        }
        if let Some(mask) = entity.get("base_mask") {
            part.base_mask = mask.as_u64().unwrap() as u32;
        }
        if let Some(mask) = entity.get("group_mask") {
            part.group_mask = mask.as_u64().unwrap() as u32;
        }
        if let Some(mask) = entity.get("everyone_mask") {
            part.everyone_mask = mask.as_u64().unwrap() as u32;
        }
        ObjectGroup {
            from_item_id: Uuid::nil(),
            rez_parameter: None,
            parts: vec![part],
        }
    }

    /// The member paths of one recorded save, the `objects/` ones in order.
    fn recorded_object_paths(members: &serde_json::Value) -> Vec<String> {
        members["members"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|member| member["path"].as_str().unwrap().starts_with(OBJECTS_PATH))
            .map(|member| member["path"].as_str().unwrap().to_owned())
            .collect()
    }

    /// The kept groups' member paths, as [`save_object`] and `object_path`
    /// name them.
    fn kept_paths(kept: &[&ObjectGroup]) -> Vec<String> {
        kept.iter()
            .map(|group| {
                let object = save_object(group).unwrap();
                object_path(&object.name, object.id, object.position)
            })
            .collect()
    }

    /// The classes the pin's `DefaultPermissionsModule` answered, keyed by the
    /// part each was asked about.
    struct RecordedClasses(std::collections::HashMap<Uuid, PermissionClass>);

    impl ArchivePermissions for RecordedClasses {
        fn get_permission_class(&self, _user: Uuid, part: &ObjectPart) -> PermissionClass {
            *self
                .0
                .get(&part.uuid)
                .expect("every part has a recorded class")
        }
    }

    fn class_of(name: &str) -> PermissionClass {
        match name {
            "Owner" => PermissionClass::Owner,
            "Group" => PermissionClass::Group,
            "Everyone" => PermissionClass::Everyone,
            other => panic!("unrecorded class {other}"),
        }
    }

    /// `the_terrain_member_is_what_the_pinned_writer_wrote`: the recording's
    /// terrain input encoded the way `RAW32.SaveStream` writes, against the
    /// member the pin's own writer produced — its byte count, its SHA-256 and
    /// the cells the recording names, at `y * width + x`.
    #[test]
    fn the_terrain_member_is_what_the_pinned_writer_wrote() {
        let doc = document();
        let bodies = &doc["bodies"];
        let map = heightmap(&bodies["terrain"]);
        let body = terrain_body(&map);
        let member = bodies["save"]["members"]
            .as_array()
            .unwrap()
            .iter()
            .find(|member| member["path"].as_str() == Some("terrains/SaveOar.r32"))
            .expect("the recorded save holds a terrain member");
        assert_eq!(body.len(), member["bytes"].as_u64().unwrap() as usize);
        assert_eq!(digest(&body), member["digest"].as_str().unwrap());
        for cell in member["cells"].as_array().unwrap() {
            let index = cell["index"].as_u64().unwrap() as usize;
            let value =
                f32::from_bits(u32::from_str_radix(cell["bits"].as_str().unwrap(), 16).unwrap());
            assert_eq!(
                f32::from_bits(u32::from_le_bytes([
                    body[index * 4],
                    body[index * 4 + 1],
                    body[index * 4 + 2],
                    body[index * 4 + 3],
                ])),
                value,
                "cell {index}"
            );
        }
        // The named cells are the overrides' and the region's corners, so a
        // transposed encoder cannot pass on the digest alone: (3,4) and (4,3)
        // carry different heights, and the corners are only equal under a
        // transpose when the constant is symmetric about both axes.
        let recorded = member["cells"].as_array().unwrap();
        assert!(recorded.len() >= 10, "the recording names its cells");
    }

    /// `the_object_member_is_the_pinned_xml_and_phase_2_reads_it`: the Phase 2
    /// object reader loads the XML the pin wrote, and the serializer writes it
    /// back byte for byte with the recorded region handle — the one id the
    /// reader does not keep (`xml_read.rs` skips `RegionHandle`), supplied
    /// where the writer mints it.
    #[test]
    fn the_object_member_is_the_pinned_xml_and_phase_2_reads_it() {
        let doc = document();
        let bodies = &doc["bodies"];
        let member = bodies["save"]["members"]
            .as_array()
            .unwrap()
            .iter()
            .find(|member| member["path"].as_str().unwrap().starts_with("objects/"))
            .expect("the recorded save holds the object member");
        let text = member["text"].as_str().unwrap();
        let group = from_xml2(text).expect("Phase 2's object reader loads the pin's XML");
        let handle: u64 = bodies["region_handle"].as_str().unwrap().parse().unwrap();
        assert_eq!(object_body(&group, handle), text);
        // The member's name comes from the group the XML describes.
        let object = save_object(&group).unwrap();
        assert_eq!(
            object_path(&object.name, object.id, object.position),
            member["path"].as_str().unwrap()
        );
        // And the handle is the scene's, not zero: the recorded element and
        // the recorded region handle are the same value.
        assert!(text.contains(&format!("<RegionHandle>{handle}</RegionHandle>")));
    }

    /// `a_save_writes_the_recorded_object_and_terrain_members`: the whole
    /// archive through [`crate::oar::save::save_oar`] — the production entry
    /// point — with the two bodies this module builds, read back out of the
    /// gzip container and compared with the recording member for member.
    #[test]
    fn a_save_writes_the_recorded_object_and_terrain_members() {
        let doc = document();
        let bodies = &doc["bodies"];
        let scene_block = &doc["scene"];
        let stamp = doc["stamp"].as_str().unwrap().parse::<i64>().unwrap();
        let options = match crate::oar::save_console::parse_save_oar(&["save", "oar", "--noassets"])
        {
            SaveOarParse::Ready(options) => options,
            other => panic!("the line did not parse: {other:?}"),
        };

        let map = heightmap(&bodies["terrain"]);
        let handle: u64 = bodies["region_handle"].as_str().unwrap().parse().unwrap();
        let text = bodies["save"]["members"]
            .as_array()
            .unwrap()
            .iter()
            .find(|member| member["path"].as_str().unwrap().starts_with("objects/"))
            .unwrap()["text"]
            .as_str()
            .unwrap();
        let group = from_xml2(text).unwrap();

        let region = SaveRegion {
            id: uuid(&scene_block["id"]),
            name: scene_block["name"].as_str().unwrap().to_owned(),
            loc_x: scene_block["loc_x"].as_u64().unwrap() as u32,
            loc_y: scene_block["loc_y"].as_u64().unwrap() as u32,
            size_x: scene_block["size_x"].as_u64().unwrap() as u32,
            size_y: scene_block["size_y"].as_u64().unwrap() as u32,
            parcels: doc["parcels"]
                .as_array()
                .unwrap()
                .iter()
                .map(uuid)
                .collect(),
            objects: vec![save_object(&group).unwrap()],
        };

        let dir = ferroan_testkit::TempDir::new("ferroan-oar-save-bodies");
        let archive = dir.path().join("region.oar");
        let report = save_oar_to_file(
            archive.to_str().unwrap(),
            &options,
            std::slice::from_ref(&region),
            stamp,
            |member| match member.kind {
                MemberKind::Terrain => Some(terrain_body(&map)),
                MemberKind::Object => Some(object_body(&group, handle).into_bytes()),
                _ => None,
            },
        )
        .unwrap();

        // The plan is the recording's whole member list — the pin's layout,
        // settings and landdata included — and the written members are that
        // list less the `settings/` and `landdata/` members: the pin wrote
        // their bodies and P5.66 owns them, so this save answers `None` for
        // them and the writer skips them (Q676's rule).
        let all_recorded: Vec<String> = bodies["save"]["members"]
            .as_array()
            .unwrap()
            .iter()
            .map(|member| member["path"].as_str().unwrap().to_owned())
            .collect();
        let planned: Vec<&str> = report.plan.iter().map(|m| m.path.as_str()).collect();
        assert_eq!(planned, all_recorded);
        let recorded: Vec<String> = all_recorded
            .iter()
            .filter(|path| {
                !path.starts_with(crate::oar::save::SETTINGS_PATH)
                    && !path.starts_with(crate::oar::save::LANDDATA_PATH)
            })
            .cloned()
            .collect();
        let written: Vec<&str> = report.written.iter().map(|m| m.path.as_str()).collect();
        assert_eq!(written, recorded);
        assert_eq!(
            recorded.len(),
            all_recorded.len() - 3,
            "three members skipped"
        );

        let bytes = std::fs::read(&archive).unwrap();
        let mut raw = Vec::new();
        flate2::read::MultiGzDecoder::new(bytes.as_slice())
            .read_to_end(&mut raw)
            .unwrap();
        let members = tar_members(&raw);
        for recorded_member in bodies["save"]["members"].as_array().unwrap() {
            let path = recorded_member["path"].as_str().unwrap();
            // Only the members this row's bodies carry: settings and landdata
            // are recorded path-and-kind, and the archive does not hold them.
            if recorded_member.get("text").is_none() && recorded_member.get("bytes").is_none() {
                continue;
            }
            let (_, body) = members
                .iter()
                .find(|(name, _)| name == path)
                .unwrap_or_else(|| panic!("the archive holds {path}"));
            if let Some(text) = recorded_member.get("text").and_then(|t| t.as_str()) {
                assert_eq!(std::str::from_utf8(body).unwrap(), text, "{path}");
            }
            if let Some(bytes) = recorded_member.get("bytes").and_then(|b| b.as_u64()) {
                assert_eq!(body.len() as u64, bytes, "{path} bytes");
                assert_eq!(
                    digest(body),
                    recorded_member["digest"].as_str().unwrap(),
                    "{path}"
                );
            }
        }
        // The control file is the recorded one: the tar's `archive.xml`
        // against the recording's own `control` text, stamp and all — the
        // report's copy is the writer's output, so comparing the tar to the
        // report alone proves only that they agree with each other.
        let control = members
            .iter()
            .find(|(name, _)| name == "archive.xml")
            .unwrap();
        let control_text = std::str::from_utf8(&control.1).unwrap();
        let recorded_control = bodies["save"]["members"]
            .as_array()
            .unwrap()
            .iter()
            .find(|member| member["path"].as_str().unwrap() == "archive.xml")
            .unwrap()["control"]
            .as_str()
            .unwrap();
        assert_eq!(control_text, recorded_control, "the recorded control");
        assert_eq!(control_text, report.control_file, "the report's copy");
    }

    /// `the_recorded_filters_omit_what_the_pin_omits`: the five marks and the
    /// unmarked prim, filtered the way `ArchiveOneRegion` filters, against the
    /// member list the pin's writer produced — only the unmarked ones are
    /// held.
    #[test]
    fn the_recorded_filters_omit_what_the_pin_omits() {
        let doc = document();
        let filters = &doc["filters"];
        assert_eq!(filters["save"]["thrown"], serde_json::Value::Null);

        // BoxPart1 went in before the filter prims and carries no mark; its
        // state is the snapshot's first entity.
        let mut entities = vec![recorded_group(&doc["perms"]["entities"][0])];
        let mut marks = vec![(false, false, false)];
        for prim in filters["prims"].as_array().unwrap() {
            entities.push(recorded_group(prim));
            marks.push((
                prim["is_attachment"].as_bool().unwrap(),
                prim["in_transit"].as_bool().unwrap(),
                prim["is_deleted"].as_bool().unwrap(),
            ));
        }
        let candidates: Vec<ArchiveCandidate<'_>> = entities
            .iter()
            .zip(&marks)
            .map(|(group, (attachment, transit, deleted))| ArchiveCandidate {
                group,
                is_deleted: *deleted,
                is_attachment: *attachment,
                in_transit: *transit,
            })
            .collect();
        let kept = archivable(&candidates, Uuid::nil(), None, None);
        assert_eq!(
            kept_paths(&kept),
            recorded_object_paths(&filters["save"]),
            "the kept members are the pin's"
        );
        // Every mark omits on its own: the four marked prims are absent and
        // the two unmarked are present, which no single-mark filter would
        // answer the same.
        assert_eq!(kept.len(), 2);
    }

    /// `a_child_part_carrying_the_bit_does_not_make_the_group_temporary`:
    /// `SceneObjectGroup.IsTemporary` (SceneObjectGroup.cs 523–526) reads
    /// `RootPart.Flags` alone, so a child part's `TemporaryOnRez` bit does
    /// not make the group temporary — the pin keeps such a linkset and so
    /// does the port. Every marked prim in the recording is a single-part
    /// group, which is why this case is in memory: it pins the root-only
    /// reading against the mutant that scans every part — and against the
    /// one that never looks, which the filters recording already kills. The
    /// review round that asked for a linkset recording claimed a divergence
    /// the getter's source refutes; this is the coverage the claim named.
    #[test]
    fn a_child_part_carrying_the_bit_does_not_make_the_group_temporary() {
        let mut root = blank_part();
        root.uuid = Uuid::from_u128(0x678_0001);
        let mut child = blank_part();
        child.uuid = Uuid::from_u128(0x678_0002);
        child.flags = TEMPORARY_ON_REZ;
        let child_bit = ObjectGroup {
            from_item_id: Uuid::nil(),
            rez_parameter: None,
            parts: vec![root, child],
        };
        let mut marked_root = blank_part();
        marked_root.uuid = Uuid::from_u128(0x678_0003);
        marked_root.flags = TEMPORARY_ON_REZ;
        let mut plain_child = blank_part();
        plain_child.uuid = Uuid::from_u128(0x678_0004);
        let root_bit = ObjectGroup {
            from_item_id: Uuid::nil(),
            rez_parameter: None,
            parts: vec![marked_root, plain_child],
        };
        let candidates = [
            ArchiveCandidate {
                group: &child_bit,
                is_deleted: false,
                is_attachment: false,
                in_transit: false,
            },
            ArchiveCandidate {
                group: &root_bit,
                is_deleted: false,
                is_attachment: false,
                in_transit: false,
            },
        ];
        let kept = archivable(&candidates, Uuid::nil(), None, None);
        assert_eq!(
            kept.len(),
            1,
            "the child's bit does not omit, the root's does"
        );
        assert_eq!(kept[0].parts[0].uuid, Uuid::from_u128(0x678_0001));
    }

    /// `every_part_must_pass_for_the_group_to_survive`: `CanUserArchiveObject`
    /// (ArchiveWriteRequest.cs 352–421) walks every part of the group and
    /// omits the group when any one part fails the filter — "If any part
    /// can't be exported then the entire SOG can't be exported", the creator
    /// exemption answering per part and the loop breaking on the first
    /// failure. Every recorded group is a single-part box, so the loop's
    /// shape is pinned here in memory against that reading: one failing part
    /// omits whether it is the root's or the child's, and an all-passing
    /// group survives. The failing part fails T alone — its BaseMask carries
    /// Copy — so a check that reads only C, or only the root, or only the
    /// last part, answers differently on at least one of the three.
    #[test]
    fn every_part_must_pass_for_the_group_to_survive() {
        let estate_owner = Uuid::from_u128(0x678_0020);
        let creator = Uuid::from_u128(0x678_0021).to_string();
        let both = PERM_COPY | PERM_TRANSFER;
        let part = |tail: u128, mask: u32| {
            let mut part = blank_part();
            part.uuid = Uuid::from_u128(tail);
            part.base_mask = mask;
            part.creator_id = creator.clone();
            part
        };
        let classes = RecordedClasses(
            [
                0x678_0001u128,
                0x678_0002,
                0x678_0003,
                0x678_0004,
                0x678_0005,
                0x678_0006,
            ]
            .iter()
            .map(|tail| (Uuid::from_u128(*tail), PermissionClass::Owner))
            .collect(),
        );
        let root_fails = ObjectGroup {
            from_item_id: Uuid::nil(),
            rez_parameter: None,
            parts: vec![part(0x678_0001, PERM_COPY), part(0x678_0002, both)],
        };
        assert!(
            !can_archive_object(estate_owner, &root_fails, Some("CT"), Some(&classes)),
            "the root's failed T omits the group"
        );
        let child_fails = ObjectGroup {
            from_item_id: Uuid::nil(),
            rez_parameter: None,
            parts: vec![part(0x678_0003, both), part(0x678_0004, PERM_COPY)],
        };
        assert!(
            !can_archive_object(estate_owner, &child_fails, Some("CT"), Some(&classes)),
            "the child's failed T omits the group"
        );
        let all_pass = ObjectGroup {
            from_item_id: Uuid::nil(),
            rez_parameter: None,
            parts: vec![part(0x678_0005, both), part(0x678_0006, both)],
        };
        assert!(
            can_archive_object(estate_owner, &all_pass, Some("CT"), Some(&classes)),
            "an all-passing group survives the loop"
        );
    }

    /// `a_missing_permissions_module_answers_permitted`: `CanUserArchiveObject`
    /// answers true for a missing permissions module — the pin's "this
    /// shouldn't happen" (ArchiveWriteRequest.cs 357–358) — before it reads a
    /// single mask, even under a filter that the masks would fail. Every
    /// recorded save runs with a module present, so this second guard is
    /// pinned in memory.
    #[test]
    fn a_missing_permissions_module_answers_permitted() {
        let mut part = blank_part();
        part.base_mask = 0; // C and T would both fail were a mask read
        let group = ObjectGroup {
            from_item_id: Uuid::nil(),
            rez_parameter: None,
            parts: vec![part],
        };
        assert!(
            can_archive_object(Uuid::nil(), &group, Some("CT"), None),
            "the missing-module guard answers before any mask is read"
        );
    }

    /// `the_recorded_perm_cases_answer_what_the_pin_answered`: every entity in
    /// the scene with the class the pin's own permissions module answered for
    /// it, under each recorded `--perm` value, against the member list the
    /// pin's writer produced for that value. The replay first pins that the
    /// recording really answers Group for the fixture's two members: a
    /// regeneration in which the proxy silently stopped answering would leave
    /// both sides green with the Group branch unmeasured.
    #[test]
    fn the_recorded_perm_cases_answer_what_the_pin_answered() {
        let doc = document();
        let perms = &doc["perms"];
        let estate_owner = uuid(&perms["estate_owner"]);
        let entities = perms["entities"].as_array().unwrap();
        let groups: Vec<ObjectGroup> = entities.iter().map(recorded_group).collect();
        let classes = RecordedClasses(
            entities
                .iter()
                .map(|entity| {
                    (
                        uuid(&entity["id"]),
                        class_of(entity["permission_class"].as_str().unwrap()),
                    )
                })
                .collect(),
        );
        // The recording must actually exercise the Group branch: the two
        // entities carrying the fixture's group answer Group, and no entity
        // without it does. A regeneration in which the oracle's membership
        // proxy stopped answering would degrade every class to Everyone and
        // leave both sides of the replay green with the branch unmeasured,
        // so this drift tripwire pins the membership the pin's
        // `IsGroupMember` (PermissionsModule.cs 530–543) read.
        let perm_group = uuid(&perms["perm_group"]);
        let mut group_answers = 0;
        for entity in entities {
            let carries = uuid(&entity["group_id"]) == perm_group;
            let answers_group = entity["permission_class"].as_str().unwrap() == "Group";
            assert_eq!(
                answers_group, carries,
                "the Group answers track the fixture's group membership"
            );
            group_answers += u32::from(answers_group);
        }
        assert_eq!(group_answers, 2, "two entities answer Group");
        let candidates: Vec<ArchiveCandidate<'_>> = groups
            .iter()
            .zip(entities)
            .map(|(group, entity)| ArchiveCandidate {
                group,
                is_deleted: entity["is_deleted"].as_bool().unwrap(),
                is_attachment: entity["is_attachment"].as_bool().unwrap(),
                in_transit: entity["in_transit"].as_bool().unwrap(),
            })
            .collect();

        for save in perms["saves"].as_array().unwrap() {
            assert_eq!(save["thrown"], serde_json::Value::Null);
            let args: Vec<String> = save["args"]
                .as_array()
                .unwrap()
                .iter()
                .map(|arg| arg.as_str().unwrap().to_owned())
                .collect();
            let filter = args
                .iter()
                .find_map(|arg| arg.strip_prefix("--perm="))
                .map(str::to_owned);
            let permissions: Option<&dyn ArchivePermissions> = if filter.is_some() {
                Some(&classes)
            } else {
                None
            };
            let kept = archivable(&candidates, estate_owner, filter.as_deref(), permissions);
            assert_eq!(
                kept_paths(&kept),
                recorded_object_paths(save),
                "{}",
                save["name"]
            );
        }
        // The three letter answers differ from one another — `CT` keeps the
        // most and `T` the least of the three — so a port that dropped the
        // filter, the creator case or the Everyone-Copy transfer case cannot
        // answer all three. `full` and `none` carry no letter and keep the
        // same set, which the comparison above already checked against the
        // recording.
        let answer_of = |want: &str| -> Vec<String> {
            perms["saves"]
                .as_array()
                .unwrap()
                .iter()
                .find(|save| save["name"].as_str().unwrap() == want)
                .map(recorded_object_paths)
                .unwrap()
        };
        let ct = answer_of("perm-CT");
        let c = answer_of("perm-C");
        let t = answer_of("perm-T");
        assert_ne!(ct, c);
        assert_ne!(ct, t);
        assert_ne!(c, t);
        // CT asks for both letters, so everything it keeps also passes each
        // single-letter answer; the pin's sets show both inclusions.
        assert!(ct.iter().all(|path| c.contains(path)));
        assert!(ct.iter().all(|path| t.contains(path)));
    }

    /// `a_tall_terrain_member_is_written_where_the_pin_wrote_nothing`: TB198
    /// and D180. The recording's 4095 m cell makes the pin write a zero-byte
    /// member; Ferroan writes the member, its own decoder reads it back to the
    /// same cells, and the pin's gate arithmetic is shown to fail on it.
    #[test]
    fn a_tall_terrain_member_is_written_where_the_pin_wrote_nothing() {
        let doc = document();
        let tall = &doc["tall"];
        let map = heightmap(&tall["terrain"]);
        let body = terrain_body(&map);

        // The pin's side of the record: the member exists, empty, and the
        // archive still completes.
        let member = tall["save"]["members"]
            .as_array()
            .unwrap()
            .iter()
            .find(|member| member["path"].as_str().unwrap().starts_with("terrains/"))
            .unwrap();
        assert_eq!(
            member["bytes"].as_u64().unwrap(),
            0,
            "the pin wrote no bytes"
        );
        assert_eq!(tall["save"]["thrown"], serde_json::Value::Null);

        // The gate: `MaxHeight` is `(int)max + 1` and `SupportedHeight` is
        // 4096, so `4096 > MaxHeight` is false at 4095 m.
        let max = map
            .cells()
            .iter()
            .fold(f32::MIN, |acc, cell| if *cell > acc { *cell } else { acc });
        assert_eq!(max.to_bits(), bits(&tall["terrain"]["overrides"][0][2]));
        assert!((max as i32) + 1 >= 4096, "the pin's gate fails at this max");

        // Ferroan's side: the full member, the override cell at its bits, and
        // this crate's own RAW32 reader decoding it to the same cells — the
        // member is well-formed, and D180's evidence run below loads it
        // through the pin's loader.
        assert_eq!(body.len(), 256 * 256 * 4);
        let index = (4 * 256 + 3) * 4;
        assert_eq!(
            u32::from_le_bytes([
                body[index],
                body[index + 1],
                body[index + 2],
                body[index + 3]
            ]),
            bits(&tall["terrain"]["overrides"][0][2])
        );
        let decoded = crate::raw32::load_raw32(&body).unwrap();
        assert_eq!(decoded.cells(), map.cells());
    }

    /// `pin_loads_the_member_ferroan_wrote`: the D180 evidence. Gated on
    /// `FERROAN_OAR_SAVE_LOAD=1` with `FERROAN_OAR_SAVE_ORACLE` naming the
    /// built `OarSaveOracle.dll`, which `cargo xtask oar-save verify` runs
    /// after the fixture check: the tall archive Ferroan wrote through
    /// `save_oar` above, loaded through the pin's own `RAW32.LoadStream` —
    /// the call TB198 records a zero-byte member throwing
    /// `EndOfStreamException` in — with every cell answered as its float
    /// bits. RAW32.cs, TerrainModule.cs, TerrainChannel.cs and
    /// ArchiveReadRequest.cs are byte-identical at Pin9 `41f18f983b` and
    /// Pin10 `7dbaf74dd6`, so this is the load the row's "a member Pin9 can
    /// load" names (docs/found/Q678.md carries the blob ids).
    #[test]
    fn pin_loads_the_member_ferroan_wrote() {
        if std::env::var("FERROAN_OAR_SAVE_LOAD").ok().as_deref() != Some("1") {
            eprintln!("oar-save load proof skipped: set FERROAN_OAR_SAVE_LOAD=1");
            return;
        }
        let dll = std::env::var("FERROAN_OAR_SAVE_ORACLE").unwrap();
        let doc = document();
        let tall = &doc["tall"];
        let stamp = doc["stamp"].as_str().unwrap().parse::<i64>().unwrap();
        let options = match crate::oar::save_console::parse_save_oar(&["save", "oar", "--noassets"])
        {
            SaveOarParse::Ready(options) => options,
            other => panic!("the line did not parse: {other:?}"),
        };
        let scene_block = &doc["scene"];
        let region = SaveRegion {
            id: uuid(&scene_block["id"]),
            name: scene_block["name"].as_str().unwrap().to_owned(),
            loc_x: scene_block["loc_x"].as_u64().unwrap() as u32,
            loc_y: scene_block["loc_y"].as_u64().unwrap() as u32,
            size_x: scene_block["size_x"].as_u64().unwrap() as u32,
            size_y: scene_block["size_y"].as_u64().unwrap() as u32,
            parcels: Vec::new(),
            objects: Vec::new(),
        };
        let map = heightmap(&tall["terrain"]);

        let dir = ferroan_testkit::TempDir::new("ferroan-oar-load");
        let archive = dir.path().join("region.oar");
        save_oar_to_file(
            archive.to_str().unwrap(),
            &options,
            &[region],
            stamp,
            |member| match member.kind {
                MemberKind::Terrain => Some(terrain_body(&map)),
                _ => None,
            },
        )
        .unwrap();

        // Sentinel for the xtask runner: this test passed the env gate and
        // wrote the archive, so the proof below ran and not the skip path.
        // `cargo test` exits 0 when its filter matches no test and the skip
        // path also passes, so `oar-save verify` fails without this line.
        println!("oar-save load proof: running the pin's RAW32.LoadStream");

        let output = std::process::Command::new("dotnet")
            .arg(&dll)
            .args([
                "load-terrain",
                archive.to_str().unwrap(),
                "--revision",
                doc["pin"].as_str().unwrap(),
            ])
            .env("MSBUILDDISABLENODEREUSE", "1")
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        let dump: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
        assert_eq!(
            dump["loaded"],
            serde_json::Value::Bool(true),
            "{}",
            dump["error"]
        );
        assert_eq!(dump["member"].as_str().unwrap(), "terrains/SaveOar.r32");
        assert_eq!(dump["bytes"].as_u64().unwrap(), (256 * 256 * 4) as u64);
        assert_eq!(dump["width"].as_u64().unwrap(), 256);
        assert_eq!(dump["height"].as_u64().unwrap(), 256);
        let written: Vec<u64> = map
            .cells()
            .iter()
            .map(|cell| u64::from(cell.to_bits()))
            .collect();
        let loaded: Vec<u64> = dump["cells"]
            .as_array()
            .unwrap()
            .iter()
            .map(|cell| cell.as_u64().unwrap())
            .collect();
        assert_eq!(
            loaded, written,
            "the pin's loader reads every cell Ferroan wrote, the 4095 m one included"
        );
    }

    /// The uncompressed tar members of an archive, name and body.
    fn tar_members(raw: &[u8]) -> Vec<(String, Vec<u8>)> {
        let mut members = Vec::new();
        let mut offset = 0usize;
        while offset + 512 <= raw.len() {
            let header = &raw[offset..offset + 512];
            if header.iter().all(|byte| *byte == 0) {
                break;
            }
            let end = header[..100]
                .iter()
                .position(|byte| *byte == 0)
                .unwrap_or(100);
            let name = String::from_utf8_lossy(&header[..end]).into_owned();
            let size =
                usize::from_str_radix(std::str::from_utf8(&header[124..135]).unwrap().trim(), 8)
                    .unwrap();
            offset += 512;
            members.push((name, raw[offset..offset + size].to_vec()));
            offset += size.div_ceil(512) * 512;
        }
        members
    }
}
