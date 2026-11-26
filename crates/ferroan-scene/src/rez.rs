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
// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: GPL-3.0-or-later
//
// Ported from Scene.cs (GetNewRezLocation, AddNewPrim), Scene.PacketHandlers.cs
// (SelectPrim, DeselectPrim), SceneGraph.cs (PrimName, PrimDescription),
// LLClientView.cs (HandleObjectAdd, GetShapeFromAddPacket, CreatePrimUpdateBlock)
// and Util.cs (CleanString) at Tranquillity c401bceecd1684832ae8ba86a31b5ee01a4ded7b.

//! A new prim from `ObjectAdd`, placed without a physics ray.

use std::time::{SystemTime, UNIX_EPOCH};

use ferroan_types::{PERM_ALL_AND_EXPORT, PERM_MOVE, PERM_TRANSFER};
use uuid::Uuid;

use crate::ObjectPart;
use crate::prim_update::{LinksetUpdateFlags, PrimUpdateError, StoredPrimUpdate};
use crate::xml::blank_part;

/// `PrimFlags.CreateSelected`.
pub(crate) const CREATE_SELECTED: u32 = 2;

/// A default box request for frame tests. `scale` is applied on every axis.
#[cfg(test)]
pub(crate) fn tests_request(scale: f32, add_flags: u32) -> RezRequest {
    RezRequest {
        group: Uuid::nil(),
        pcode: 9,
        state: 0,
        path_curve: 16,
        profile_curve: 1,
        path_begin: 0,
        path_end: 0,
        path_scale_x: 100,
        path_scale_y: 100,
        path_shear_x: 0,
        path_shear_y: 0,
        path_twist: 0,
        path_twist_begin: 0,
        path_radius_offset: 0,
        path_taper_x: 0,
        path_taper_y: 0,
        path_revolutions: 0,
        path_skew: 0,
        profile_begin: 0,
        profile_end: 0,
        profile_hollow: 0,
        ray_start: [128.0, 130.0, 22.0],
        ray_end: [128.0, 130.0, 22.0],
        ray_target: Uuid::nil(),
        ray_end_is_intersection: 0,
        scale: [scale; 3],
        rotation: [0.0, 0.0, 0.0, 1.0],
        add_flags,
    }
}
/// `RegionSettings.WaterHeight` before a region overrides it.
pub(crate) const DEFAULT_WATER_HEIGHT: f32 = 20.0;
/// `Constants.MinSimulationHeight`. The water point starts here.
const MIN_SIMULATION_HEIGHT: f32 = -100.0;
/// `AddNewPrim` passes this scale into placement, not the packet scale.
const PLACEMENT_SCALE_Z: f32 = 0.5;

/// One `ObjectAdd`. The circuit checks the agent and the session first.
#[derive(Clone, Debug)]
pub struct RezRequest {
    pub group: Uuid,
    pub pcode: u8,
    pub state: u8,
    pub path_curve: u8,
    pub profile_curve: u8,
    pub path_begin: u16,
    pub path_end: u16,
    pub path_scale_x: u8,
    pub path_scale_y: u8,
    pub path_shear_x: u8,
    pub path_shear_y: u8,
    pub path_twist: i8,
    pub path_twist_begin: i8,
    pub path_radius_offset: i8,
    pub path_taper_x: i8,
    pub path_taper_y: i8,
    pub path_revolutions: u8,
    pub path_skew: i8,
    pub profile_begin: u16,
    pub profile_end: u16,
    pub profile_hollow: u16,
    pub ray_start: [f32; 3],
    pub ray_end: [f32; 3],
    pub ray_target: Uuid,
    pub ray_end_is_intersection: u8,
    pub scale: [f32; 3],
    pub rotation: [f32; 4],
    pub add_flags: u32,
}

/// The part, its first full update, and whether rez left it selected.
pub(crate) struct BuiltPrim {
    pub part: ObjectPart,
    pub update: Result<StoredPrimUpdate, PrimUpdateError>,
    pub selected: bool,
    pub position: [f32; 3],
}

/// `Util.CleanString`. The first NUL, CR or LF ends the text.
pub(crate) fn clean_string(text: &str) -> String {
    let end = text.find(['\0', '\r', '\n']).unwrap_or(text.len());
    text[..end].to_owned()
}

