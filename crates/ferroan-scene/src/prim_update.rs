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
// Ported from LLClientView.cs (CreatePrimUpdateBlock), LLUDPZeroEncoder.cs, SceneObjectPart.cs,
// SceneObjectGroup.Inventory.cs, SceneObjectPartInventory.cs and PermissionsModule.cs at Tranquillity
// c401bceecd1684832ae8ba86a31b5ee01a4ded7b, and OSUTF8.cs / UtilsConversions.cs
// at libopenmetaverse a3596616c1c8cf23d2cfb9c71e0b0b4dd36d7d6b.

//! Initial full ObjectUpdate block for a restored world prim.

use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

pub use crate::client_flags::LinksetPermissions as LinksetUpdateFlags;
use crate::client_flags::{PartPermissions, ViewerPermissions};
use ferroan_diag::{Action, Hit, Kind, OBJECT_UPDATE_FIELD};
use ferroan_protocol::{Writer, msgs::object_update::ObjectData};

use crate::{ObjectPart, xml::shape_update_extras};

/// A store value that cannot fit its LLUDP length prefix.
#[derive(Debug, PartialEq, Eq, thiserror::Error)]
#[error("prim {field} uses {length} bytes (wire maximum {maximum})")]
pub struct PrimUpdateError {
    pub field: &'static str,
    pub length: usize,
    pub maximum: usize,
}

const GRASS: u8 = 95;
const NEW_TREE: u8 = 111;
const TREE: u8 = 255;

/// `PrimFlags.CreateSelected`. Sent once, and only to the owner.
const CREATE_SELECTED: u32 = 2;

/// Restore once per part. Recipients share the IDs, payload and cache revision.
pub struct StoredPrimUpdate {
    block: ObjectData,
    permissions: PartPermissions,
    /// The owner consumes this on the first full block. A restored part leaves it clear.
    create_selected: AtomicBool,
    /// Built when the region cache is on. The dispatcher sends it only for a
    /// cachable group.
    compressed: Option<Vec<u8>>,
    /// The full block was refused. A compressed payload may still be sent.
    full_error: Option<PrimUpdateError>,
}

impl StoredPrimUpdate {
    /// The frame supplies this part's local ID and its root's local ID.
    /// `compress` follows `[ClientStack.LindenUDP] SupportViewerObjectsCache`.
    /// The full path still refuses texture animation, particles and extra
    /// parameters past 255 bytes. The compressed path keeps only the u16
    /// texture-entry and texture-animation limits, so a part that fails the
    /// full block for those three fields is still returned when `compress` is set.
    /// Callers that pass `compress` for a part they will send compressed also
    /// skip the full-block refusal: the part is delivered.
    ///
    /// `is_attachment` is `SceneObjectGroup.IsAttachment` (`m_isAttachment`,
    /// `SceneObjectGroup.cs` 319–331) for the group this part belongs to. It
    /// reaches the permission word: `GetObjectPermissions` returns 0 for a
    /// group that is not the viewer's when `group.IsAttachment`
    /// (`PermissionsModule.cs` 961 and 1014, inside `GetPermissionClass` 903),
    /// so a worn group's flags are not the ones a stored world prim gets. The
    /// caller reads it from the scene; this function has no scene access
    /// (Q571a).
    pub fn from_store(
        part: &ObjectPart,
        linkset: &LinksetUpdateFlags,
        local_id: u32,
        root_local_id: u32,
        compress: bool,
        is_attachment: bool,
    ) -> Result<Self, PrimUpdateError> {
        Self::from_stored_part(
            part,
            linkset,
            local_id,
            root_local_id,
            compress,
            compress,
            is_attachment,
        )
    }

    /// `deliver_compressed` is set when this part leaves as
    /// `ObjectUpdateCompressed`. The full-block size limits still mark
    /// `sends_full` false, and they record a refusal only when the full block
    /// is the one that would be sent.
    pub(crate) fn from_stored_part(
        part: &ObjectPart,
        linkset: &LinksetUpdateFlags,
        local_id: u32,
        root_local_id: u32,
        compress: bool,
        deliver_compressed: bool,
        is_attachment: bool,
    ) -> Result<Self, PrimUpdateError> {
        let shape = &part.shape;
        let is_root = part.uuid == linkset.root;
        let vegetation = matches!(shape.pcode, GRASS | NEW_TREE | TREE);
        let mut motion = Writer::new();
        motion.vec3(
            if is_root {
                part.group_position
            } else {
                part.offset
            }
            .into(),
        );
        if vegetation {
            motion.buf.resize(36, 0); // position, velocity and acceleration
            if shape.pcode != GRASS {
                motion.quat(glam::Quat::from_array(part.rotation));
            }
            motion.buf.resize(60, 0);
        } else {
            motion.vec3(part.velocity.into());
            motion.vec3(part.acceleration.into());
            motion.quat(glam::Quat::from_array(part.rotation));
            motion.vec3(part.angular_velocity.into());
        }

        let mut flags = part.flags & !0x2; // restored prims are never CreateSelected
        if is_root {
            flags &= !0x40; // Scene.LoadPrimsFromStorage clears Scripted on the root
        }
        if part.items.is_empty() {
            flags |= 0x800; // InventoryEmpty
        }
        let mut block = ObjectData {
            id: local_id,
            full_id: part.uuid,
            crc: restored_crc(part.pseudo_crc, is_root && linkset.effective_owner != 0),
            state: shape.state,
            p_code: shape.pcode,
            scale: shape.scale.into(),
            object_data: motion.buf,
            parent_id: if is_root { 0 } else { root_local_id },
            update_flags: flags,
            text_color: vec![0; 4],
            ..Default::default()
        };
        let parent = if is_root { 0 } else { root_local_id };
        let compressed = if compress {
            if !vegetation {
                // Texture entry and texture animation use a u16 prefix. Particles
                // and extra parameters are written with no prefix.
                check_size("TextureEntry", shape.texture.len(), u16::MAX.into())?;
                check_size("TextureAnim", part.texture_animation.len(), u16::MAX.into())?;
            }
            Some(crate::compressed_update::payload(
                part, local_id, parent, block.crc,
            ))
        } else {
            None
        };
        let full_error = if vegetation {
            block.data.push(shape.state);
            None
        } else {
            fill_prim(&mut block, part, !deliver_compressed).err()
        };
        if compressed.is_none()
            && let Some(error) = full_error
        {
            return Err(error);
        }
        Ok(Self {
            block,
            // `IsAttachment` for the group this part belongs to (Q571a): the
            // permission word a worn group gets is not a stored world prim's.
            permissions: PartPermissions::new(part, *linkset, is_attachment),
            compressed,
            full_error,
            create_selected: AtomicBool::new(false),
        })
    }

