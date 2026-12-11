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
// Ported from LLClientView.CreateCompressedUpdateBlockZC and
// SceneObjectGroup.IsViewerCachable at Tranquillity
// c401bceecd1684832ae8ba86a31b5ee01a4ded7b.
// Ferroan changes: Copyright (c) 2026 Ferroan contributors,
// SPDX-License-Identifier: MIT

//! `ObjectUpdateCompressed` data for one restored part.
//!
//! The live sender is `CreateCompressedUpdateBlockZC`. The earlier
//! `CreateCompressedUpdateBlock` is commented out at this pin. A stored world
//! prim is cachable when the region cache is on and the group would pass
//! `IsViewerCachable` on load: backup is set for a non-attachment, transit and
//! selection are clear, and `timeLastChanged` is still 0 so the five-minute
//! wait has already elapsed. Attachments are not cachable — `IsAttachmentCheckFull`
//! is the test, the group's `IsAttachment` flag or the root's primitive shape
//! state — so this block does not carry `AttachItemID` or the attachment-point
//! nibble swap (Q571a).

use ferroan_protocol::Writer;
use glam::Vec3;

use crate::prim_update::short_text;
use crate::xml::{shape_update_entries, shape_update_extras};
use crate::{ObjectGroup, ObjectPart};

const GRASS: u8 = 95;
const NEW_TREE: u8 = 111;
const TREE: u8 = 255;
const TEMPORARY_ON_REZ: u32 = 0x2000_0000;
const PHYSICS: u32 = 1;

const TREE_FLAG: u32 = 0x02;
const HAS_TEXT: u32 = 0x04;
const HAS_PARTICLES_LEGACY: u32 = 0x08;
const HAS_SOUND: u32 = 0x10;
const HAS_PARENT: u32 = 0x20;
const TEXTURE_ANIMATION: u32 = 0x40;
const HAS_ANGULAR_VELOCITY: u32 = 0x80;
const MEDIA_URL: u32 = 0x200;
const HAS_PARTICLES_NEW: u32 = 0x400;

/// `IsViewerCachable` for a group admitted from storage, before any edit.
///
/// `is_attachment` is `SceneObjectGroup.IsAttachment` (`m_isAttachment`,
/// `SceneObjectGroup.cs` 319–331) for the group's root, read from the scene by
/// the caller: this function has no scene access (Q571a).
pub(crate) fn viewer_cachable(group: &ObjectGroup, is_attachment: bool) -> bool {
    group
        .parts
        .first()
        .is_some_and(|root| viewer_cachable_root(root, is_attachment))
}

pub(crate) fn viewer_cachable_root(root: &ObjectPart, is_attachment: bool) -> bool {
    // `IsAttachmentCheckFull()` (816–820): the group flag or the stored
    // primitive shape test. Neither half is the whole test on its own — the
    // `AttachmentPoint` setter writes `IsAttachment = value != 0` and then
    // `Shape.State = (byte)value` (445–458), so a point above 255 leaves the
    // flag set with a zero state byte, and a non-primitive group carries no
    // shape state at all (Q571a).
    let attachment = is_attachment || (root.shape.pcode == 9 && root.shape.state != 0);
    let (mesh_flags, _) = shape_update_entries(&root.shape.extra_params);
    !attachment
        && root.flags & TEMPORARY_ON_REZ == 0
        && root.flags & PHYSICS == 0
        && !mesh_flags
        && root.keyframe.is_none()
}

/// The `Data` bytes of one compressed `ObjectData` block. `crc` is the same
/// revision the full block carries: `GenerateClientFlags` may already have
/// advanced the root.
pub(crate) fn payload(part: &ObjectPart, local_id: u32, parent_id: u32, crc: u32) -> Vec<u8> {
    let pcode = part.shape.pcode;
    if matches!(pcode, GRASS | NEW_TREE | TREE) {
        return vegetation(part, local_id, parent_id, crc);
    }
    ordinary(part, local_id, parent_id, crc)
}

