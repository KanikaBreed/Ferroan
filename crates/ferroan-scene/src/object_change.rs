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
// Ported to Rust for Ferroan from
//   Source/OpenSim.Region.ClientStack.LindenUDP/LLClientView.cs
//     (HandleMultipleObjUpdate)
//   Source/OpenSim.Region.Framework/Scenes/SceneGraph.cs (ClientChangeObject)
//   Source/OpenSim.Region.Framework/Scenes/SceneObjectGroup.cs
//     (doChangeObject, GroupResize, UpdateRootPosition, UpdateRootRotation,
//      UpdateGroupPosition, UpdateRotation)
//   Source/OpenSim.Region.Framework/Scenes/SceneObjectPart.cs (Resize)
//   Source/OpenSim.Framework/ObjectChangeData.cs
//   OpenMetaverse.Types/Quaternion.cs (FromBytes, Inverse, operator*)
//   OpenMetaverse.Types/Vector3.cs (Vector3 * Quaternion)
//   OpenMetaverse.Types/Utils.cs (Clamp)
//   KanikaBreed/OpenSim-Tranquillity @ c401bceecd1684832ae8ba86a31b5ee01a4ded7b
//   OpenSim-NGC/libopenmetaverse @ a3596616c1c8cf23d2cfb9c71e0b0b4dd36d7d6b
// Ferroan changes: Copyright (c) 2026 Ferroan contributors,
// SPDX-License-Identifier: MIT

//! `MultipleObjectUpdate` for one linkset.
//!
//! The handler decodes the fourteen types Pin8 acts on. A short block is
//! ignored: C# `Vector3(byte[], int)` reads twelve bytes with no length check.
//! `ClientChangeObject` rewrites two group-scale types when the viewer can
//! edit, and otherwise keeps a group move or rotation only when the viewer
//! can move the object. `doChangeObject` then writes the linkset. A position
//! outside the region does not move the root: the `AbsolutePosition` setter
//! (`SceneObjectGroup.cs` 931–957 at Pin10) starts a crossing instead, and
//! [`Applied::cross`] names the position the crossing is for.

/// `ObjectChangeType.Position`.
const POSITION: u8 = 0x01;
/// `ObjectChangeType.Rotation`.
const ROTATION: u8 = 0x02;
/// `ObjectChangeType.Scale`. Crate-visible: the scene-call write path
/// (Q432c's `llSetScale`) builds the scale change directly, the one kind a
/// script's own call can name.
pub(crate) const SCALE: u8 = 0x04;
/// `ObjectChangeType.Group`.
const GROUP: u8 = 0x08;

/// One `MultipleObjectUpdate` `ObjectData` block.
#[derive(Clone, Debug)]
pub struct PrimEdit {
    pub local_id: u32,
    pub kind: u8,
    pub data: Vec<u8>,
}

/// What `ClientChangeObject` already decided for this viewer.
#[derive(Clone, Copy, Debug)]
pub(crate) struct EditDecision {
    pub can_edit: bool,
    pub can_move: bool,
    /// `CanObjectEntry` for a group position. A single-prim move does not ask.
    pub can_entry: bool,
}

/// One decoded `ObjectData` block.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Change {
    pub kind: u8,
    pub position: [f32; 3],
    pub rotation: [f32; 4],
    pub scale: [f32; 3],
}

/// The limits `Resize` and `GroupResize` read from the physics actor.
#[derive(Clone, Copy, Debug)]
pub(crate) struct ScaleLimits {
    pub min: f32,
    pub max: f32,
}

/// One part. The root is `parts[0]`. Position is `AbsolutePosition` on the
/// root and unused on a child. Offset is `OffsetPosition`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct LinkPart {
    pub local_id: u32,
    pub position: [f32; 3],
    pub offset: [f32; 3],
    pub rotation: [f32; 4],
    pub scale: [f32; 3],
}

/// A viewer update `doChangeObject` schedules.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Offer {
    Terse(u32),
    Full(u32),
}

/// The linkset after one block, and the updates to send.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Applied {
    pub offers: Vec<Offer>,
    pub changed: bool,
    /// The root position outside the region that the `AbsolutePosition`
    /// setter refused. The frame starts a crossing to it. An attachment never
    /// crosses (`IsAttachmentCheckFull`).
    pub cross: Option<[f32; 3]>,
}