    /// A prim this region just rezzed. The wire CRC is the raw tick count.
    /// `from_store` adds one for a restored root whose effective owner mask changed.
    ///
    /// `IsAttachment` is false: nothing wears a part between its rez and the
    /// attach path that seats it, and the attach path (P2.13c) seats it through
    /// [`StoredScene::set_attachment`](crate::stored_scene::StoredScene::set_attachment),
    /// which revises the block through [`Self::revise_steps`] with the live fact
    /// (Q571a).
    pub fn from_rez(
        part: &ObjectPart,
        linkset: &LinksetUpdateFlags,
        local_id: u32,
        create_selected: bool,
    ) -> Result<Self, PrimUpdateError> {
        let mut update = Self::from_store(part, linkset, local_id, local_id, false, false)?;
        update.block.crc = raw_ticks();
        update
            .create_selected
            .store(create_selected, Ordering::Relaxed);
        Ok(update)
    }

    /// The full `ObjectUpdate` block was built. Callers skip `block_for` when
    /// this is false.
    pub fn sends_full(&self) -> bool {
        self.full_error.is_none()
    }

    /// Prim flags and compressed `Data` for one recipient. `None` when the
    /// region cache was off at admission. The flags are the same word
    /// `block_for` writes on a full update.
    pub fn compressed_for(&self, viewer: impl Into<ViewerPermissions>) -> Option<(u32, &[u8])> {
        let data = self.compressed.as_deref()?;
        let flags = self
            .permissions
            .viewer_flags(self.block.update_flags, viewer.into());
        Some((flags, data))
    }

    /// Apply the scene dispatcher's flag word for this recipient immediately before sending.
    pub fn block_for(&self, viewer: impl Into<ViewerPermissions>) -> ObjectData {
        let viewer = viewer.into();
        debug_assert!(self.full_error.is_none());
        let mut block = self.block.clone();
        block.update_flags = self.viewer_update_flags(viewer);
        if self.permissions.owns(viewer.agent) && self.create_selected.swap(false, Ordering::AcqRel)
        {
            block.update_flags |= CREATE_SELECTED;
        }
        block
    }

    /// The cache revision on the wire. `ScheduleFullUpdate` increments it.
    #[cfg(test)]
    pub(crate) fn wire_crc(&self) -> u32 {
        self.block.crc
    }

    /// The wire block's parent id: 0 for a root, the root's local id for a
    /// child. The duplicate's committed blocks are read through it (Q71).
    #[cfg(test)]
    pub(crate) fn wire_parent_id(&self) -> u32 {
        self.block.parent_id
    }

    /// Rebuild the block after a move, rotation or scale. The owner still
    /// consumes `CreateSelected` once. Each schedule increments the CRC.
    /// `is_attachment` is re-read from the scene, as [`Self::revise_steps`]
    /// takes it (Q571a).
    pub fn revise(
        &self,
        part: &ObjectPart,
        linkset: &LinksetUpdateFlags,
        root_local_id: u32,
        is_attachment: bool,
    ) -> Result<Self, PrimUpdateError> {
        self.revise_steps(part, linkset, root_local_id, 1, is_attachment)
    }

    /// Rebuild the block and add `steps` to the wire CRC. Zero keeps the
    /// current CRC, which is a shape-type change: the part is stored and
    /// `ScheduleFullUpdate` does not run.
    ///
    /// A part admitted with the region cache on keeps a compressed payload,
    /// rebuilt with the revised CRC, including an unchanged one. The edit
    /// window holds the group back (`IsViewerCachable`, `SceneObjectGroup.cs`
    /// 199–209), and once it ends the part leaves as `ObjectUpdateCompressed`
    /// again (`LLClientView.cs` 5206–5207, 5295–5307). A full block the wire
    /// cannot carry then stays unsent rather than failing the part.
    ///
    /// `is_attachment` is re-read from the scene at the point of the action, not
    /// carried from the block being revised: a group can be seated between two
    /// revisions, and the permission word must be the one the group earns now
    /// (Q571a).
    pub fn revise_steps(
        &self,
        part: &ObjectPart,
        linkset: &LinksetUpdateFlags,
        root_local_id: u32,
        steps: u32,
        is_attachment: bool,
    ) -> Result<Self, PrimUpdateError> {
        let selected = self.create_selected.load(Ordering::Acquire);
        let crc = self.block.crc.wrapping_add(steps);
        let compress = self.compressed.is_some();
        let mut next = Self::from_store(
            part,
            linkset,
            part.local_id,
            root_local_id,
            compress,
            is_attachment,
        )?;
        next.block.crc = crc;
        if compress {
            next.compressed = Some(crate::compressed_update::payload(
                part,
                part.local_id,
                next.block.parent_id,
                crc,
            ));
        }
        next.create_selected.store(selected, Ordering::Release);
        Ok(next)
    }

    /// `GenerateClientFlags` for a probe. Unlike [`Self::compressed_for`], this
    /// does not need a compressed payload.
    pub fn viewer_update_flags(&self, viewer: impl Into<ViewerPermissions>) -> u32 {
        self.permissions
            .viewer_flags(self.block.update_flags, viewer.into())
    }

    /// Revised `PseudoCRC`. The compressed block and `ObjectUpdateCached` send it.
    pub(crate) fn crc(&self) -> u32 {
        self.block.crc
    }
}

fn raw_ticks() -> u32 {
    const EPOCH_TICKS: u64 = 621_355_968_000_000_000;
    let unix = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default();
    EPOCH_TICKS.wrapping_add((unix.as_nanos() / 100) as u64) as u32
}

fn restored_crc(stored: Option<i32>, root_update: bool) -> u32 {
    // SceneObjectPart uses the low 32 bits of DateTime.UtcNow.Ticks for a missing revision.
    let crc = stored.filter(|value| *value != 0).map_or_else(
        || {
            const EPOCH_TICKS: u64 = 621_355_968_000_000_000;
            let unix = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap_or_default();
            EPOCH_TICKS.wrapping_add((unix.as_nanos() / 100) as u64) as u32
        },
        |crc| crc as u32,
    );
    // On the first GenerateClientFlags after restore, AggregatePerms schedules a
    // full update for the root when effective permissions change. All three other
    // effective masks are intersected with the owner mask, and all start at zero.
    crc.wrapping_add(u32::from(root_update))
}

fn check_size(field: &'static str, length: usize, maximum: usize) -> Result<(), PrimUpdateError> {
    check_size_reported(field, length, maximum, true)
}