/// `GetNewRezLocation` without a physics ray and without the target OBB.
///
/// `bypass_raycast` is unused. A zero-length ray, an intersection flag, and a
/// target this scene knows all fall through to `RayEnd` plus half of the
/// hard-coded 0.5 placement scale. A target id that is not in the scene returns
/// `RayEnd` with no bump. Water, when the ray crosses it downward, replaces a
/// lower point. The filtered ray and the OBB hit stay with P3.16b.
pub(crate) fn rez_position(
    ray_start: [f32; 3],
    ray_end: [f32; 3],
    ray_end_is_intersection: u8,
    ray_target_set: bool,
    target_known: bool,
    water_height: f32,
) -> [f32; 3] {
    let dir = [
        ray_end[0] - ray_start[0],
        ray_end[1] - ray_start[1],
        ray_end[2] - ray_start[2],
    ];
    let mut water = [0.0, 0.0, MIN_SIMULATION_HEIGHT];
    if ray_start[2] > water_height && ray_end[2] < water_height && dir[2] != 0.0 {
        let ratio = (water_height - ray_start[2]) / dir[2];
        water = [
            ray_start[0] + ratio * dir[0],
            ray_start[1] + ratio * dir[1],
            water_height,
        ];
    }
    let dist_sq = dir[0] * dir[0] + dir[1] * dir[1] + dir[2] * dir[2];
    if ray_end_is_intersection != 1 && dist_sq != 0.0 && ray_target_set && !target_known {
        return higher(ray_end, water);
    }
    let mut pos = ray_end;
    pos[2] += PLACEMENT_SCALE_Z / 2.0;
    higher(pos, water)
}

fn higher(pos: [f32; 3], water: [f32; 3]) -> [f32; 3] {
    if water[2] > pos[2] { water } else { pos }
}

/// `AddNewPrim` after the rez check. Material stays wood. The texture is plywood.
/// `position` is the point `GetNewRezLocation` already returned.
pub(crate) fn build(
    request: &RezRequest,
    owner: Uuid,
    local_id: u32,
    position: [f32; 3],
) -> BuiltPrim {
    let selected = request.add_flags & CREATE_SELECTED != 0;
    let mut part = blank_part();
    part.uuid = Uuid::new_v4();
    part.local_id = local_id;
    part.name = "Object".to_owned();
    part.creation_date = unix_seconds();
    part.owner_id = owner;
    part.last_owner_id = owner;
    part.rezzer_id = owner;
    part.creator_id = owner.to_string();
    if !request.group.is_nil() {
        part.group_id = request.group;
    }
    part.base_mask = PERM_ALL_AND_EXPORT;
    part.owner_mask = PERM_ALL_AND_EXPORT;
    part.next_owner_mask = PERM_MOVE | PERM_TRANSFER;
    part.group_position = position;
    part.rotation = request.rotation;
    let shape = &mut part.shape;
    shape.scale = request.scale;
    shape.pcode = request.pcode;
    shape.state = request.state;
    shape.last_attach_point = request.state;
    shape.path_curve = request.path_curve;
    shape.profile_curve = request.profile_curve;
    shape.path_begin = request.path_begin;
    shape.path_end = request.path_end;
    shape.path_scale_x = request.path_scale_x;
    shape.path_scale_y = request.path_scale_y;
    shape.path_shear_x = request.path_shear_x;
    shape.path_shear_y = request.path_shear_y;
    shape.path_twist = request.path_twist;
    shape.path_twist_begin = request.path_twist_begin;
    shape.path_radius_offset = request.path_radius_offset;
    shape.path_taper_x = request.path_taper_x;
    shape.path_taper_y = request.path_taper_y;
    shape.path_revolutions = request.path_revolutions;
    shape.path_skew = request.path_skew;
    shape.profile_begin = request.profile_begin;
    shape.profile_end = request.profile_end;
    shape.profile_hollow = request.profile_hollow;
    let linkset = LinksetUpdateFlags::from_parts(&part, &[]);
    let update = StoredPrimUpdate::from_rez(&part, &linkset, local_id, selected);
    BuiltPrim {
        part,
        update,
        selected,
        position,
    }
}

fn unix_seconds() -> i32 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs() as i32
}

#[cfg(test)]
mod tests {
    use super::*;
    use ferroan_protocol::Writer;

    fn ray(start_z: f32, end_z: f32) -> ([f32; 3], [f32; 3]) {
        ([128.0, 130.0, start_z], [128.0, 130.0, end_z])
    }

    #[test]
    fn a_coincident_ray_sits_a_quarter_metre_above_the_end() {
        let (start, end) = ray(22.0, 22.0);
        assert_eq!(
            rez_position(start, end, 0, false, false, 20.0),
            [128.0, 130.0, 22.25]
        );
    }

    #[test]
    fn water_wins_when_the_fallthrough_is_lower() {
        let (start, end) = ray(30.0, 10.0);
        assert_eq!(
            rez_position(start, end, 0, false, false, 20.0),
            [128.0, 130.0, 20.0]
        );
    }

    #[test]
    fn a_missing_target_keeps_the_ray_end() {
        let (start, end) = ray(30.0, 25.0);
        assert_eq!(rez_position(start, end, 0, true, false, 20.0), end);
    }