/// `HandleMultipleObjUpdate`'s switch. `None` is an unknown type or a block
/// shorter than the vectors it reads.
pub(crate) fn decode(kind: u8, data: &[u8]) -> Option<Change> {
    let mut change = Change {
        kind: 0,
        position: [0.0; 3],
        rotation: [0.0, 0.0, 0.0, 1.0],
        scale: [0.0; 3],
    };
    match kind {
        1 => {
            change.position = vec3_at(data, 0)?;
            change.kind = POSITION;
        }
        2 => {
            change.rotation = quat_packed(data, 0)?;
            change.kind = ROTATION;
        }
        3 => {
            change.position = vec3_at(data, 0)?;
            change.rotation = quat_packed(data, 12)?;
            change.kind = POSITION | ROTATION;
        }
        4 => {
            change.scale = vec3_at(data, 0)?;
            change.kind = SCALE;
        }
        0x14 => {
            change.scale = vec3_at(data, 0)?;
            change.kind = SCALE | 0x10;
        }
        5 => {
            change.position = vec3_at(data, 0)?;
            change.scale = vec3_at(data, 12)?;
            change.kind = POSITION | SCALE;
        }
        0x15 => {
            change.position = vec3_at(data, 0)?;
            change.scale = vec3_at(data, 12)?;
            change.kind = POSITION | SCALE | 0x10;
        }
        9 => {
            change.position = vec3_at(data, 0)?;
            change.kind = GROUP | POSITION;
        }
        0x0A => {
            change.rotation = quat_packed(data, 0)?;
            change.kind = GROUP | ROTATION;
        }
        0x0B => {
            change.position = vec3_at(data, 0)?;
            change.rotation = quat_packed(data, 12)?;
            change.kind = GROUP | POSITION | ROTATION;
        }
        0x0C => {
            change.scale = vec3_at(data, 0)?;
            change.kind = GROUP | SCALE;
        }
        0x0D => {
            change.position = vec3_at(data, 0)?;
            change.scale = vec3_at(data, 12)?;
            change.kind = GROUP | POSITION | SCALE;
        }
        0x1C => {
            change.scale = vec3_at(data, 0)?;
            change.kind = GROUP | SCALE | 0x10;
        }
        0x1D => {
            change.position = vec3_at(data, 0)?;
            change.scale = vec3_at(data, 12)?;
            change.kind = GROUP | POSITION | SCALE | 0x10;
        }
        _ => return None,
    }
    Some(change)
}

/// Apply one decoded block. `region` is the region's X and Y size in metres.
/// A root position outside that square is left where it was.
pub(crate) fn apply(
    parts: &mut [LinkPart],
    addressed: u32,
    mut change: Change,
    decision: EditDecision,
    limits: ScaleLimits,
    region: [f32; 2],
    attachment: bool,
) -> Applied {
    let Some(kind) = authorize(change.kind, decision) else {
        return Applied {
            offers: Vec::new(),
            changed: false,
            cross: None,
        };
    };
    change.kind = kind;
    let Some(index) = parts.iter().position(|part| part.local_id == addressed) else {
        return Applied {
            offers: Vec::new(),
            changed: false,
            cross: None,
        };
    };
    let mut offers = Vec::new();
    let mut changed = false;
    let mut cross = None;
    let group = change.kind & GROUP != 0;
    if group {
        cross = apply_group(
            parts,
            &change,
            decision.can_entry,
            limits,
            region,
            attachment,
            &mut offers,
            &mut changed,
        );
    } else if index == 0 {
        cross = apply_root(
            parts,
            &change,
            limits,
            region,
            attachment,
            &mut offers,
            &mut changed,
        );
    } else {
        apply_child(
            parts,
            index,
            &change,
            limits,
            attachment,
            &mut offers,
            &mut changed,
        );
    }
    if attachment {
        cross = None;
    }
    Applied {
        offers,
        changed,
        cross,
    }
}

/// `ClientChangeObject`. Two group-scale types become single-prim scales.
/// Without edit, a group move or rotation keeps only those bits.
fn authorize(kind: u8, decision: EditDecision) -> Option<u8> {
    if decision.can_edit {
        let mut kind = kind;
        if kind == GROUP | SCALE {
            kind = SCALE;
        }
        if kind == GROUP | POSITION | SCALE {
            kind = POSITION | SCALE;
        }
        return Some(kind);
    }
    if kind & GROUP != 0 && kind & (POSITION | ROTATION) != 0 && decision.can_move {
        return Some(kind & (GROUP | POSITION | ROTATION));
    }
    None
}

#[allow(clippy::too_many_arguments)]
fn apply_group(
    parts: &mut [LinkPart],
    change: &Change,
    can_entry: bool,
    limits: ScaleLimits,
    region: [f32; 2],
    attachment: bool,
    offers: &mut Vec<Offer>,
    changed: &mut bool,
) -> Option<[f32; 3]> {
    let mut cross = None;
    let pose = change.kind & (ROTATION | POSITION) != 0;
    if pose && change.kind & ROTATION != 0 {
        update_rotation(&mut parts[0], change.rotation, attachment, offers, changed);
    }
    if pose && change.kind & POSITION != 0 {
        if attachment || can_entry {
            cross = set_root_position(parts, change.position, region);
            *changed = true;
        }
        // The position was refused: the terse update snaps the viewer back.
        schedule_group_terse(parts, attachment, offers);
        *changed = true;
    }
    if change.kind & SCALE != 0 {
        group_resize(parts, change.scale, limits);
        schedule_group_full(parts, offers);
        *changed = true;
    }
    cross
}

