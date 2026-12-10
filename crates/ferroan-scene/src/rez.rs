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
// SPDX-License-Identifier: MIT
//
// Ported from Scene.cs (GetNewRezLocation, AddNewPrim), Scene.PacketHandlers.cs
// (SelectPrim, DeselectPrim), SceneGraph.cs (PrimName, PrimDescription,
// GetClosestIntersectingPrim), SceneObjectPart.cs (TestIntersectionOBB),
// SceneObjectGroup.cs (TestIntersection, GetWorldPosition, GetWorldRotation),
// LLClientView.cs (HandleObjectAdd, GetShapeFromAddPacket, CreatePrimUpdateBlock,
// SendAlertMessage), VegetationModule.cs (CreateEntity, AdaptTree),
// UserManagementModule.cs (GetUserUUI) and Util.cs (CleanString)
// at Tranquillity c401bceecd1684832ae8ba86a31b5ee01a4ded7b.

//! A new prim from `ObjectAdd`. The geometric ray is ported. `GetNewRezLocation`'s
//! filtered physics ray (P3.16b) is ported in `ferroan-physics`
//! (`rez_ray::rez_block`, `rez_ray::rez_placement`); composing it into this
//! placement is the live-switch row's work, so the terrain rule below is
//! still what a rez gets.

use std::time::{SystemTime, UNIX_EPOCH};

use ferroan_types::{PERM_ALL_AND_EXPORT, PERM_MOVE, PERM_TRANSFER};
use uuid::Uuid;

use crate::ObjectPart;
use crate::prim_update::{LinksetUpdateFlags, PrimUpdateError, StoredPrimUpdate};
use crate::xml::blank_part;

/// `PrimFlags.CreateSelected`.
pub(crate) const CREATE_SELECTED: u32 = 2;
/// `PrimFlags.Phantom`. `VegetationModule.CreateEntity` sets it on grass and trees.
const PHANTOM: u32 = 0x400;
/// `PCode.Grass`, `PCode.NewTree` and `PCode.Tree`. The default region registers
/// `VegetationModule` for these three.
const PCODE_GRASS: u8 = 95;
const PCODE_NEW_TREE: u8 = 111;
const PCODE_TREE: u8 = 255;
/// `Tree.Cypress1` and `Tree.Cypress2` (`EnumsPrimitive.cs`).
const CYPRESS_1: u8 = 7;
const CYPRESS_2: u8 = 8;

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
pub(crate) const OBJECT_ADD_SCALE: [f32; 3] = [0.5; 3];
/// `AddNewPrim` sends this when `CanRezObject` refuses the point.
pub(crate) const DENIED_REZ: &str = "You cannot create objects here.";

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

/// The inputs `GetNewRezLocation` reads besides the unused bypass flag.
///
/// `known` is the part named by `RayTargetID` when this scene has it. `scene`
/// is every other part, and is read only when that id is set and unknown.
pub(crate) struct Placement<'a> {
    pub ray_start: [f32; 3],
    pub ray_end: [f32; 3],
    pub ray_end_is_intersection: u8,
    pub target_set: bool,
    pub known: Option<&'a crate::obb::TracePart>,
    pub scene: &'a [crate::obb::TracePart],
    pub water_height: f32,
    /// The `scale` argument: [`OBJECT_ADD_SCALE`] for `AddNewPrim`, the
    /// bounding box for a rez from inventory (`InventoryAccessModule.cs` 986).
    pub scale: [f32; 3],
}