fn check_size_reported(
    field: &'static str,
    length: usize,
    maximum: usize,
    report: bool,
) -> Result<(), PrimUpdateError> {
    if length <= maximum {
        return Ok(());
    }
    if report {
        ferroan_diag::refuse(
            OBJECT_UPDATE_FIELD,
            Kind::Hard,
            maximum as u64,
            length as u64,
            field,
        );
    }
    Err(PrimUpdateError {
        field,
        length,
        maximum,
    })
}

pub(crate) fn short_text(field: &'static str, text: &str) -> Vec<u8> {
    const MAX: usize = 254;
    let prefix = &text.as_bytes()[..text.len().min(MAX + 1)];
    let len = if let Some(nul) = prefix.iter().position(|b| *b == 0) {
        nul
    } else if text.len() > MAX {
        ferroan_diag::hit(&Hit {
            id: OBJECT_UPDATE_FIELD,
            kind: Kind::Hard,
            configured: MAX as u64,
            observed: text.len() as u64,
            action: Action::Truncate,
            route: field,
            agent_id: None,
        });
        text.floor_char_boundary(MAX)
    } else {
        text.len()
    };
    let mut bytes = text.as_bytes()[..len].to_vec();
    if !bytes.is_empty() {
        bytes.push(0);
    }
    bytes
}