fn apply_root(
    parts: &mut [LinkPart],
    change: &Change,
    limits: ScaleLimits,
    region: [f32; 2],
    attachment: bool,
    offers: &mut Vec<Offer>,
    changed: &mut bool,
) -> Option<[f32; 3]> {
    let mut cross = None;
    if change.kind & ROTATION != 0 {
        update_root_rotation(parts, change.rotation);
        schedule_group_full(parts, offers);
        *changed = true;
    }
    if change.kind & POSITION != 0 {
        cross = update_root_position(parts, change.position, region);
        schedule_group_terse(parts, attachment, offers);
        *changed = true;
    }
    if change.kind & SCALE != 0 {
        resize(&mut parts[0], change.scale, limits);
        schedule(offers, Offer::Full(parts[0].local_id), attachment, false);
        *changed = true;
    }
    cross
}

fn apply_child(
    parts: &mut [LinkPart],
    index: usize,
    change: &Change,
    limits: ScaleLimits,
    attachment: bool,
    offers: &mut Vec<Offer>,
    changed: &mut bool,
) {
    let local_id = parts[index].local_id;
    if change.kind & POSITION != 0 {
        parts[index].offset = change.position;
        schedule(offers, Offer::Terse(local_id), attachment, true);
        *changed = true;
    }
    if change.kind & ROTATION != 0 {
        update_rotation(
            &mut parts[index],
            change.rotation,
            attachment,
            offers,
            changed,
        );
    }
    if change.kind & SCALE != 0 {
        resize(&mut parts[index], change.scale, limits);
        schedule(offers, Offer::Full(local_id), attachment, false);
        *changed = true;
    }
}

/// `UpdateRootPosition`: the children's offsets move before the setter runs,
/// so a crossing root sends them already shifted, as C# does.
fn update_root_position(
    parts: &mut [LinkPart],
    new_pos: [f32; 3],
    region: [f32; 2],
) -> Option<[f32; 3]> {
    let old = add(parts[0].position, parts[0].offset);
    let diff = vec_mul_quat(sub(old, new_pos), quat_inverse(parts[0].rotation));
    for child in parts.iter_mut().skip(1) {
        child.offset = add(child.offset, diff);
    }
    set_root_position(parts, new_pos, region)
}

/// The `AbsolutePosition` setter. Outside the region the root stays where it
/// is, and a position `PositionIsInCurrentRegion` refuses is returned for the
/// crossing. A NaN coordinate is neither: the root stays and nothing crosses.
fn set_root_position(
    parts: &mut [LinkPart],
    new_pos: [f32; 3],
    region: [f32; 2],
) -> Option<[f32; 3]> {
    if in_region(new_pos, region) {
        parts[0].position = new_pos;
        return None;
    }
    past_border(new_pos, region).then_some(new_pos)
}

/// `!Scene.PositionIsInCurrentRegion` (`Scene.cs` 3074–3085 at Pin10).
fn past_border(position: [f32; 3], region: [f32; 2]) -> bool {
    position[0] < 0.0 || position[0] >= region[0] || position[1] < 0.0 || position[1] >= region[1]
}

fn update_root_rotation(parts: &mut [LinkPart], rot: [f32; 4]) {
    let transform = quat_mul(quat_inverse(rot), parts[0].rotation);
    parts[0].rotation = rot;
    for child in parts.iter_mut().skip(1) {
        child.rotation = quat_mul(transform, child.rotation);
        child.offset = vec_mul_quat(child.offset, transform);
    }
}

fn update_rotation(
    part: &mut LinkPart,
    rot: [f32; 4],
    attachment: bool,
    offers: &mut Vec<Offer>,
    changed: &mut bool,
) {
    if part.rotation == rot {
        return;
    }
    part.rotation = rot;
    schedule(offers, Offer::Terse(part.local_id), attachment, true);
    *changed = true;
}

fn resize(part: &mut LinkPart, mut scale: [f32; 3], limits: ScaleLimits) {
    for axis in &mut scale {
        *axis = utils_clamp(*axis, limits.min, limits.max);
    }
    part.scale = scale;
}