fn vegetation(part: &ObjectPart, local_id: u32, parent_id: u32, crc: u32) -> Vec<u8> {
    let mut w = Writer::new();
    w.uuid(part.uuid);
    w.u32(local_id);
    w.u8(part.shape.pcode);
    w.u8(part.shape.state);
    w.u32(crc);
    w.buf.extend_from_slice(&[0, 0]);
    w.vec3(Vec3::from(part.shape.scale));
    w.vec3(Vec3::from(relative_position(part, parent_id == 0)));
    if part.shape.pcode == GRASS {
        w.buf.resize(w.buf.len() + 12, 0);
    } else {
        w.quat(glam::Quat::from_array(part.rotation));
    }
    w.u32(TREE_FLAG);
    w.buf.resize(w.buf.len() + 16, 0);
    w.u8(part.shape.state);
    w.buf.resize(w.buf.len() + 28, 0);
    w.buf
}

fn relative_position(part: &ObjectPart, root: bool) -> [f32; 3] {
    if root {
        part.group_position
    } else {
        part.offset
    }
}

fn ordinary(part: &ObjectPart, local_id: u32, parent_id: u32, crc: u32) -> Vec<u8> {
    let shape = &part.shape;
    let (sculpt_type, extra) = shape_update_extras(&shape.extra_params);
    let extra = if extra.len() < 2 { Vec::new() } else { extra };
    let text = short_text("Text", &part.text);
    let media = short_text("MediaURL", &part.media_url);
    let legacy_particles = part.particles.len() > 1 && part.particles.len() <= 86;
    let new_particles = part.particles.len() > 86;
    let has_sound = !part.sound.is_nil() || part.sound_flags != 0;
    let spinning = {
        let [x, y, z] = part.angular_velocity;
        x * x + y * y + z * z > 1e-8
    };
    let mut profile_curve = shape.profile_curve;
    let mut profile_begin = shape.profile_begin;
    let mut profile_hollow = shape.profile_hollow;
    let mut path_scale_y = shape.path_scale_y;
    if sculpt_type == 5 {
        profile_curve &= 0x0f;
        if profile_begin == 1 {
            profile_begin = 9375;
        }
        if profile_hollow == 1 {
            profile_hollow = 27500;
        }
        if profile_curve == 0 && path_scale_y < 150 {
            path_scale_y = 150;
        }
    }

    let mut flags = 0u32;
    if !text.is_empty() {
        flags |= HAS_TEXT;
    }
    if legacy_particles {
        flags |= HAS_PARTICLES_LEGACY;
    }
    if new_particles {
        flags |= HAS_PARTICLES_NEW;
    }
    if has_sound {
        flags |= HAS_SOUND;
    }
    if parent_id != 0 {
        flags |= HAS_PARENT;
    }
    if !part.texture_animation.is_empty() {
        flags |= TEXTURE_ANIMATION;
    }
    if spinning {
        flags |= HAS_ANGULAR_VELOCITY;
    }
    if !media.is_empty() {
        flags |= MEDIA_URL;
    }

    let mut w = Writer::new();
    w.uuid(part.uuid);
    w.u32(local_id);
    w.u8(shape.pcode);
    w.u8(shape.state);
    w.u32(crc);
    w.u8(part.material);
    w.u8(part.click_action);
    w.vec3(Vec3::from(shape.scale));
    w.vec3(Vec3::from(relative_position(part, parent_id == 0)));
    w.quat(glam::Quat::from_array(part.rotation));
    w.u32(flags);
    if legacy_particles || new_particles || has_sound {
        w.uuid(part.owner_id);
    } else {
        w.buf.resize(w.buf.len() + 16, 0);
    }
    if spinning {
        w.vec3(Vec3::from(part.angular_velocity));
    }
    if parent_id != 0 {
        w.u32(parent_id);
    }
    if !text.is_empty() {
        w.buf.extend_from_slice(&text);
        if text.last().is_some_and(|byte| *byte != 0) {
            w.u8(0);
        }
        let [a, r, g, b] = part.color.to_be_bytes();
        w.buf.extend_from_slice(&[r, g, b, !a]);
    }
    if !media.is_empty() {
        w.buf.extend_from_slice(&media);
        if media.last().is_some_and(|byte| *byte != 0) {
            w.u8(0);
        }
    }
    if legacy_particles {
        w.buf.extend_from_slice(&part.particles);
    }
    if extra.is_empty() {
        w.u8(0);
    } else {
        w.buf.extend_from_slice(&extra);
    }
    if has_sound {
        w.uuid(part.sound);
        w.f32(part.sound_gain as f32);
        w.u8(part.sound_flags);
        w.f32(part.sound_radius as f32);
    }
    w.u8(shape.path_curve);
    w.u16(shape.path_begin);
    w.u16(shape.path_end);
    w.u8(shape.path_scale_x);
    w.u8(path_scale_y);
    w.u8(shape.path_shear_x);
    w.u8(shape.path_shear_y);
    w.u8(shape.path_twist as u8);
    w.u8(shape.path_twist_begin as u8);
    w.u8(shape.path_radius_offset as u8);
    w.u8(shape.path_taper_x as u8);
    w.u8(shape.path_taper_y as u8);
    w.u8(shape.path_revolutions);
    w.u8(shape.path_skew as u8);
    w.u8(profile_curve);
    w.u16(profile_begin);
    w.u16(shape.profile_end);
    w.u16(profile_hollow);
    let texture_len = u16::try_from(shape.texture.len()).unwrap_or(u16::MAX);
    w.u16(texture_len);
    w.u16(0);
    w.buf
        .extend_from_slice(&shape.texture[..usize::from(texture_len)]);
    if !part.texture_animation.is_empty() {
        let len = u16::try_from(part.texture_animation.len()).unwrap_or(u16::MAX);
        w.u16(len);
        w.u16(0);
        w.buf
            .extend_from_slice(&part.texture_animation[..usize::from(len)]);
    }
    if new_particles {
        w.buf.extend_from_slice(&part.particles);
    }
    w.buf
}