    #[test]
    fn a_known_target_falls_through_without_an_obb_hit() {
        let (start, end) = ray(30.0, 25.0);
        assert_eq!(
            rez_position(start, end, 0, true, true, 20.0),
            [128.0, 130.0, 25.25]
        );
    }

    #[test]
    fn an_intersection_or_a_zero_length_ray_keeps_the_quarter_metre_bump() {
        let (start, end) = ray(30.0, 25.0);
        assert_eq!(
            rez_position(start, end, 1, true, false, 20.0),
            [128.0, 130.0, 25.25]
        );
        assert_eq!(
            rez_position(end, end, 0, true, false, 20.0),
            [128.0, 130.0, 25.25]
        );
    }

    #[test]
    fn a_nil_target_with_a_real_ray_uses_the_bumped_end() {
        let (start, end) = ray(30.0, 25.0);
        assert_eq!(
            rez_position(start, end, 0, false, false, 20.0),
            [128.0, 130.0, 25.25]
        );
    }

    #[test]
    fn create_selected_follows_add_flags() {
        let mut request = box_request();
        request.add_flags = 0;
        let plain = build(&request, Uuid::from_u128(100), 1, [128.0, 130.0, 22.25]);
        assert!(!plain.selected);
        let flags = plain
            .update
            .expect("plain box")
            .block_for(Uuid::from_u128(100))
            .update_flags;
        assert_eq!(flags & CREATE_SELECTED, 0);
        request.add_flags = CREATE_SELECTED;
        let selected = build(&request, Uuid::from_u128(100), 1, [128.0, 130.0, 22.25]);
        assert!(selected.selected);
    }

    fn box_request() -> RezRequest {
        super::tests_request(0.5, CREATE_SELECTED)
    }

    #[test]
    fn clean_string_stops_at_the_first_break() {
        assert_eq!(clean_string("ab\rcd"), "ab");
        assert_eq!(clean_string("ab\ncd"), "ab");
        assert_eq!(clean_string("ab\0cd"), "ab");
        assert_eq!(clean_string("box"), "box");
    }

    #[test]
    fn a_default_box_matches_the_pin8_rez_bodies() {
        use std::path::Path;

        let owner = Uuid::from_u128(100);
        let prim = Uuid::from_u128(1);
        let request = box_request();
        let position = rez_position(
            request.ray_start,
            request.ray_end,
            request.ray_end_is_intersection,
            !request.ray_target.is_nil(),
            false,
            DEFAULT_WATER_HEIGHT,
        );
        let built = build(&request, owner, 1, position);
        let update = built.update.expect("default box encodes");
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/rez-prim");
        let mut first = update.block_for(owner);
        alias_update(&mut first, owner, prim);
        assert_eq!(
            encode_block(&first),
            std::fs::read(dir.join("update-1.bin")).unwrap()
        );
        let mut second = update.block_for(owner);
        alias_update(&mut second, owner, prim);
        assert_eq!(
            encode_block(&second),
            std::fs::read(dir.join("update-2.bin")).unwrap()
        );

        let mut part = built.part;
        part.uuid = prim;
        part.owner_id = owner;
        part.last_owner_id = owner;
        part.rezzer_id = owner;
        part.creator_id = owner.to_string();
        part.creation_date = 0;
        assert_eq!(
            properties_body(&part),
            std::fs::read(dir.join("object-1.bin")).unwrap()
        );
        part.name = "Ferroan Box".to_owned();
        part.description = "rez prim".to_owned();
        assert_eq!(
            properties_body(&part),
            std::fs::read(dir.join("object-2.bin")).unwrap()
        );
        let physics =
            crate::object_properties::physics_event(&[crate::object_properties::physics_of(&part)]);
        assert_eq!(physics, std::fs::read(dir.join("physics-1.xml")).unwrap());
    }

    fn alias_update(
        block: &mut ferroan_protocol::msgs::object_update::ObjectData,
        owner: Uuid,
        prim: Uuid,
    ) {
        block.id = 1;
        block.full_id = prim;
        block.crc = 0;
        block.owner_id = alias_uuid(block.owner_id, owner, prim);
    }

    fn alias_uuid(id: Uuid, owner: Uuid, prim: Uuid) -> Uuid {
        if id.is_nil() {
            id
        } else if id == owner {
            Uuid::from_u128(100)
        } else if id == prim {
            prim
        } else {
            panic!("unexpected id {id}");
        }
    }

    fn encode_block(block: &ferroan_protocol::msgs::object_update::ObjectData) -> Vec<u8> {
        let mut writer = Writer::new();
        block.encode(&mut writer);
        writer.buf
    }

    fn properties_body(part: &crate::ObjectPart) -> Vec<u8> {
        let block = crate::object_properties::object_block(part, part);
        let mut body = vec![1];
        body.extend(block);
        body
    }
}