/// The pin's `llScaleByFactor` write (`LSLSystemAPI.cs` 2049-2076 at Pin10,
/// Q498): the whole group scales by one factor, or nothing does. The pin
/// checks every part first — any axis of `part.Scale * factor` outside
/// [0.01, 64] answers 0 with nothing written, and the comparisons are strict,
/// so a product exactly at a bound passes — and only then resizes every part
/// (`Resize` clamps again to the scene's limits, 3304-3327) and scales every
/// non-root part's `OffsetPosition` by the factor. The factor itself is the
/// caller's check: at or below zero the pin answers 0 before it reads a part,
/// and a NaN factor passes both of the pin's tests (every comparison with it
/// is false), so it rides the clamp to the limit exactly as `llSetScale`'s
/// NaN axis does. Each part's resize schedules that part's full update, as
/// `ScheduleFullUpdate` does, and the group's own `ScheduleGroupForFullUpdate`
/// carries the same per-part work, so the offers are one `Full` per part.
/// `None` is the pin's 0: the group stays exactly as it was.
pub(crate) fn scale_by_factor(
    parts: &mut [LinkPart],
    factor: f32,
    limits: ScaleLimits,
) -> Option<Applied> {
    if parts.is_empty() {
        // The pin's group always holds its root; an empty slice is the
        // refusal's shape rather than a silent success.
        return None;
    }
    // The pin's check loop (2058-2064): every part, every axis, before any
    // write. A NaN product compares false against both bounds and passes, as
    // in the pin.
    for part in parts.iter() {
        for value in &part.scale {
            let grown = *value * factor;
            if grown < 0.01 || grown > 64.0 {
                return None;
            }
        }
    }
    let mut offers = Vec::new();
    for (index, part) in parts.iter_mut().enumerate() {
        for value in &mut part.scale {
            *value = utils_clamp(*value * factor, limits.min, limits.max);
        }
        if index != 0 {
            // The pin scales the non-root parts' `OffsetPosition` (2070-2071);
            // the root's offset is not its position and stays.
            for value in &mut part.offset {
                *value *= factor;
            }
        }
        schedule(&mut offers, Offer::Full(part.local_id), false, false);
    }
    Some(Applied {
        offers,
        changed: true,
        cross: None,
    })
}

fn group_resize(parts: &mut [LinkPart], requested: [f32; 3], limits: ScaleLimits) {
    let mut factor = [0.0; 3];
    for axis in 0..3 {
        let scale = utils_clamp(requested[axis], limits.min, limits.max);
        factor[axis] = scale / parts[0].scale[axis];
    }
    for child in parts.iter().skip(1) {
        for axis in 0..3 {
            let grown = child.scale[axis] * factor[axis];
            if grown > limits.max || grown < limits.min {
                let limit = if grown > limits.max {
                    limits.max
                } else {
                    limits.min
                };
                let shrink = (limit / child.scale[axis]) / factor[axis];
                factor[0] *= shrink;
                factor[1] *= shrink;
                factor[2] *= shrink;
            }
        }
    }
    for axis in 0..3 {
        parts[0].scale[axis] *= factor[axis];
    }
    for child in parts.iter_mut().skip(1) {
        for axis in 0..3 {
            child.offset[axis] *= factor[axis];
            child.scale[axis] *= factor[axis];
        }
    }
}

fn schedule_group_terse(parts: &[LinkPart], attachment: bool, offers: &mut Vec<Offer>) {
    for part in parts {
        schedule(offers, Offer::Terse(part.local_id), attachment, true);
    }
}

fn schedule_group_full(parts: &[LinkPart], offers: &mut Vec<Offer>) {
    for part in parts {
        schedule(offers, Offer::Full(part.local_id), false, false);
    }
}

/// An attachment's terse update is sent as a full update.
fn schedule(offers: &mut Vec<Offer>, offer: Offer, attachment: bool, terse: bool) {
    let offer = if attachment && terse {
        match offer {
            Offer::Terse(id) | Offer::Full(id) => Offer::Full(id),
        }
    } else {
        offer
    };
    if !offers.contains(&offer) {
        offers.push(offer);
    }
}

fn in_region(position: [f32; 3], region: [f32; 2]) -> bool {
    position[0] >= 0.0 && position[0] < region[0] && position[1] >= 0.0 && position[1] < region[1]
}

fn vec3_at(data: &[u8], offset: usize) -> Option<[f32; 3]> {
    let end = offset.checked_add(12)?;
    let bytes = data.get(offset..end)?;
    Some([
        f32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]),
        f32::from_le_bytes([bytes[4], bytes[5], bytes[6], bytes[7]]),
        f32::from_le_bytes([bytes[8], bytes[9], bytes[10], bytes[11]]),
    ])
}

/// `Quaternion.FromBytes` with `normalized` true. W is rebuilt from X, Y and Z.
fn quat_packed(data: &[u8], offset: usize) -> Option<[f32; 4]> {
    let [x, y, z] = vec3_at(data, offset)?;
    let sum = 1.0 - x * x - y * y - z * z;
    let w = if sum > 1.0e-6 { sum.sqrt() } else { 0.0 };
    Some([x, y, z, w])
}