#[cfg(test)]
mod tests {
    use super::*;
    use uuid::Uuid;

    fn idle_motion() -> crate::KeyframeMotion {
        let frame = crate::Keyframe {
            position: None,
            rotation: None,
            start_rotation: [0.0, 0.0, 0.0, 1.0],
            time_ms: 0,
            time_total: 0,
            angular_velocity: [0.0; 3],
            start_position: [0.0; 3],
        };
        crate::KeyframeMotion {
            serialized_position: [0.0; 3],
            base_position: [0.0; 3],
            base_rotation: [0.0, 0.0, 0.0, 1.0],
            current_frame: frame,
            frames: Vec::new(),
            keyframes: None,
            mode: 0,
            data: 0,
            running: false,
            iterations: 0,
            skip_loops: 0,
        }
    }

    fn group(parts: Vec<ObjectPart>) -> ObjectGroup {
        ObjectGroup {
            from_item_id: Uuid::nil(),
            rez_parameter: None,
            parts,
        }
    }

    fn section_flags(part: &ObjectPart) -> u32 {
        let data = payload(part, 1, 0, 1);
        u32::from_le_bytes(data[64..68].try_into().unwrap())
    }

    #[test]
    fn cachable_excludes_temporary_physics_keyframe_and_attachment() {
        let root = crate::xml::blank_part();
        assert!(viewer_cachable_root(&root, false));
        let mut temporary = root.clone();
        temporary.flags |= TEMPORARY_ON_REZ;
        assert!(!viewer_cachable_root(&temporary, false));
        let mut physical = root.clone();
        physical.flags |= PHYSICS;
        assert!(!viewer_cachable_root(&physical, false));
        let mut keyframe = root.clone();
        keyframe.keyframe = Some(idle_motion());
        assert!(!viewer_cachable_root(&keyframe, false));
        let mut attached = root.clone();
        attached.shape.state = 4;
        assert!(!viewer_cachable_root(&attached, false));
        let mut tree = root.clone();
        tree.shape.pcode = TREE;
        tree.shape.state = 4;
        assert!(viewer_cachable_root(&tree, false));
    }