fn fill_prim(
    block: &mut ObjectData,
    part: &ObjectPart,
    report: bool,
) -> Result<(), PrimUpdateError> {
    let shape = &part.shape;
    check_size_reported("TextureEntry", shape.texture.len(), u16::MAX.into(), report)?;
    check_size_reported(
        "TextureAnim",
        part.texture_animation.len(),
        u8::MAX.into(),
        report,
    )?;
    check_size_reported("PSBlock", part.particles.len(), u8::MAX.into(), report)?;
    // The store setter reads at most 255 records and 255 material entries per record;
    // the wire limit applies to the bytes the shape getter actually emits.
    let (sculpt_type, extra) = shape_update_extras(&shape.extra_params);
    check_size_reported("ExtraParams", extra.len(), u8::MAX.into(), report)?;

    block.material = part.material;
    block.click_action = part.click_action;
    block.path_curve = shape.path_curve;
    block.profile_curve = shape.profile_curve;
    block.path_begin = shape.path_begin;
    block.path_end = shape.path_end;
    block.path_scale_x = shape.path_scale_x;
    block.path_scale_y = shape.path_scale_y;
    block.path_shear_x = shape.path_shear_x;
    block.path_shear_y = shape.path_shear_y;
    block.path_twist = shape.path_twist;
    block.path_twist_begin = shape.path_twist_begin;
    block.path_radius_offset = shape.path_radius_offset;
    block.path_taper_x = shape.path_taper_x;
    block.path_taper_y = shape.path_taper_y;
    block.path_revolutions = shape.path_revolutions;
    block.path_skew = shape.path_skew;
    block.profile_begin = shape.profile_begin;
    block.profile_end = shape.profile_end;
    block.profile_hollow = shape.profile_hollow;
    if sculpt_type == 5 {
        block.profile_curve &= 0x0f;
        if block.profile_begin == 1 {
            block.profile_begin = 9375;
        }
        if block.profile_hollow == 1 {
            block.profile_hollow = 27500;
        }
        if block.profile_curve == 0 {
            block.path_scale_y = block.path_scale_y.max(150);
        }
    }

    block.texture_entry.clone_from(&shape.texture);
    block.texture_anim.clone_from(&part.texture_animation);
    if extra.len() >= 2 {
        block.extra_params = extra;
    }
    block.text = short_text("Text", &part.text);
    if !block.text.is_empty() {
        let [a, r, g, b] = part.color.to_be_bytes();
        block.text_color = vec![r, g, b, !a];
    }
    block.media_url = short_text("MediaURL", &part.media_url);
    block.ps_block.clone_from(&part.particles);
    let has_sound = !part.sound.is_nil() || part.sound_flags != 0;
    if has_sound {
        block.sound = part.sound;
        block.gain = part.sound_gain as f32;
        block.flags = part.sound_flags;
        // `CreatePrimUpdateBlock` writes `part.SoundRadius` (`LLClientView.cs`
        // 7854). SQLite, MySQL and PostgreSQL leave the field at zero.
        block.radius = part.sound_radius as f32;
    }
    if has_sound || !part.particles.is_empty() {
        block.owner_id = part.owner_id;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use ferroan_types::{PERM_ALL_EFFECTIVE, PERM_MODIFY};
    use uuid::Uuid;

    const OBJECT_MODIFY: u32 = 0x4;
    const OBJECT_COPY: u32 = 0x8;
    const ANY_OWNER: u32 = 0x10;
    const YOU_OWNER: u32 = 0x20;
    const OBJECT_MOVE: u32 = 0x100;
    const OBJECT_TRANSFER: u32 = 0x2_0000;
    const VIEWER_FLAGS: u32 = 0x1002_013c;

    use crate::{ObjectGroup, ObjectStoreKind, open_objects, test_store::CopiedStore};
    use std::collections::BTreeMap;

    fn single(part: &ObjectPart) -> Result<StoredPrimUpdate, PrimUpdateError> {
        StoredPrimUpdate::from_store(
            part,
            &LinksetUpdateFlags::from_parts(part, &[]),
            1,
            1,
            false,
            false,
        )
    }

    #[test]
    fn revise_increments_the_wire_crc() {
        let mut part = crate::xml::blank_part();
        part.local_id = 4;
        part.uuid = Uuid::from_u128(4);
        part.owner_id = Uuid::from_u128(1);
        part.shape.pcode = 9;
        part.shape.scale = [0.5, 0.5, 0.5];
        let linkset = LinksetUpdateFlags::from_parts(&part, &[]);
        let update = StoredPrimUpdate::from_rez(&part, &linkset, 4, false).unwrap();
        let crc = update.block.crc;
        part.group_position = [1.0, 0.0, 0.0];
        let rotated = update.revise(&part, &linkset, 4, false).unwrap();
        assert_eq!(rotated.block.crc, crc.wrapping_add(1));
        part.shape.scale = [1.5, 0.5, 2.0];
        let scaled = rotated.revise(&part, &linkset, 4, false).unwrap();
        assert_eq!(scaled.block.crc, crc.wrapping_add(2));
    }

    #[test]
    fn a_revised_compressed_part_keeps_its_payload_at_the_new_crc() {
        let mut root = crate::xml::blank_part();
        root.local_id = 7;
        root.uuid = Uuid::from_u128(7);
        root.owner_id = Uuid::from_u128(1);
        root.shape.pcode = 9;
        root.shape.scale = [0.5, 0.5, 0.5];
        root.pseudo_crc = Some(40);
        let mut child = root.clone();
        child.local_id = 8;
        child.uuid = Uuid::from_u128(8);
        // Past the full block's u8 prefix, inside the compressed u16 one.
        child.texture_animation = vec![3; 300];
        let linkset = LinksetUpdateFlags::from_parts(&root, std::slice::from_ref(&child));
        let stored = StoredPrimUpdate::from_store(&child, &linkset, 8, 7, true, false).unwrap();
        assert!(!stored.sends_full());
        let before = stored.compressed_for(Uuid::nil()).unwrap().1.to_vec();

        child.offset = [1.0, 0.0, 0.0];
        let moved = stored.revise(&child, &linkset, 7, false).unwrap();
        let crc = stored.block.crc.wrapping_add(1);
        assert_eq!(moved.block.crc, crc);
        assert!(!moved.sends_full());
        let (_, data) = moved.compressed_for(Uuid::nil()).unwrap();
        assert_ne!(data, before.as_slice());
        assert_eq!(data, crate::compressed_update::payload(&child, 8, 7, crc));

        // A region with the cache off still revises without a payload. The
        // oversized child is not rebuilt here: its refusal would count on the
        // shared limit metric that other tests read.
        let plain = StoredPrimUpdate::from_store(&root, &linkset, 7, 7, false, false).unwrap();
        let revised = plain.revise(&root, &linkset, 7, false).unwrap();
        assert!(revised.compressed_for(Uuid::nil()).is_none());
    }

    const FIXTURE: &str = "../../fixtures/prim-updates";
    async fn load_capture_store() -> Vec<ObjectGroup> {
        let copy = CopiedStore::new("prim-updates/scene.db");
        let region = Uuid::from_u128(0x6d1a7f4e_0c3b_4f53_9a1e_5f0e3c2a9b01);
        open_objects(&copy.connection(), region, ObjectStoreKind::Sqlite)
            .await
            .unwrap()
    }

    #[tokio::test]
    async fn stored_parts_match_every_byte_of_the_pin8_full_updates() {
        let groups = load_capture_store().await;
        assert_capture_blocks(&groups, FIXTURE, None);
    }

    /// The distance-culling re-entry for a viewer who does not own the parts.
    /// The owner's blocks are the Q65b files. This one keeps only the flags
    /// that viewer is granted.
    #[tokio::test]
    async fn another_viewers_culling_reentry_matches_the_pin8_blocks() {
        let groups = load_capture_store().await;
        assert_recipient_blocks(
            &groups,
            "../../fixtures/object-culling",
            None,
            Some("other"),
        );
    }

    #[tokio::test]
    async fn committed_handoff_linkset_matches_the_resized_pin8_blocks() {
        let copy = CopiedStore::new("prim-updates/scene.db");
        let connection = copy.connection();
        let pool =
            ferroan_db::Pool::open(ferroan_db::Backend::Sqlite, &connection, &["RegionStore"])
                .await
                .unwrap();
        sqlx::raw_sql(include_str!(
            "../../../fixtures/store-handoff/committed-linkset.sql"
        ))
        .execute(pool.sqlite().unwrap())
        .await
        .unwrap();
        pool.close().await;

        let region = Uuid::from_u128(0x6d1a7f4e_0c3b_4f53_9a1e_5f0e3c2a9b01);
        let root = Uuid::from_u128(0x65000000_0000_4000_8000_000000000001);
        let groups = open_objects(&connection, region, ObjectStoreKind::Sqlite)
            .await
            .unwrap();
        let group = groups
            .iter()
            .find(|group| group.parts[0].uuid == root)
            .unwrap();
        assert_eq!(group.parts.len(), 2);
        assert_capture_blocks(
            std::slice::from_ref(group),
            "../../fixtures/store-handoff",
            Some(root),
        );
    }

    fn assert_capture_blocks(groups: &[ObjectGroup], blocks: &str, only_root: Option<Uuid>) {
        assert_recipient_blocks(groups, blocks, only_root, None);
    }

    /// `recipient` of `Some("other")` is a viewer who does not own the parts.
    /// Those files are `part-N-other.bin`. The owner comparison reads `part-N.bin`.
    fn assert_recipient_blocks(
        groups: &[ObjectGroup],
        blocks: &str,
        only_root: Option<Uuid>,
        recipient: Option<&str>,
    ) {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join(FIXTURE);
        let map: serde_json::Value =
            serde_json::from_slice(&std::fs::read(dir.join("map.json")).unwrap()).unwrap();
        let owner = &map["owner"];
        let store_owner: Uuid = owner["store_uuid"].as_str().unwrap().parse().unwrap();
        let capture_owner: Uuid = owner["capture_uuid"].as_str().unwrap().parse().unwrap();
        let viewer = match recipient {
            Some("other") => Uuid::from_u128(1),
            Some(role) => panic!("unknown recipient {role}"),
            None => store_owner,
        };
        let mut aliases = BTreeMap::new();
        for entry in map["parts"].as_array().unwrap() {
            let root: Uuid = entry["store_root_uuid"].as_str().unwrap().parse().unwrap();
            if only_root.is_some_and(|id| id != root) {
                continue;
            }
            let store: Uuid = entry["store_uuid"].as_str().unwrap().parse().unwrap();
            let alias: Uuid = entry["capture_uuid"].as_str().unwrap().parse().unwrap();
            aliases.insert(store, (alias, entry));
        }
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join(blocks);
        assert_eq!(
            groups.iter().map(|g| g.parts.len()).sum::<usize>(),
            aliases.len()
        );
        for group in groups {
            let (root, children) = group.parts.split_first().unwrap();
            let flags = LinksetUpdateFlags::from_parts(root, children);
            let root_local = aliases[&root.uuid].0.as_u128() as u32;
            for part in &group.parts {
                let (alias, entry) = aliases[&part.uuid];
                let local = alias.as_u128() as u32;
                let mut block =
                    StoredPrimUpdate::from_store(part, &flags, local, root_local, false, false)
                        .unwrap()
                        .block_for(viewer);
                assert_eq!(block.full_id, part.uuid);
                block.full_id = alias;
                if !block.owner_id.is_nil() {
                    assert_eq!(block.owner_id, store_owner);
                    block.owner_id = capture_owner;
                }
                let mut writer = Writer::new();
                block.encode(&mut writer);
                let file = entry["block"].as_str().unwrap();
                let file = match recipient {
                    Some(role) => file.replace(".bin", &format!("-{role}.bin")),
                    None => file.to_string(),
                };
                let expected = std::fs::read(dir.join(file)).unwrap();
                assert_eq!(writer.buf, expected, "full block for {}", part.name);
            }
        }
    }

    #[tokio::test]
    async fn stored_parts_match_every_byte_of_the_pin8_compressed_updates() {
        use ferroan_protocol::msgs::object_update_compressed::ObjectData as CompressedObjectData;
        use std::collections::BTreeSet;

        let copy = CopiedStore::new("prim-updates/scene.db");
        let connection = copy.connection();
        let pool =
            ferroan_db::Pool::open(ferroan_db::Backend::Sqlite, &connection, &["RegionStore"])
                .await
                .unwrap();
        sqlx::raw_sql(include_str!("../../../fixtures/prim-compressed/extend.sql"))
            .execute(pool.sqlite().unwrap())
            .await
            .unwrap();
        pool.close().await;
        let region = Uuid::from_u128(0x6d1a7f4e_0c3b_4f53_9a1e_5f0e3c2a9b01);
        let groups = open_objects(&connection, region, ObjectStoreKind::Sqlite)
            .await
            .unwrap();
        let dir =
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/prim-compressed");
        let map: serde_json::Value =
            serde_json::from_slice(&std::fs::read(dir.join("map.json")).unwrap()).unwrap();
        let owner = &map["owner"];
        let store_owner: Uuid = owner["store_uuid"].as_str().unwrap().parse().unwrap();
        let capture_owner: Uuid = owner["capture_uuid"].as_str().unwrap().parse().unwrap();
        let mut ordered: Vec<Uuid> = groups
            .iter()
            .flat_map(|group| group.parts.iter().map(|part| part.uuid))
            .collect();
        ordered.sort();
        let aliases: BTreeMap<_, _> = ordered
            .iter()
            .enumerate()
            .map(|(index, id)| (*id, index as u32 + 1))
            .collect();
        let mut cachable = BTreeSet::new();
        for group in &groups {
            if crate::compressed_update::viewer_cachable(group, false) {
                cachable.extend(group.parts.iter().map(|part| part.uuid));
            }
        }
        let mut published = BTreeSet::new();
        let mut files = BTreeMap::new();
        for entry in map["parts"].as_array().unwrap() {
            let store: Uuid = entry["store_uuid"].as_str().unwrap().parse().unwrap();
            let alias: Uuid = entry["capture_uuid"].as_str().unwrap().parse().unwrap();
            assert_eq!(u128::from(aliases[&store]), alias.as_u128());
            published.insert(store);
            files.insert(store, entry["block"].as_str().unwrap().to_string());
        }
        assert_eq!(published, cachable);
        for group in &groups {
            if !crate::compressed_update::viewer_cachable(group, false) {
                continue;
            }
            let (root, children) = group.parts.split_first().unwrap();
            let flags = LinksetUpdateFlags::from_parts(root, children);
            let root_local = aliases[&root.uuid];
            for part in &group.parts {
                let local = aliases[&part.uuid];
                let parent = if part.uuid == root.uuid {
                    0
                } else {
                    root_local
                };
                let update =
                    StoredPrimUpdate::from_store(part, &flags, local, root_local, true, false)
                        .unwrap();
                let (update_flags, raw) = update.compressed_for(store_owner).unwrap();
                if matches!(part.shape.pcode, GRASS | NEW_TREE | TREE) {
                    assert_eq!(raw.len(), 113, "{}", part.name);
                }
                let mut data = raw.to_vec();
                redact_compressed(&mut data, local, parent, store_owner, capture_owner);
                let mut writer = Writer::new();
                CompressedObjectData { update_flags, data }.encode(&mut writer);
                let expected = std::fs::read(dir.join(&files[&part.uuid])).unwrap();
                assert_eq!(writer.buf, expected, "compressed block for {}", part.name);
            }
        }
    }

    fn redact_compressed(
        data: &mut [u8],
        alias: u32,
        parent_alias: u32,
        store_owner: Uuid,
        capture_owner: Uuid,
    ) {
        data[..16].copy_from_slice(Uuid::from_u128(u128::from(alias)).as_bytes());
        data[16..20].copy_from_slice(&alias.to_le_bytes());
        if matches!(data[20], GRASS | NEW_TREE | TREE) {
            assert_eq!(data.len(), 113);
            return;
        }
        let found = Uuid::from_slice(&data[68..84]).unwrap();
        if found == store_owner {
            data[68..84].copy_from_slice(capture_owner.as_bytes());
        } else {
            assert!(found.is_nil());
        }
        let flags = u32::from_le_bytes(data[64..68].try_into().unwrap());
        if flags & 0x20 != 0 {
            let mut at = 84;
            if flags & 0x80 != 0 {
                at += 12;
            }
            data[at..at + 4].copy_from_slice(&parent_alias.to_le_bytes());
        }
    }

    #[tokio::test]
    async fn capture_store_preserves_the_mesh_hole_bits_and_raw_root_fields() {
        let parts: BTreeMap<_, _> = load_capture_store()
            .await
            .into_iter()
            .flat_map(|group| group.parts)
            .map(|part| (part.uuid, part))
            .collect();
        let mesh = &parts[&Uuid::from_u128(0x65000000_0000_4000_8000_000000000002)];
        let speaker = &parts[&Uuid::from_u128(0x65000000_0000_4000_8000_000000000007)];
        assert_eq!(mesh.shape.profile_curve, 0x30);
        assert_eq!(speaker.text, format!("{}雪", "é".repeat(126)));
        assert_eq!(
            speaker.media_url,
            format!("{:a<250}🌐雪", "https://example.invalid/")
        );
        assert_ne!(speaker.flags & 0x40, 0);
    }

    #[tokio::test]
    async fn only_trees_keep_rotation_and_only_ordinary_prims_keep_motion() {
        let mut part = load_capture_store().await.remove(0).parts.remove(0);
        part.rotation = [1., 0., 0., 0.];
        part.velocity = [1.; 3];
        part.acceleration = [2.; 3];
        part.angular_velocity = [3.; 3];
        part.shape.state = 42;
        for code in [9, GRASS, NEW_TREE, TREE] {
            part.shape.pcode = code;
            let block = single(&part).unwrap().block_for(part.owner_id);
            let floats: Vec<_> = block
                .object_data
                .as_chunks::<4>()
                .0
                .iter()
                .map(|f| f32::from_le_bytes(*f))
                .collect();
            assert_eq!(floats[..3], part.group_position);
            assert_eq!(
                floats[3..6],
                if code == 9 { part.velocity } else { [0.; 3] }
            );
            assert_eq!(
                floats[6..9],
                if code == 9 {
                    part.acceleration
                } else {
                    [0.; 3]
                }
            );
            assert_eq!(
                floats[9..12],
                if code == GRASS { [0.; 3] } else { [1., 0., 0.] }
            );
            assert_eq!(
                floats[12..],
                if code == 9 {
                    part.angular_velocity
                } else {
                    [0.; 3]
                }
            );
            if code != 9 {
                assert_eq!(block.data, [42]);
                assert!(block.owner_id.is_nil());
                assert!(block.texture_entry.is_empty());
            }
        }
    }

    #[tokio::test]
    async fn sound_or_particles_send_owner_independently_of_viewer_permissions() {
        let mut part = load_capture_store().await.remove(0).parts.remove(0);
        part.sound_gain = 0.625;
        part.sound_radius = 12.5;
        part.base_mask = PERM_MODIFY;
        part.owner_mask = PERM_MODIFY; // modify on a locked root gives no modify privilege
        part.flags |= VIEWER_FLAGS | 2;
        part.pseudo_crc = None;
        for (sound_id, sound_flags, particles) in
            [(0, 0, false), (0, 0, true), (0, 2, false), (42, 0, false)]
        {
            part.sound = Uuid::from_u128(sound_id);
            part.sound_flags = sound_flags;
            part.particles = if particles { vec![7] } else { vec![] };
            let prim = single(&part).unwrap();
            let owner = prim.block_for(part.owner_id);
            let other = prim.block_for(Uuid::from_u128(1));
            assert_eq!(owner.crc, other.crc);
            assert_eq!(
                owner.update_flags & (VIEWER_FLAGS | 2),
                YOU_OWNER | ANY_OWNER
            );
            assert_eq!(other.update_flags & (VIEWER_FLAGS | 2), ANY_OWNER);
            let sound = sound_id != 0 || sound_flags != 0;
            assert_eq!(
                other.owner_id,
                if sound || particles {
                    part.owner_id
                } else {
                    Uuid::nil()
                }
            );
            assert_eq!(other.gain, if sound { 0.625 } else { 0. });
            assert_eq!(other.flags, sound_flags);
            assert_eq!(other.radius, if sound { 12.5 } else { 0. });
        }
    }

    #[tokio::test]
    async fn first_permission_aggregation_revises_only_a_changed_root() {
        let mut group = load_capture_store().await.remove(0);
        let (root, children) = group.parts.split_first_mut().unwrap();
        root.pseudo_crc = Some(-1);
        root.base_mask = 0;
        root.owner_mask = 0;
        let encode = |part: &ObjectPart, flags: &LinksetUpdateFlags| {
            StoredPrimUpdate::from_store(part, flags, 1, 1, false, false)
                .unwrap()
                .block_for(part.owner_id)
        };
        let flags = LinksetUpdateFlags::from_parts(root, children);
        assert_eq!(encode(root, &flags).crc, u32::MAX);

        root.base_mask = PERM_ALL_EFFECTIVE;
        root.owner_mask = PERM_ALL_EFFECTIVE;
        let flags = LinksetUpdateFlags::from_parts(root, children);
        assert_eq!(encode(root, &flags).crc, 0);
        children[0].pseudo_crc = Some(-1);
        assert_eq!(encode(&children[0], &flags).crc, u32::MAX);
    }

    #[tokio::test]
    async fn child_inventory_restricts_copy_except_for_landmarks() {
        let store = CopiedStore::new("regionstore/objects.db");
        let groups = open_objects(
            &store.connection(),
            Uuid::from_bytes([0x11; 16]),
            ObjectStoreKind::Sqlite,
        )
        .await
        .unwrap();
        let mut item = groups
            .into_iter()
            .flat_map(|g| g.parts)
            .flat_map(|p| p.items)
            .next()
            .unwrap();
        let mut group = load_capture_store().await.remove(0);
        let (root, children) = group.parts.split_first_mut().unwrap();
        item.inv_type = 6;
        item.current_permissions = 0;
        children[0].items = vec![item];
        for (inv_type, can_copy) in [(6, false), (3, true)] {
            children[0].items[0].inv_type = inv_type;
            let flags = LinksetUpdateFlags::from_parts(root, children);
            let prim = StoredPrimUpdate::from_store(root, &flags, 1, 1, false, false).unwrap();
            let bits = prim.block_for(root.owner_id).update_flags;
            assert_eq!(bits & OBJECT_COPY != 0, can_copy);
            assert_eq!(
                bits & (OBJECT_MODIFY | OBJECT_MOVE | OBJECT_TRANSFER),
                OBJECT_MODIFY | OBJECT_MOVE | OBJECT_TRANSFER
            );
        }
    }

    #[test]
    fn a_new_prim_sends_create_selected_once_to_its_owner() {
        let mut part = crate::xml::blank_part();
        part.uuid = Uuid::from_u128(7);
        part.owner_id = Uuid::from_u128(3);
        part.base_mask = ferroan_types::PERM_ALL_AND_EXPORT;
        part.owner_mask = ferroan_types::PERM_ALL_AND_EXPORT;
        part.next_owner_mask = ferroan_types::PERM_MOVE | ferroan_types::PERM_TRANSFER;
        let flags = LinksetUpdateFlags::from_parts(&part, &[]);
        let update = StoredPrimUpdate::from_rez(&part, &flags, 1, true).unwrap();
        assert_eq!(update.block_for(part.owner_id).update_flags, 0x1002_093e);
        assert_eq!(update.block_for(part.owner_id).update_flags, 0x1002_093c);
        let other = StoredPrimUpdate::from_rez(&part, &flags, 1, true).unwrap();
        assert_eq!(other.block_for(Uuid::from_u128(9)).update_flags & 2, 0);
        assert_eq!(other.block_for(part.owner_id).update_flags, 0x1002_093e);
        let before = raw_ticks();
        let stamped = StoredPrimUpdate::from_rez(&part, &flags, 1, false).unwrap();
        let after = raw_ticks();
        let crc = stamped.block_for(part.owner_id).crc;
        assert!(crc >= before && crc <= after);
    }

    #[test]
    fn limited_text_ends_at_nul_or_a_complete_utf8_character() {
        assert!(short_text("Text", "\0hidden").is_empty());
        assert_eq!(short_text("Text", "hi\0hidden"), b"hi\0");
        for (prefix, suffix) in [(250, "😀"), (251, ""), (252, ""), (253, ""), (254, "")] {
            let text = format!("{}😀more", "a".repeat(prefix));
            assert_eq!(
                short_text("MediaURL", &text),
                format!("{}{suffix}\0", "a".repeat(prefix)).as_bytes()
            );
        }
    }

    #[tokio::test]
    async fn binary_fields_must_fit_the_wire_length() {
        let mut part = load_capture_store().await.remove(0).parts.remove(0);
        for (field, max) in [
            ("TextureEntry", 65535),
            ("TextureAnim", 255),
            ("PSBlock", 255),
        ] {
            let bytes = match field {
                "TextureEntry" => &mut part.shape.texture,
                "TextureAnim" => &mut part.texture_animation,
                _ => &mut part.particles,
            };
            bytes.resize(max + 1, 0);
            let error = single(&part).err().unwrap();
            assert_eq!(
                error,
                PrimUpdateError {
                    field,
                    length: max + 1,
                    maximum: max
                }
            );
            part.shape.texture.clear();
            part.texture_animation.clear();
            part.particles.clear();
        }
        // A glTF material entry carries one face byte and a UUID.
        part.shape.extra_params = vec![1, 0x80, 0, 0x11, 1, 0, 0, 16];
        part.shape.extra_params.resize(7 + 273, 0);
        let error = single(&part).err().unwrap();
        assert_eq!(
            error,
            PrimUpdateError {
                field: "ExtraParams",
                length: 280,
                maximum: 255
            }
        );
    }

    #[tokio::test]
    async fn compressed_updates_keep_fields_past_the_full_block_prefix() {
        let part = load_capture_store().await.remove(0).parts.remove(0);
        let owner = part.owner_id;
        let encode = |part: &ObjectPart| {
            StoredPrimUpdate::from_store(
                part,
                &LinksetUpdateFlags::from_parts(part, &[]),
                1,
                1,
                true,
                false,
            )
        };

        let mut particles = part.clone();
        particles.particles = vec![0xA5; 300];
        let update = encode(&particles).unwrap();
        assert!(!update.sends_full());
        let (_, data) = update.compressed_for(owner).unwrap();
        assert!(
            data.windows(300)
                .any(|window| window == particles.particles.as_slice())
        );

        let mut extra = part.clone();
        extra.shape.extra_params = vec![1, 0x80, 0, 0x11, 1, 0, 0, 16];
        extra.shape.extra_params.resize(7 + 273, 0);
        let update = encode(&extra).unwrap();
        assert!(!update.sends_full());
        assert!(update.compressed_for(owner).is_some());

        let mut animation = part.clone();
        animation.texture_animation = vec![1; 300];
        let update = encode(&animation).unwrap();
        assert!(!update.sends_full());
        let (_, data) = update.compressed_for(owner).unwrap();
        assert_eq!(
            u32::from_le_bytes(data[64..68].try_into().unwrap()) & 0x40,
            0x40
        );

        let mut texture = part.clone();
        texture.shape.texture.resize(usize::from(u16::MAX) + 1, 1);
        let error = encode(&texture).err().unwrap();
        assert_eq!(
            error,
            PrimUpdateError {
                field: "TextureEntry",
                length: usize::from(u16::MAX) + 1,
                maximum: 65535
            }
        );

        let mut wide_animation = part;
        wide_animation
            .texture_animation
            .resize(usize::from(u16::MAX) + 1, 1);
        let error = encode(&wide_animation).err().unwrap();
        assert_eq!(
            error,
            PrimUpdateError {
                field: "TextureAnim",
                length: usize::from(u16::MAX) + 1,
                maximum: 65535
            }
        );
    }

    #[tokio::test]
    async fn extended_compressed_store_keeps_the_spin_and_both_particle_lengths() {
        let copy = CopiedStore::new("prim-updates/scene.db");
        let connection = copy.connection();
        let pool =
            ferroan_db::Pool::open(ferroan_db::Backend::Sqlite, &connection, &["RegionStore"])
                .await
                .unwrap();
        sqlx::raw_sql(include_str!("../../../fixtures/prim-compressed/extend.sql"))
            .execute(pool.sqlite().unwrap())
            .await
            .unwrap();
        pool.close().await;

        let region = Uuid::from_u128(0x6d1a7f4e_0c3b_4f53_9a1e_5f0e3c2a9b01);
        let groups = open_objects(&connection, region, ObjectStoreKind::Sqlite)
            .await
            .unwrap();
        assert_eq!(
            groups.iter().map(|group| group.parts.len()).sum::<usize>(),
            11
        );
        let id = |value: u128| Uuid::from_u128(0x65000000_0000_4000_8000_000000000000 | value);
        let box_group = groups
            .iter()
            .find(|group| group.parts[0].uuid == id(1))
            .unwrap();
        assert_eq!(box_group.parts.len(), 3);
        assert_eq!(box_group.parts[1].link_num, 2);
        assert_eq!(box_group.parts[2].link_num, 3);
        assert_eq!(box_group.parts[2].uuid, id(9));
        assert_eq!(box_group.parts[2].angular_velocity[2], 0.25);
        let (root, children) = box_group.parts.split_first().unwrap();
        let flags = LinksetUpdateFlags::from_parts(root, children);
        let child =
            StoredPrimUpdate::from_store(&box_group.parts[2], &flags, 3, 1, true, false).unwrap();
        let (_, data) = child.compressed_for(root.owner_id).unwrap();
        let bits = u32::from_le_bytes(data[64..68].try_into().unwrap());
        assert_eq!(bits & 0x80, 0x80);
        assert_eq!(bits & 0x20, 0x20);

        let legacy = &groups
            .iter()
            .find(|group| group.parts[0].uuid == id(0xa))
            .unwrap()
            .parts[0];
        assert_eq!(legacy.particles.len(), 86);
        let [x, y, z] = legacy.angular_velocity;
        assert!(x > 0.0);
        assert!(x * x + y * y + z * z < 1e-8);
        let legacy_update = StoredPrimUpdate::from_store(
            legacy,
            &LinksetUpdateFlags::from_parts(legacy, &[]),
            1,
            1,
            true,
            false,
        )
        .unwrap();
        let (_, data) = legacy_update.compressed_for(legacy.owner_id).unwrap();
        let bits = u32::from_le_bytes(data[64..68].try_into().unwrap());
        assert_eq!(bits & 0x08, 0x08);
        assert_eq!(bits & 0x400, 0);
        assert_eq!(bits & 0x80, 0);

        let fresh = &groups
            .iter()
            .find(|group| group.parts[0].uuid == id(0xb))
            .unwrap()
            .parts[0];
        assert_eq!(fresh.particles.len(), 87);
        let fresh_update = StoredPrimUpdate::from_store(
            fresh,
            &LinksetUpdateFlags::from_parts(fresh, &[]),
            1,
            1,
            true,
            false,
        )
        .unwrap();
        let (_, data) = fresh_update.compressed_for(fresh.owner_id).unwrap();
        let bits = u32::from_le_bytes(data[64..68].try_into().unwrap());
        assert_eq!(bits & 0x400, 0x400);
        assert_eq!(bits & 0x08, 0);
        assert_eq!(bits & 0x80, 0);
    }

    /// A move on a cache-on region keeps the child's compressed payload. Its
    /// texture animation is past the full block's u8 prefix, so it can only
    /// leave compressed once the five-minute edit window closes
    /// (`SceneObjectGroup.cs` 199–209, `LLClientView.cs` 5206–5207).
    #[test]
    fn a_moved_cached_child_keeps_its_compressed_payload() {
        use std::sync::Arc;

        use crate::object_change::{Change, EditDecision};
        use crate::{ObjectGroup, PhysicsScaleLimits};

        let mut root = crate::xml::blank_part();
        root.uuid = Uuid::from_u128(1);
        root.owner_id = Uuid::from_u128(0x69);
        root.shape.pcode = 9;
        root.shape.scale = [0.5, 0.5, 0.5];
        let mut child = root.clone();
        child.uuid = Uuid::from_u128(2);
        child.texture_animation = vec![3; 300];
        let mut next = 10u32;
        let scene = crate::stored_scene::StoredScene::admit(
            Arc::new(vec![ObjectGroup {
                from_item_id: Uuid::nil(),
                rez_parameter: None,
                parts: vec![root, child],
            }]),
            None,
            PhysicsScaleLimits::default(),
            true,
            true,
            || {
                let id = next;
                next += 1;
                id
            },
        );
        let root_id = scene.groups[0].parts[0].local_id;
        let child_id = scene.groups[0].parts[1].local_id;
        let before = {
            let view = scene.view(child_id).expect("child");
            view.update.as_ref().as_ref().expect("admitted").block.crc
        };
        let applied = scene.apply_change(
            child_id,
            Change {
                kind: 0x01,
                position: [1.0, 0.0, 0.0],
                rotation: [0.0, 0.0, 0.0, 1.0],
                scale: [0.5, 0.5, 0.5],
            },
            EditDecision {
                can_edit: true,
                can_move: true,
                can_entry: true,
            },
        );
        assert!(applied.changed);
        let view = scene.view(child_id).expect("child");
        let update = view.update.as_ref().as_ref().expect("revised child");
        assert!(!update.sends_full());
        assert_eq!(update.block.crc, before.wrapping_add(1));
        let (_, data) = update
            .compressed_for(Uuid::nil())
            .expect("compressed payload");
        assert_eq!(
            data,
            crate::compressed_update::payload(
                &view.part,
                child_id,
                root_id,
                before.wrapping_add(1)
            )
        );
        assert!(!scene.viewer_cachable(root_id, crate::viewer_cache::utc_ticks()));
        assert!(scene.viewer_cachable(root_id, i64::MAX));
    }

    /// A cache-on admission reports the full-path particle limit only for a
    /// part that will be sent in full. The cachable neighbour keeps its
    /// 300-byte block on the compressed path and does not count a refusal.
    #[test]
    fn a_cache_on_scene_refuses_the_full_path_particles_only() {
        use std::sync::Arc;
        use std::sync::atomic::{AtomicU32, Ordering};

        use crate::xml::blank_part;
        use crate::{ObjectGroup, PhysicsScaleLimits};

        const TEMPORARY_ON_REZ: u32 = 0x2000_0000;

        fn one(id: u128, temporary: bool) -> ObjectGroup {
            let mut part = blank_part();
            part.uuid = Uuid::from_u128(id);
            part.particles = vec![0xA5; 300];
            if temporary {
                part.flags |= TEMPORARY_ON_REZ;
            }
            ObjectGroup {
                from_item_id: Uuid::nil(),
                rez_parameter: None,
                parts: vec![part],
            }
        }

        fn refusals() -> u64 {
            let prefix =
                "ferroan_limit_hits_total{limit=\"object.update-field\",action=\"refuse\"} ";
            ferroan_diag::metrics()
                .lines()
                .find_map(|line| line.strip_prefix(prefix)?.parse().ok())
                .unwrap_or(0)
        }

        // The counter does not name the part. The cachable root alone must
        // add nothing, so the later hit belongs to the temporary neighbour.
        let before = refusals();
        let next = AtomicU32::new(1);
        let alone = crate::stored_scene::StoredScene::admit(
            Arc::new(vec![one(1, false)]),
            None,
            PhysicsScaleLimits::default(),
            false,
            true,
            || next.fetch_add(1, Ordering::Relaxed),
        );
        assert_eq!(refusals() - before, 0);
        let view = alone.view(1).expect("the cachable root");
        assert!(alone.viewer_cachable(1, crate::viewer_cache::utc_ticks()));
        let update = view
            .update
            .as_ref()
            .as_ref()
            .expect("compressed admission keeps the part");
        assert!(!update.sends_full());
        let (_, data) = update
            .compressed_for(Uuid::nil())
            .expect("compressed payload");
        assert!(data.windows(300).any(|window| window == [0xA5; 300]));

        let before = refusals();
        let next = AtomicU32::new(1);
        let scene = crate::stored_scene::StoredScene::admit(
            Arc::new(vec![one(1, false), one(2, true)]),
            None,
            PhysicsScaleLimits::default(),
            false,
            true,
            || next.fetch_add(1, Ordering::Relaxed),
        );
        assert_eq!(refusals() - before, 1);

        let view = scene.view(1).expect("the cachable root");
        assert!(scene.viewer_cachable(1, crate::viewer_cache::utc_ticks()));
        let update = view
            .update
            .as_ref()
            .as_ref()
            .expect("compressed admission keeps the part");
        assert!(!update.sends_full());
        let (_, data) = update
            .compressed_for(Uuid::nil())
            .expect("compressed payload");
        assert!(data.windows(300).any(|window| window == [0xA5; 300]));

        let view = scene.view(2).expect("the temporary root");
        assert!(!scene.viewer_cachable(2, crate::viewer_cache::utc_ticks()));
        let update = view
            .update
            .as_ref()
            .as_ref()
            .expect("the cache-on scene still keeps the part");
        assert!(!update.sends_full());
    }
}