fn quat_mul(a: [f32; 4], b: [f32; 4]) -> [f32; 4] {
    if a[3].abs() > 1.0 - 1.0e-6 {
        return b;
    }
    if b[3].abs() > 1.0 - 1.0e-6 {
        return a;
    }
    [
        a[3] * b[0] + a[0] * b[3] + a[1] * b[2] - a[2] * b[1],
        a[3] * b[1] + a[1] * b[3] + a[2] * b[0] - a[0] * b[2],
        a[3] * b[2] + a[2] * b[3] + a[0] * b[1] - a[1] * b[0],
        a[3] * b[3] - a[0] * b[0] - a[1] * b[1] - a[2] * b[2],
    ]
}

fn quat_inverse(q: [f32; 4]) -> [f32; 4] {
    let normsq = q[0] * q[0] + q[1] * q[1] + q[2] * q[2] + q[3] * q[3];
    if normsq < 1.0e-6 {
        return [0.0, 0.0, 0.0, 1.0];
    }
    let oonorm = -1.0 / normsq;
    [q[0] * oonorm, q[1] * oonorm, q[2] * oonorm, -q[3] * oonorm]
}

/// OpenMetaverse's `operator*(Vector3, Quaternion)` (`Vector3.cs` 1557-1582
/// at libopenmetaverse `a3596616`). Crate-visible beyond this module: the
/// look-at row's kept-left branch ([`crate::look_at`]) turns a unit vector by
/// the group rotation through the same operation, and one transcription keeps
/// the two from drifting.
pub(crate) fn vec_mul_quat(vec: [f32; 3], rot: [f32; 4]) -> [f32; 3] {
    let (x, y, z, w) = (rot[0], rot[1], rot[2], rot[3]);
    let (x2, y2, z2) = (x + x, y + y, z + z);
    let wx2 = w * x2;
    let wy2 = w * y2;
    let wz2 = w * z2;
    let xx2 = x * x2;
    let xy2 = x * y2;
    let xz2 = x * z2;
    let yy2 = y * y2;
    let yz2 = y * z2;
    let zz2 = z * z2;
    let (vx, vy, vz) = (vec[0], vec[1], vec[2]);
    [
        vx * (1.0 - yy2 - zz2) + vy * (xy2 - wz2) + vz * (xz2 + wy2),
        vx * (xy2 + wz2) + vy * (1.0 - xx2 - zz2) + vz * (yz2 - wx2),
        vx * (xz2 - wy2) + vy * (yz2 + wx2) + vz * (1.0 - xx2 - yy2),
    ]
}

fn add(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}