/// `GetNewRezLocation` without the physics ray.
///
/// `bypass_raycast` is unused. A zero-length ray and an intersection flag fall
/// through to `RayEnd` plus half the placement scale's Z. A known target that
/// the box hits is the intersection plus the face normal times half the scale
/// on the hit face's axis (0.25 for `AddNewPrim`'s 0.5). A miss falls through
/// to that bump. An unknown target uses
/// `GetClosestIntersectingPrim`: a hit is the intersection point, and a miss is
/// `RayEnd` with no bump. Water, when the ray crosses it downward, replaces a
/// lower point.
///
/// This is `GetNewRezLocation` from the geometric trace on (`Scene.cs`
/// 2595–2666), which is also what a miss of the filtered physics ray falls
/// through to. That ray is P3.16b: `ferroan_physics::rez_block` gates it and
/// gives its direction and length, and `ferroan_physics::rez_placement`
/// selects the hit and offsets it. C# runs it first (`Scene.cs` 2535–2594),
/// so a hit is the placement and this rule only answers a miss. Wiring it
/// into `frame.rs`'s `add_prim` is the live-switch row's work; `basicphysics`
/// does not support the filtered ray, which is why the P2.8a capture has no
/// ray either.
pub(crate) fn rez_position(place: Placement<'_>) -> [f32; 3] {
    let dir = [
        place.ray_end[0] - place.ray_start[0],
        place.ray_end[1] - place.ray_start[1],
        place.ray_end[2] - place.ray_start[2],
    ];
    let mut water = [0.0, 0.0, MIN_SIMULATION_HEIGHT];
    if place.ray_start[2] > place.water_height
        && place.ray_end[2] < place.water_height
        && dir[2] != 0.0
    {
        let ratio = (place.water_height - place.ray_start[2]) / dir[2];
        water = [
            place.ray_start[0] + ratio * dir[0],
            place.ray_start[1] + ratio * dir[1],
            place.water_height,
        ];
    }
    let dist_sq = dir[0] * dir[0] + dir[1] * dir[1] + dir[2] * dir[2];
    if place.ray_end_is_intersection != 1 && dist_sq != 0.0 && place.target_set {
        let direction = crate::obb::unit_direction(dir);
        if let Some(known) = place.known {
            if let Some(hit) =
                crate::obb::intersect_obb(place.ray_start, direction, known, true, false)
            {
                // `ScaleOffset`: the scale on the last non-zero axis of the
                // face's local normal, 0.5 when none is (2617–2625).
                let mut scale_offset = 0.5f32;
                if hit.aa_face[0] != 0.0 {
                    scale_offset = place.scale[0];
                }
                if hit.aa_face[1] != 0.0 {
                    scale_offset = place.scale[1];
                }
                if hit.aa_face[2] != 0.0 {
                    scale_offset = place.scale[2];
                }
                let mut pos = hit.ipoint;
                let offset = scale_offset.abs() / 2.0;
                pos[0] += hit.normal[0] * offset;
                pos[1] += hit.normal[1] * offset;
                pos[2] += hit.normal[2] * offset;
                return higher(pos, water);
            }
        } else if let Some(hit) = crate::obb::closest_prim(place.ray_start, direction, place.scene)
        {
            return higher(hit.ipoint, water);
        } else {
            return higher(place.ray_end, water);
        }
    }
    let mut pos = place.ray_end;
    pos[2] += place.scale[2] / 2.0;
    higher(pos, water)
}

/// `UserManagementModule.GetUserUUI`. No user record, or a last name that does
/// not start with `@`, is the uuid text. A hypergrid last name is
/// `uuid;home;name`. A dotted first name keeps only the first two segments.
pub(crate) fn creator_uui(
    owner: Uuid,
    first: Option<&str>,
    last: Option<&str>,
    home: Option<&str>,
) -> String {
    let (Some(first), Some(last)) = (first, last) else {
        return owner.to_string();
    };
    if !last.starts_with('@') {
        return owner.to_string();
    }
    let mut segments = first.split('.');
    let name = match (segments.next(), segments.next()) {
        (Some(left), Some(right)) if first.contains('.') => format!("{left} {right}"),
        _ => format!("{first} {last}"),
    };
    format!("{owner};{};{name}", home.unwrap_or(""))
}

fn higher(pos: [f32; 3], water: [f32; 3]) -> [f32; 3] {
    if water[2] > pos[2] { water } else { pos }
}

/// Grass, a new tree, or a tree. `Scene.AddNewPrim` sends these to
/// `VegetationModule.CreateEntity` because that module is registered by default.
pub(crate) fn is_vegetation(pcode: u8) -> bool {
    matches!(pcode, PCODE_GRASS | PCODE_NEW_TREE | PCODE_TREE)
}

/// `AdaptTree`. Cypress species use height 20. Every other tree uses 8.
/// Grass is not scaled. The shape is the same object the group stores.
fn adapt_tree(scale: &mut [f32; 3], state: u8) {
    let height = if state == CYPRESS_1 || state == CYPRESS_2 {
        20.0
    } else {
        8.0
    };
    scale[0] *= 8.0;
    scale[1] *= 8.0;
    scale[2] *= height;
}