    /// `IsAttachmentCheckFull()`'s first half, which the shape test alone misses
    /// (Q571a). The `AttachmentPoint` setter writes `IsAttachment = value != 0`
    /// and then `Shape.State = (byte)value` (`SceneObjectGroup.cs` 453–457), so a
    /// point above 255 leaves the flag set over a zero state byte, and a
    /// non-primitive group carries no primitive shape state for the second half
    /// to read. A wrong implementation that keeps the shape test alone passes the
    /// case above and fails both asserts here.
    #[test]
    fn the_group_flag_excludes_a_root_the_shape_test_admits() {
        let root = crate::xml::blank_part();
        // The blank root is the cachable side: primitive pcode, zero state.
        assert_eq!(root.shape.pcode, 9);
        assert_eq!(root.shape.state, 0);
        assert!(viewer_cachable_root(&root, false));
        // A point of 256 truncates to a zero state byte with the flag still set.
        assert!(!viewer_cachable_root(&root, true));
        assert!(!viewer_cachable(&group(vec![root.clone()]), true));
        // A tree keeps its species in `Shape.State`, so the shape test never sees
        // an attachment here; the flag does.
        let mut tree = root.clone();
        tree.shape.pcode = TREE;
        tree.shape.state = 4;
        assert!(viewer_cachable_root(&tree, false));
        assert!(!viewer_cachable_root(&tree, true));
    }

    #[test]
    fn a_child_does_not_decide_cachability() {
        let root = crate::xml::blank_part();
        let mut child = crate::xml::blank_part();
        child.uuid = Uuid::from_u128(2);
        child.flags |= PHYSICS | TEMPORARY_ON_REZ;
        child.shape.state = 4;
        child.keyframe = Some(idle_motion());
        assert!(viewer_cachable(&group(vec![root.clone(), child]), false));
        let mut physical = root;
        physical.flags |= PHYSICS;
        assert!(!viewer_cachable(&group(vec![physical]), false));
    }

    #[test]
    fn angular_velocity_and_the_particle_boundary_set_their_section_flags() {
        let mut spinning = crate::xml::blank_part();
        spinning.angular_velocity = [0.0, 0.0, 0.25];
        let spin = payload(&spinning, 1, 0, 1);
        assert_eq!(
            section_flags(&spinning) & HAS_ANGULAR_VELOCITY,
            HAS_ANGULAR_VELOCITY
        );
        assert_eq!(f32::from_le_bytes(spin[84..88].try_into().unwrap()), 0.0);
        assert_eq!(f32::from_le_bytes(spin[92..96].try_into().unwrap()), 0.25);
        let mut slow = crate::xml::blank_part();
        slow.angular_velocity = [1e-5, 0.0, 0.0];
        assert_eq!(section_flags(&slow) & HAS_ANGULAR_VELOCITY, 0);

        let mut legacy = crate::xml::blank_part();
        legacy.particles = vec![0xA5; 86];
        let legacy_data = payload(&legacy, 1, 0, 1);
        let legacy_flags = section_flags(&legacy);
        assert_eq!(legacy_flags & HAS_PARTICLES_LEGACY, HAS_PARTICLES_LEGACY);
        assert_eq!(legacy_flags & HAS_PARTICLES_NEW, 0);
        assert!(
            legacy_data
                .windows(86)
                .any(|window| window == legacy.particles.as_slice())
        );

        let mut fresh = crate::xml::blank_part();
        fresh.particles = vec![0x5A; 87];
        let fresh_data = payload(&fresh, 1, 0, 1);
        let fresh_flags = section_flags(&fresh);
        assert_eq!(fresh_flags & HAS_PARTICLES_NEW, HAS_PARTICLES_NEW);
        assert_eq!(fresh_flags & HAS_PARTICLES_LEGACY, 0);
        assert!(
            fresh_data
                .windows(87)
                .any(|window| window == fresh.particles.as_slice())
        );
    }

    #[test]
    fn xml_sound_radius_is_sent_in_the_compressed_sound_block() {
        let sound = Uuid::from_u128(0x42);
        let xml = format!(
            "<SceneObjectGroup><SceneObjectPart><UUID>{}</UUID><SoundID>{}</SoundID><SoundRadius>12.5</SoundRadius></SceneObjectPart></SceneObjectGroup>",
            Uuid::from_u128(1),
            sound
        );
        let group = crate::from_xml2(&xml).expect("sound radius xml");
        assert_eq!(group.parts[0].sound_radius, 12.5);
        let data = payload(&group.parts[0], 1, 0, 1);
        let at = data
            .windows(16)
            .position(|window| window == sound.as_bytes())
            .expect("sound uuid");
        let radius = f32::from_le_bytes(data[at + 21..at + 25].try_into().unwrap());
        assert_eq!(radius, 12.5);
    }
}