fn sub(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

/// OpenMetaverse's `Utils.Clamp` (`OpenMetaverse.Types/Utils.cs` 87-90 at
/// libopenmetaverse `a3596616c` — the class `SceneObjectPart.Resize`'s
/// `using OpenMetaverse;` resolves to; the generic `Util.Clamp<T>` at
/// `OpenSim.Framework/Util.cs` 644-653 is a different class `Resize` never
/// calls). The upper bound is tested first, so a NaN returns `max`.
fn utils_clamp(value: f32, min: f32, max: f32) -> f32 {
    if value < max { value.max(min) } else { max }
}

#[cfg(test)]
mod tests {
    use super::*;

    const REGION: [f32; 2] = [256.0, 256.0];
    const NONPHYS: ScaleLimits = ScaleLimits {
        min: 0.001,
        max: 256.0,
    };
    const PHYS: ScaleLimits = ScaleLimits {
        min: 0.01,
        max: 10.0,
    };

    fn edit() -> EditDecision {
        EditDecision {
            can_edit: true,
            can_move: true,
            can_entry: true,
        }
    }

    fn root(position: [f32; 3], scale: [f32; 3]) -> LinkPart {
        LinkPart {
            local_id: 1,
            position,
            offset: [0.0; 3],
            rotation: [0.0, 0.0, 0.0, 1.0],
            scale,
        }
    }

    fn child(offset: [f32; 3], scale: [f32; 3]) -> LinkPart {
        LinkPart {
            local_id: 2,
            position: [0.0; 3],
            offset,
            rotation: [0.0, 0.0, 0.0, 1.0],
            scale,
        }
    }

    fn run(
        parts: &mut [LinkPart],
        kind: u8,
        data: &[u8],
        decision: EditDecision,
        limits: ScaleLimits,
    ) -> Applied {
        let change = decode(kind, data).expect("decoded");
        apply(
            parts,
            parts[0].local_id,
            change,
            decision,
            limits,
            REGION,
            false,
        )
    }

    fn le3(value: [f32; 3]) -> Vec<u8> {
        let mut out = Vec::new();
        for axis in value {
            out.extend(axis.to_le_bytes());
        }
        out
    }

    #[test]
    fn a_short_block_and_an_unknown_type_are_ignored() {
        assert!(decode(1, &[0; 11]).is_none());
        assert!(decode(0x0E, &le3([1.0; 3])).is_none());
        let yaw = le3([0.0, 0.0, 0.5_f32.sqrt()]);
        let change = decode(2, &yaw).expect("rotation");
        assert!((change.rotation[3] - 0.5_f32.sqrt()).abs() < 1.0e-6);
    }

    #[test]
    fn moving_the_root_shifts_a_child_offset_and_a_later_rotation_does_too() {
        let mut parts = [
            root([10.0, 0.0, 0.0], [1.0; 3]),
            child([1.0, 0.0, 0.0], [1.0; 3]),
        ];
        let applied = run(&mut parts, 1, &le3([12.0, 0.0, 0.0]), edit(), NONPHYS);
        assert_eq!(parts[0].position, [12.0, 0.0, 0.0]);
        assert_eq!(parts[1].offset, [-1.0, 0.0, 0.0]);
        assert_eq!(applied.offers, vec![Offer::Terse(1), Offer::Terse(2)]);
        let yaw = [0.0, 0.0, 0.5_f32.sqrt(), 0.5_f32.sqrt()];
        update_root_rotation(&mut parts, yaw);
        assert_eq!(parts[0].rotation, yaw);
        assert!(parts[1].rotation != [0.0, 0.0, 0.0, 1.0]);
        assert!(parts[1].offset != [-1.0, 0.0, 0.0]);
    }

    #[test]
    fn a_position_outside_the_region_does_not_move_the_root() {
        let mut parts = [root([10.0, 0.0, 0.0], [1.0; 3])];
        let applied = run(&mut parts, 1, &le3([300.0, 10.0, 0.0]), edit(), NONPHYS);
        assert_eq!(parts[0].position, [10.0, 0.0, 0.0]);
        assert!(applied.changed);
        assert_eq!(applied.offers, vec![Offer::Terse(1)]);
        assert_eq!(applied.cross, Some([300.0, 10.0, 0.0]));
    }

    #[test]
    fn group_scale_shrinks_a_child_before_the_root_passes_the_limit() {
        let mut parts = [root([0.0; 3], [1.0; 3]), child([0.0; 3], [2.0; 3])];
        let applied = run(&mut parts, 0x1C, &le3([200.0; 3]), edit(), NONPHYS);
        assert!(parts[0].scale[0] < 200.0);
        assert!(parts[1].scale[0] <= 256.0);
        assert!(parts[1].scale[0] > 255.0);
        assert_eq!(parts[0].scale[0], parts[0].scale[1]);
        assert_eq!(applied.offers, vec![Offer::Full(1), Offer::Full(2)]);
    }

    #[test]
    fn an_editable_group_scale_resizes_only_the_addressed_prim() {
        let mut parts = [root([0.0; 3], [1.0; 3]), child([1.0, 0.0, 0.0], [2.0; 3])];
        let change = decode(0x0C, &le3([4.0, 1.0, 1.0])).expect("scale");
        let applied = apply(&mut parts, 1, change, edit(), NONPHYS, REGION, false);
        assert_eq!(parts[0].scale, [4.0, 1.0, 1.0]);
        assert_eq!(parts[1].scale, [2.0; 3]);
        assert_eq!(applied.offers, vec![Offer::Full(1)]);
    }

    #[test]
    fn scale_clamps_follow_the_actor_limits() {
        let mut nonphys = [root([0.0; 3], [1.0; 3])];
        run(&mut nonphys, 4, &le3([0.0001, 300.0, 1.0]), edit(), NONPHYS);
        assert_eq!(nonphys[0].scale, [0.001, 256.0, 1.0]);
        let mut phys = [root([0.0; 3], [1.0; 3])];
        run(&mut phys, 4, &le3([0.001, 20.0, 1.0]), edit(), PHYS);
        assert_eq!(phys[0].scale, [0.01, 10.0, 1.0]);
        assert_eq!(utils_clamp(f32::NAN, 0.001, 256.0), 256.0);
    }

    #[test]
    fn edit_denied_drops_scale_and_a_single_prim_move() {
        let decision = EditDecision {
            can_edit: false,
            can_move: true,
            can_entry: true,
        };
        let mut parts = [root([1.0, 2.0, 3.0], [1.0; 3])];
        let scale = run(&mut parts, 4, &le3([2.0; 3]), decision, NONPHYS);
        let moved = run(&mut parts, 1, &le3([9.0, 9.0, 9.0]), decision, NONPHYS);
        assert!(!scale.changed && scale.offers.is_empty());
        assert!(!moved.changed && moved.offers.is_empty());
        assert_eq!(parts[0].position, [1.0, 2.0, 3.0]);
        assert_eq!(parts[0].scale, [1.0; 3]);
    }

    #[test]
    fn a_group_move_or_turn_without_edit_or_move_is_dropped() {
        let decision = EditDecision {
            can_edit: false,
            can_move: false,
            can_entry: true,
        };
        let mut parts = [root([1.0, 2.0, 3.0], [1.0; 3])];
        let moved = run(&mut parts, 9, &le3([8.0, 2.0, 3.0]), decision, NONPHYS);
        let turned = run(&mut parts, 0x0A, &le3([0.0, 0.0, 0.5]), decision, NONPHYS);
        assert!(!moved.changed && moved.offers.is_empty());
        assert!(!turned.changed && turned.offers.is_empty());
        assert_eq!(parts[0].position, [1.0, 2.0, 3.0]);
        assert_eq!(parts[0].rotation, [0.0, 0.0, 0.0, 1.0]);
    }

    #[test]
    fn an_equal_rotation_sends_nothing() {
        let mut parts = [
            root([1.0, 2.0, 3.0], [1.0; 3]),
            child([1.0, 0.0, 0.0], [1.0; 3]),
        ];
        let group = run(&mut parts, 0x0A, &le3([0.0, 0.0, 0.0]), edit(), NONPHYS);
        assert!(!group.changed && group.offers.is_empty());
        assert_eq!(parts[0].rotation, [0.0, 0.0, 0.0, 1.0]);
        let change = decode(2, &le3([0.0, 0.0, 0.0])).expect("child rotation");
        let child = apply(&mut parts, 2, change, edit(), NONPHYS, REGION, false);
        assert!(!child.changed && child.offers.is_empty());
        assert_eq!(parts[1].rotation, [0.0, 0.0, 0.0, 1.0]);
    }

    /// Pin8 drops this edit (TB185). Ferroan sends it and marks the group changed (D134).
    #[test]
    fn a_child_position_with_the_same_rotation_still_moves() {
        let mut parts = [
            root([10.0, 0.0, 0.0], [1.0; 3]),
            child([1.0, 0.0, 0.0], [1.0; 3]),
        ];
        let mut data = le3([2.0, 0.0, 0.0]);
        data.extend(le3([0.0, 0.0, 0.0]));
        let change = decode(3, &data).expect("position and rotation");
        let applied = apply(&mut parts, 2, change, edit(), NONPHYS, REGION, false);
        assert_eq!(parts[1].offset, [2.0, 0.0, 0.0]);
        assert_eq!(parts[1].rotation, [0.0, 0.0, 0.0, 1.0]);
        assert!(applied.changed);
        assert_eq!(applied.offers, vec![Offer::Terse(2)]);
    }

    #[test]
    fn a_group_move_without_entry_snaps_back_and_one_with_entry_moves() {
        let refused = EditDecision {
            can_edit: false,
            can_move: true,
            can_entry: false,
        };
        let mut parts = [root([1.0, 2.0, 3.0], [1.0; 3])];
        let applied = run(&mut parts, 9, &le3([8.0, 2.0, 3.0]), refused, NONPHYS);
        assert_eq!(parts[0].position, [1.0, 2.0, 3.0]);
        assert!(applied.changed);
        assert_eq!(applied.offers, vec![Offer::Terse(1)]);
        let allowed = EditDecision {
            can_entry: true,
            ..refused
        };
        let applied = run(&mut parts, 9, &le3([8.0, 2.0, 3.0]), allowed, NONPHYS);
        assert_eq!(parts[0].position, [8.0, 2.0, 3.0]);
        assert_eq!(applied.offers, vec![Offer::Terse(1)]);
    }

    #[test]
    fn a_group_move_past_the_edge_asks_for_a_crossing_and_keeps_the_root() {
        let mut parts = [
            root([130.0, 128.0, 40.0], [1.0; 3]),
            child([1.0, 2.0, 0.5], [1.0; 3]),
        ];
        let applied = run(&mut parts, 9, &le3([264.0, 128.0, 40.0]), edit(), NONPHYS);
        assert_eq!(parts[0].position, [130.0, 128.0, 40.0]);
        assert_eq!(parts[1].offset, [1.0, 2.0, 0.5]);
        assert_eq!(applied.cross, Some([264.0, 128.0, 40.0]));
        let applied = run(&mut parts, 9, &le3([255.9, 128.0, 40.0]), edit(), NONPHYS);
        assert_eq!(applied.cross, None);
        assert_eq!(parts[0].position, [255.9, 128.0, 40.0]);
    }

    #[test]
    fn scale_by_factor_scales_the_whole_group_and_the_child_offset() {
        let mut parts = [
            root([10.0, 0.0, 0.0], [2.0, 0.5, 1.25]),
            child([1.0, 2.0, 0.5], [1.0, 2.0, 0.5]),
        ];
        // The root part carries an OffsetPosition of its own: the pin scales
        // the non-root parts' offsets only (2070-2071, `if (part !=
        // group.RootPart)`), and a zero root offset would let the guard's
        // absence pass unnoticed, its product still zero.
        parts[0].offset = [3.0, -1.5, 0.25];
        let applied = object_change_scale(&mut parts, 0.5);
        let applied = applied.expect("the factor scales the group");
        assert_eq!(parts[0].scale, [1.0, 0.25, 0.625]);
        assert_eq!(parts[1].scale, [0.5, 1.0, 0.25]);
        // The pin scales the non-root parts' OffsetPosition (2070-2071).
        assert_eq!(parts[1].offset, [0.5, 1.0, 0.25]);
        // The root's own offset is not its position and stays: the very
        // values a scaled root offset would have changed to [1.5, -0.75,
        // 0.125].
        assert_eq!(parts[0].offset, [3.0, -1.5, 0.25]);
        assert_eq!(parts[0].position, [10.0, 0.0, 0.0]);
        assert!(applied.changed);
        assert_eq!(applied.offers, vec![Offer::Full(1), Offer::Full(2)]);
        assert_eq!(applied.cross, None);
    }

    #[test]
    fn scale_by_factor_refuses_a_part_that_would_cross_either_bound() {
        let mut parts = [
            root([0.0; 3], [2.0, 0.5, 1.25]),
            child([1.0, 0.0, 0.0], [1.0, 2.0, 0.5]),
        ];
        let before = parts;
        // 2 * 33 = 66 crosses 64 on the root; the child alone (1 * 33 = 33)
        // would pass, so the check is the group's, not the host's.
        assert!(object_change_scale(&mut parts, 33.0).is_none());
        assert_eq!(parts, before);
        // 0.5 * 0.019 = 0.0095 crosses 0.01 on the root's y axis.
        assert!(object_change_scale(&mut parts, 0.019).is_none());
        assert_eq!(parts, before);
    }

    #[test]
    fn scale_by_factor_lets_a_product_exactly_at_a_bound_pass() {
        // The pin's comparisons are strict (2062-2063): 32 * 2 = 64 exactly
        // passes the upper bound, and 1 * 0.01 = 0.01 exactly the lower.
        let mut parts = [root([0.0; 3], [32.0, 1.0, 1.0])];
        let applied = object_change_scale(&mut parts, 2.0).expect("64 exactly passes");
        assert_eq!(parts[0].scale, [64.0, 2.0, 2.0]);
        assert!(applied.changed);
        let mut parts = [root([0.0; 3], [1.0, 1.0, 1.0])];
        let applied = object_change_scale(&mut parts, 0.01).expect("0.01 exactly passes");
        assert_eq!(parts[0].scale, [0.01, 0.01, 0.01]);
        assert!(applied.changed);
    }

    #[test]
    fn scale_by_factor_rides_a_nan_factor_to_the_clamp_limit() {
        // The pin's NaN hole (2053 and 2062-2063): `factor <= 0f` and both bound
        // comparisons are false against a NaN, so the factor passes every
        // test, `Resize` clamps the NaN product to the limit (OpenMetaverse's
        // `Utils.Clamp`, `OpenMetaverse.Types/Utils.cs` 87-90 at libopenmetaverse
        // `a3596616c`, tests `value < max` first — false for a NaN — so the
        // maximum answers) and the child's offset goes NaN
        // with the multiplication. The recording carries it: every section
        // runs the same case list, the NaN factor is its last case, and the
        // linkset section's final child-offset line is the three NaNs this
        // test computes. The unit test pins the same answer with the offers
        // and the clamped scales in view.
        let mut parts = [
            root([0.0; 3], [2.0, 0.5, 1.25]),
            child([1.0, 2.0, 0.5], [1.0, 2.0, 0.5]),
        ];
        let applied = object_change_scale(&mut parts, f32::NAN).expect("a NaN factor passes");
        for part in &parts {
            assert_eq!(part.scale, [256.0, 256.0, 256.0]);
        }
        assert!(parts[1].offset.iter().all(|value| value.is_nan()));
        assert_eq!(applied.offers, vec![Offer::Full(1), Offer::Full(2)]);
    }

    fn object_change_scale(parts: &mut [LinkPart], factor: f32) -> Option<Applied> {
        scale_by_factor(
            parts,
            factor,
            ScaleLimits {
                min: 0.001,
                max: 256.0,
            },
        )
    }

    #[test]
    fn a_refused_entry_or_an_attachment_never_crosses() {
        let refused = EditDecision {
            can_edit: false,
            can_move: true,
            can_entry: false,
        };
        let mut parts = [root([1.0, 2.0, 3.0], [1.0; 3])];
        let applied = run(&mut parts, 9, &le3([-8.0, 2.0, 3.0]), refused, NONPHYS);
        assert_eq!(applied.cross, None);
        let change = decode(9, &le3([-8.0, 2.0, 3.0])).unwrap();
        let applied = apply(&mut parts, 1, change, edit(), NONPHYS, REGION, true);
        assert_eq!(applied.cross, None);
        let applied = run(&mut parts, 9, &le3([f32::NAN, 2.0, 3.0]), edit(), NONPHYS);
        assert_eq!(applied.cross, None);
        assert_eq!(parts[0].position, [1.0, 2.0, 3.0]);
    }
}