/// `AddNewPrim` after the rez check. Material stays wood. The texture is plywood.
/// `position` is the point `GetNewRezLocation` already returned.
///
/// Grass and trees take the vegetation path: phantom, the adapted scale written
/// onto the shape, and no `CreateSelected`. `AddNewSceneObject` still clamps
/// that scale when ClampPrimSize is set. Creator identification and the full
/// update still run for both paths. Agent preferences stay unset.
pub(crate) fn build(
    request: &RezRequest,
    owner: Uuid,
    local_id: u32,
    position: [f32; 3],
) -> BuiltPrim {
    let mut part = blank_part();
    part.uuid = Uuid::new_v4();
    part.local_id = local_id;
    part.name = "Object".to_owned();
    part.creation_date = unix_seconds();
    part.owner_id = owner;
    part.last_owner_id = owner;
    part.rezzer_id = owner;
    part.creator_id = creator_uui(owner, None, None, None);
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
    let vegetation = is_vegetation(request.pcode);
    if vegetation {
        part.flags |= PHANTOM;
        if request.pcode != PCODE_GRASS {
            adapt_tree(&mut part.shape.scale, request.state);
        }
    }
    // The default path honours CreateSelected. CreateEntity does not.
    let selected = !vegetation && request.add_flags & CREATE_SELECTED != 0;
    let linkset = LinksetUpdateFlags::from_parts(&part, &[]);
    let update = StoredPrimUpdate::from_rez(&part, &linkset, local_id, selected);
    BuiltPrim {
        part,
        update,
        selected,
        position,
    }
}

pub(crate) fn unix_seconds() -> i32 {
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

    fn placed(
        start: [f32; 3],
        end: [f32; 3],
        intersection: u8,
        target_set: bool,
        known: Option<&crate::obb::TracePart>,
        scene: &[crate::obb::TracePart],
    ) -> [f32; 3] {
        rez_position(Placement {
            ray_start: start,
            ray_end: end,
            ray_end_is_intersection: intersection,
            target_set,
            known,
            scene,
            water_height: 20.0,
            scale: OBJECT_ADD_SCALE,
        })
    }

    fn box_at(position: [f32; 3]) -> crate::obb::TracePart {
        crate::obb::TracePart {
            position,
            rotation: [0.0, 0.0, 0.0, 1.0],
            scale: [0.5, 0.5, 0.5],
        }
    }

    #[test]
    fn a_coincident_ray_sits_a_quarter_metre_above_the_end() {
        let (start, end) = ray(22.0, 22.0);
        assert_eq!(
            placed(start, end, 0, false, None, &[]),
            [128.0, 130.0, 22.25]
        );
    }

    #[test]
    fn water_wins_when_the_fallthrough_is_lower() {
        let (start, end) = ray(30.0, 10.0);
        assert_eq!(
            placed(start, end, 0, false, None, &[]),
            [128.0, 130.0, 20.0]
        );
    }

    #[test]
    fn a_missing_target_keeps_the_ray_end() {
        let (start, end) = ray(30.0, 25.0);
        assert_eq!(placed(start, end, 0, true, None, &[]), end);
    }

    #[test]
    fn a_known_target_falls_through_without_an_obb_hit() {
        let known = box_at([0.0, 0.0, 0.0]);
        let start = [100.0, 0.0, 0.0];
        let end = [110.0, 0.0, 0.0];
        assert_eq!(
            placed(start, end, 0, true, Some(&known), &[]),
            [110.0, 0.0, 0.25]
        );
    }

    #[test]
    fn a_known_target_hit_offsets_along_the_normal() {
        let known = box_at([200.0, 40.0, 22.25]);
        let start = [200.0, 40.0, 40.0];
        let end = [200.0, 40.0, 10.0];
        assert_eq!(
            placed(start, end, 0, true, Some(&known), &[]),
            [200.0, 40.0, 22.75]
        );
    }

    #[test]
    fn a_scene_hit_uses_the_point_without_the_offset() {
        let scene = [box_at([200.0, 40.0, 22.25])];
        let start = [200.0, 40.0, 40.0];
        let end = [200.0, 40.0, 10.0];
        assert_eq!(
            placed(start, end, 0, true, None, &scene),
            [200.0, 40.0, 22.5]
        );
    }

    #[test]
    fn an_intersection_or_a_zero_length_ray_keeps_the_quarter_metre_bump() {
        let (start, end) = ray(30.0, 25.0);
        let scene = [box_at([128.0, 130.0, 22.25])];
        assert_eq!(
            placed(start, end, 1, true, None, &scene),
            [128.0, 130.0, 25.25]
        );
        assert_eq!(
            placed(end, end, 0, true, None, &scene),
            [128.0, 130.0, 25.25]
        );
    }

    #[test]
    fn a_nil_target_with_a_real_ray_uses_the_bumped_end() {
        let (start, end) = ray(30.0, 25.0);
        let scene = [box_at([128.0, 130.0, 22.25])];
        assert_eq!(
            placed(start, end, 0, false, None, &scene),
            [128.0, 130.0, 25.25]
        );
    }

    #[test]
    fn a_hypergrid_creator_uses_the_first_two_name_segments() {
        let owner = Uuid::from_u128(100);
        assert_eq!(creator_uui(owner, None, None, None), owner.to_string());
        assert_eq!(
            creator_uui(owner, Some("Ada"), Some("Resident"), Some("http://home")),
            owner.to_string()
        );
        assert_eq!(
            creator_uui(
                owner,
                Some("Ada"),
                Some("@hg.example"),
                Some("http://hg.example")
            ),
            format!("{owner};http://hg.example;Ada @hg.example")
        );
        assert_eq!(
            creator_uui(
                owner,
                Some("Ada.Wong.Extra"),
                Some("@hg.example"),
                Some("http://hg.example")
            ),
            format!("{owner};http://hg.example;Ada Wong")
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
        let position = rez_position(Placement {
            ray_start: request.ray_start,
            ray_end: request.ray_end,
            ray_end_is_intersection: request.ray_end_is_intersection,
            target_set: !request.ray_target.is_nil(),
            known: None,
            scene: &[],
            water_height: DEFAULT_WATER_HEIGHT,
            scale: OBJECT_ADD_SCALE,
        });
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

    fn vegetation(pcode: u8, state: u8) -> BuiltPrim {
        let mut request = tests_request(0.5, CREATE_SELECTED);
        request.pcode = pcode;
        request.state = state;
        build(&request, Uuid::from_u128(1), 7, [128.0, 130.0, 22.25])
    }

    #[test]
    fn a_tree_is_phantom_unselected_and_scaled_by_eight() {
        let built = vegetation(PCODE_TREE, 0);
        assert!(!built.selected);
        assert_eq!(built.part.flags & PHANTOM, PHANTOM);
        assert_eq!(built.part.shape.scale, [4.0, 4.0, 4.0]);
        assert!(built.update.is_ok());
        assert_eq!(built.part.creator_id, Uuid::from_u128(1).to_string());
    }

    #[test]
    fn a_cypress_scales_its_height_by_twenty() {
        let built = vegetation(PCODE_TREE, CYPRESS_1);
        assert_eq!(built.part.shape.scale, [4.0, 4.0, 10.0]);
        assert_eq!(built.part.flags & PHANTOM, PHANTOM);
        assert!(!built.selected);
        let second = vegetation(PCODE_TREE, CYPRESS_2);
        assert_eq!(second.part.shape.scale, [4.0, 4.0, 10.0]);
    }

    #[test]
    fn grass_keeps_the_requested_scale_and_is_phantom() {
        let built = vegetation(PCODE_GRASS, 1);
        assert_eq!(built.part.shape.scale, [0.5, 0.5, 0.5]);
        assert_eq!(built.part.flags & PHANTOM, PHANTOM);
        assert!(!built.selected);
        assert!(built.update.is_ok());
    }

    #[test]
    fn a_new_tree_uses_the_same_adaptation() {
        let built = vegetation(PCODE_NEW_TREE, 0);
        assert_eq!(built.part.shape.scale, [4.0, 4.0, 4.0]);
        assert_eq!(built.part.flags & PHANTOM, PHANTOM);
        assert!(!built.selected);
    }
}
