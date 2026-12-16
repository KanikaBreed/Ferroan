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
//   Source/OpenSim.Region.Framework/Scenes/ScenePresence.cs
//     (Update, SendTerseUpdateToAllClients, RegionHandShakeReply,
//      SendInitialData's wait, Lookat)
//   Source/OpenSim.Region.ClientStack.LindenUDP/LLClientView.cs
//     (CreateAvatartImprovedTerseBlock, ProcessEntityUpdates' terse budget and object animation selection)
//   KanikaBreed/OpenSim-Tranquillity @ c401bceecd1684832ae8ba86a31b5ee01a4ded7b
//   OpenMetaverse.Types/UtilsConversions.cs (FloatToUInt16, FloatToUnitUInt16),
//   Vector3.cs (ClampedToShortsBytes, Normalize), Quaternion.cs (ToShortsBytes)
//   OpenSim-NGC/libopenmetaverse @ a3596616c1c8cf23d2cfb9c71e0b0b4dd36d7d6b
// Ferroan changes: Copyright (c) 2026 Ferroan contributors,
// SPDX-License-Identifier: MIT

//! Avatar terse updates: when `ScenePresence.Update` sends one, the 60-byte
//! block `CreateAvatartImprovedTerseBlock` writes, and the per-viewer feed the
//! circuit drains.
//!
//! The frame runs [`InitialData`] and [`LastSent::due`] once per tick for each
//! presence. A due presence stores its values and offers the terse flags to
//! every viewer's [`ViewerFeed`], its own on queue 0 and the others on queue 1
//! ([`best_avatar_responsiveness`](crate::best_avatar_responsiveness)). The
//! circuit takes blocks from its feed when the task category asks for more.
//! The block is built then, from the live values on the [`AvatarBoard`], as
//! C# reads the presence when it writes the packet.

use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};

use tokio::sync::Notify;

use uuid::Uuid;

use crate::avatars::{AvatarPacket, AvatarPackets};
use crate::culling::{self, CullSettings};
use crate::entity_queue::{
    ANIMATIONS, CANCEL_KILL, EntityUpdateQueue, FULL_UPDATE, FULL_UPDATE_WITH_ANIM, FieldPacket,
    KILL, MATERIAL_OVR, QUEUE_COUNT, QueuedUpdate, TERSE_UPDATE, UPDATE_PROBE, classify,
};
use crate::object_properties::{
    FAMILY, FAMILY_COST, OBJECT, OBJECT_COST, PHYSICS, PHYSICS_COST, PropertyDrain, PropertyQueue,
    family_payload, object_block, physics_of,
};

use crate::prim_update::{PrimUpdateError, StoredPrimUpdate};
use crate::prioritizer::{PriorityEntity, PriorityViewer, best_avatar_responsiveness};
use crate::stored_scene::{CullGroup, CullMember, StoredScene};
use crate::wind::WindPacket;

/// One entry from the viewer's mixed Task queue, resolved at dequeue.
/// The part and its update are owned snapshots, so the entity queue lock is
/// not held across the lookup.
pub enum ViewerUpdate {
    Full {
        queued: QueuedUpdate,
        part: Arc<crate::ObjectPart>,
        /// `ObjectAnimation` body. Absent when the root lacks the mesh-flags
        /// entry, the viewer does not support object animations, the flag is
        /// clear, or the part's collection is null.
        animations: Option<Vec<crate::ObjectAnimation>>,
        /// Dequeue reservation `24 + 20 * count`. Present when the viewer
        /// supports object animations, the queued word has the animation flag
        /// and the collection is non-null, including when the packet is skipped
        /// (`LLClientView.cs` 5196–5203, then 5698–5700).
        animation_count: Option<usize>,
        update: Arc<Result<StoredPrimUpdate, PrimUpdateError>>,
        /// `IsViewerCachable` for this part's group. The region cache flag
        /// decides whether the sender uses it.
        cachable: bool,
    },
    /// `ObjectUpdateCached`. `crc` is the revised `PseudoCRC` the compressed
    /// block sends. Flags belong to the viewer whose queue is being drained.
    Probe {
        local_id: u32,
        crc: u32,
        flags: u32,
    },
    Terse([u8; AVATAR_TERSE_LEN]),
    /// `CreatePartImprovedTerseBlock` without the size byte and texture length.
    PrimTerse([u8; PRIM_TERSE_LEN]),
    /// `PrimUpdateFlags.Kill`. The id is the queued one. The part is not looked up.
    Kill {
        local_id: u32,
    },
}

/// Ordinary queue for the delayed kill `SendEntityUpdate` enqueues after `SendKillObject`.
/// Pin8 picks that queue from the prioritizer's distance (`LLClientView.cs` 4917,
/// `Prioritizer.cs` 85–118). This priority is fixed at 2, so only the order among
/// other queued updates differs.
const DELAYED_KILL_PRIORITY: u8 = 2;

/// `ScenePresence.cs` lines 4056–4060.
const ROTATION_TOLERANCE: f32 = 0.01;
const VELOCITY_TOLERANCE: f32 = 0.1;
const LOW_VELOCITY_SQ: f32 = 0.1;
const POSITION_LARGE_TOLERANCE: f32 = 5.0;
const POSITION_SMALL_TOLERANCE: f32 = 0.05;

/// `ScenePresence.CollisionPlane` while nothing has set it.
pub const UNIT_W: [f32; 4] = [0.0, 0.0, 0.0, 1.0];

/// The avatar `ObjectData.Data` length.
pub const AVATAR_TERSE_LEN: usize = 60;

/// A prim `ObjectData.Data` length. The size byte and the empty texture entry sit outside it.
pub const PRIM_TERSE_LEN: usize = 44;

/// `ProcessEntityUpdates`: the terse list costs 18 bytes, and each avatar
/// block 63 (it carries no texture entry).
const TERSE_LIST_BYTES: i32 = 18;
const AVATAR_TERSE_BYTES: i32 = 63;

/// One avatar as the terse block and the thresholds read it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct AvatarTerse {
    pub local_id: u32,
    /// `ScenePresence.State`, the `AgentUpdate` state byte.
    pub state: u8,
    pub collision_plane: [f32; 4],
    pub position: [f32; 3],
    pub velocity: [f32; 3],
    pub rotation: [f32; 4],
    pub angular_velocity: [f32; 3],
    /// Flying or sitting on an object: the block carries the full rotation.
    pub full_rotation: bool,
}

/// The values `SendTerseUpdateToAllClients` stores. A new presence has every
/// one zero, and the collision plane unit W.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LastSent {
    state: u8,
    position: [f32; 3],
    velocity: [f32; 3],
    rotation: [f32; 4],
    collision_plane: [f32; 4],
}

impl Default for LastSent {
    fn default() -> Self {
        Self {
            state: 0,
            position: [0.0; 3],
            velocity: [0.0; 3],
            rotation: [0.0; 4],
            collision_plane: UNIT_W,
        }
    }
}

impl LastSent {
    /// `ScenePresence.Update` lines 4100–4130, for a presence that is not
    /// sitting on an object. Vector tolerances are per axis
    /// (`Vector3.ApproxEquals` and `ApproxZero`). The rotation test reads X, Y
    /// and Z; the plane test reads X, Y and W.
    pub fn due(&self, now: &AvatarTerse) -> bool {
        let turned = (0..3)
            .any(|axis| (now.rotation[axis] - self.rotation[axis]).abs() > ROTATION_TOLERANCE);
        let plane = [0, 1, 3].into_iter().any(|axis| {
            (now.collision_plane[axis] - self.collision_plane[axis]).abs()
                > POSITION_SMALL_TOLERANCE
        });
        if now.state != self.state || turned || plane {
            return true;
        }
        let velocity_moved = (0..3)
            .any(|axis| (now.velocity[axis] - self.velocity[axis]).abs() > VELOCITY_TOLERANCE);
        let stopped = now.velocity == [0.0; 3] && self.velocity != [0.0; 3];
        if velocity_moved || stopped {
            return true;
        }
        let moved = |tolerance: f32| {
            (0..3).any(|axis| (now.position[axis] - self.position[axis]).abs() > tolerance)
        };
        let speed_sq = now.velocity.iter().map(|axis| axis * axis).sum::<f32>();
        moved(POSITION_LARGE_TOLERANCE)
            || (moved(POSITION_SMALL_TOLERANCE) && speed_sq < LOW_VELOCITY_SQ)
    }

    pub fn store(&mut self, now: &AvatarTerse) {
        self.state = now.state;
        self.position = now.position;
        self.velocity = now.velocity;
        self.rotation = now.rotation;
        self.collision_plane = now.collision_plane;
    }
}

/// `NeedInitialData`: `ScenePresence.Update` returns until `SendInitialData`
/// has run (lines 4067–4071 and 4266–4290). It starts at 1. The viewer's
/// first `RegionHandshakeReply` makes it 2. Once the seed capability has been
/// answered, each frame adds one and returns, and the frame that reaches 6
/// runs `SendInitialData`, then returns too. The threshold test runs from the
/// next frame. A far departure sets it to done and forgets the reply
/// (`HasMovedAway(false)`, line 7602); for a near hop the reply is forgotten
/// by the return's `CompleteMovement` before it sends a new handshake (lines
/// 2428–2429). Either way the next reply starts the wait again. Ferroan
/// forgets it when the avatar becomes a child.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct InitialData {
    need: i32,
    handshake: bool,
}

impl Default for InitialData {
    fn default() -> Self {
        Self {
            need: 1,
            handshake: false,
        }
    }
}

impl InitialData {
    /// `RegionHandShakeReply`. Only the first reply counts.
    pub fn handshake_reply(&mut self) {
        if !self.handshake {
            self.handshake = true;
            self.need = 2;
        }
    }

    /// `MakeChildAgent`.
    pub fn made_child(&mut self) {
        self.need = -1;
        self.handshake = false;
    }

    /// `NeedInitialData > 0`. `Update` returns before the movement check.
    pub(crate) fn waiting(&self) -> bool {
        self.need > 0
    }

    /// One frame: return early, run `SendInitialData` and return, or run
    /// the threshold test.
    pub fn frame(&mut self, seeds_sent: bool) -> InitialStep {
        if self.need <= 0 {
            return InitialStep::Test;
        }
        if self.need < 2 || !seeds_sent {
            return InitialStep::Wait;
        }
        self.need += 1;
        if self.need >= 6 {
            self.need = -1;
            return InitialStep::Send;
        }
        InitialStep::Wait
    }
}

/// What `ScenePresence.Update` does on one frame before the threshold test.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InitialStep {
    /// `Update` returns early.
    Wait,
    /// This frame runs `SendInitialData`, then returns.
    Send,
    /// The threshold test runs.
    Test,
}

/// `Utils.FloatToUInt16(value, range)`: the quotient is a float, the product
/// a double, then truncated.
fn float_to_u16(value: f32, range: f32) -> u16 {
    let value = value + range;
    if value <= 0.0 {
        return 0;
    }
    let value = value / range;
    if value >= 2.0 {
        return u16::MAX;
    }
    (f64::from(value) * 32767.5) as u16
}

/// `Utils.FloatToUnitUInt16`.
fn float_to_unit_u16(value: f32) -> u16 {
    if value <= -1.0 {
        return 0;
    }
    if value >= 1.0 {
        return u16::MAX;
    }
    (f64::from(value) * 32767.5 + 32767.0) as u16
}

/// `Vector3.ClampedToShortsBytes`: the largest axis is scaled into `range`.
fn clamped_shorts(value: [f32; 3], range: f32, out: &mut [u8]) {
    let mut largest = value[0].abs();
    if value[1].abs() > largest {
        largest = value[1].abs();
    }
    if value[2].abs() > largest {
        largest = value[2].abs();
    }
    let scale = if largest > range {
        Some(range / largest)
    } else {
        None
    };
    for (axis, component) in value.into_iter().enumerate() {
        let component = match scale {
            Some(scale) => component * scale,
            None => component,
        };
        let packed = float_to_u16(component, range);
        out[axis * 2..axis * 2 + 2].copy_from_slice(&packed.to_le_bytes());
    }
}

/// `CreateAvatartImprovedTerseBlock` (`LLClientView.cs` lines 7352–7411),
/// without the size byte and the empty texture entry the packet adds.
pub fn avatar_block(avatar: &AvatarTerse) -> [u8; AVATAR_TERSE_LEN] {
    let mut out = [0u8; AVATAR_TERSE_LEN];
    out[0..4].copy_from_slice(&avatar.local_id.to_le_bytes());
    out[4] = avatar.state;
    out[5] = 1;
    let plane = if avatar.collision_plane == [0.0; 4] {
        UNIT_W
    } else {
        avatar.collision_plane
    };
    for (index, component) in plane.into_iter().enumerate() {
        let at = 6 + index * 4;
        out[at..at + 4].copy_from_slice(&component.to_le_bytes());
    }
    for (index, component) in avatar.position.into_iter().enumerate() {
        let at = 22 + index * 4;
        out[at..at + 4].copy_from_slice(&component.to_le_bytes());
    }
    clamped_shorts(avatar.velocity, 128.0, &mut out[34..40]);
    // Acceleration is written as zero.
    out[40..46].copy_from_slice(&[0xff, 0x7f, 0xff, 0x7f, 0xff, 0x7f]);
    let rotation = avatar.rotation;
    if avatar.full_rotation {
        for (index, component) in rotation.into_iter().enumerate() {
            let at = 46 + index * 2;
            out[at..at + 2].copy_from_slice(&float_to_unit_u16(component).to_le_bytes());
        }
    } else {
        out[46..50].copy_from_slice(&[0xff, 0x7f, 0xff, 0x7f]);
        let (z, w) = (rotation[2], rotation[3]);
        let length = z * z + w * w;
        if length > -1e-6 && length < 1e-6 {
            out[50..54].copy_from_slice(&0xffff_7fff_u32.to_le_bytes());
        } else {
            let scale = 1.0 / length.sqrt();
            out[50..52].copy_from_slice(&float_to_unit_u16(z * scale).to_le_bytes());
            out[52..54].copy_from_slice(&float_to_unit_u16(w * scale).to_le_bytes());
        }
    }
    clamped_shorts(avatar.angular_velocity, 64.0, &mut out[54..60]);
    out
}

/// `CreatePartImprovedTerseBlock` (`LLClientView.cs` 7169), without the size
/// byte and the empty texture entry. The root writes `RelativePosition`, which
/// is `AttachedPos` for a worn group and `AbsolutePosition` otherwise; a child
/// writes `OffsetPosition` (`SceneObjectPart.cs` 973–989). `attachment_point` is
/// `ParentGroup.AttachmentPoint`, the root's shape state, written for every
/// part of the linkset. The position follows `IsAttachment`
/// (`m_isAttachment`, `SceneObjectGroup.cs` 319–331), which is a different fact
/// from that byte: `IsAttachmentCheckFull` is the physics test and does not
/// choose this position, and a tree keeps its species in `Shape.State` while
/// still writing `AbsolutePosition` (Q571a).
pub fn prim_block(
    part: &crate::ObjectPart,
    attachment_point: u8,
    is_attachment: bool,
) -> [u8; PRIM_TERSE_LEN] {
    let mut out = [0u8; PRIM_TERSE_LEN];
    out[0..4].copy_from_slice(&part.local_id.to_le_bytes());
    if attachment_point != 0 {
        out[4] = attachment_point.rotate_right(4);
    }
    // Byte 4 is the root state, including a tree's species. It is not the
    // position selector: `RelativePosition` reads the group's `IsAttachment`,
    // so a worn root writes `AttachedPos` and every other root writes
    // `AbsolutePosition`, whatever the state byte holds (Q571a).
    let position = if part.parent_id != 0 {
        part.offset
    } else if is_attachment {
        part.attached_pos
    } else {
        part.group_position
    };
    for (index, component) in position.into_iter().enumerate() {
        let at = 6 + index * 4;
        out[at..at + 4].copy_from_slice(&component.to_le_bytes());
    }
    clamped_shorts(part.velocity, 128.0, &mut out[18..24]);
    clamped_shorts(part.acceleration, 64.0, &mut out[24..30]);
    for (index, component) in part.rotation.into_iter().enumerate() {
        let at = 30 + index * 2;
        out[at..at + 2].copy_from_slice(&float_to_unit_u16(component).to_le_bytes());
    }
    clamped_shorts(part.angular_velocity, 64.0, &mut out[38..44]);
    out
}

/// `ScenePresence.Lookat` (lines 648–655): the stored camera at axis, which
/// C# never normalises (TB86), with Z dropped, then `Vector3.Normalize` on
/// its SSE4.1 path (`Vector3.cs` lines 227–243), which divides each axis by
/// the length and gives zero at a length squared of 1e-6 or less. The
/// scalar path multiplies by the reciprocal, which can differ in the last
/// bit; x86-64 servers take the SSE path.
pub fn look_at(camera_at: [f32; 3]) -> [f32; 3] {
    let (x, y) = (camera_at[0], camera_at[1]);
    let length = x * x + y * y;
    if length > 1e-6 {
        let length = length.sqrt();
        [x / length, y / length, 0.0]
    } else {
        [0.0; 3]
    }
}

/// The live avatar values every viewer's block is built from. The frame
/// writes each presence after its tick and removes it with the presence.
#[derive(Clone, Default)]
pub struct AvatarBoard {
    avatars: Arc<Mutex<HashMap<u32, AvatarTerse>>>,
}

impl AvatarBoard {
    fn lock(&self) -> MutexGuard<'_, HashMap<u32, AvatarTerse>> {
        self.avatars
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
    }

    pub(crate) fn write(&self, avatar: AvatarTerse) {
        self.lock().insert(avatar.local_id, avatar);
    }

    pub(crate) fn remove(&self, local_id: u32) {
        self.lock().remove(&local_id);
    }

    pub fn get(&self, local_id: u32) -> Option<AvatarTerse> {
        self.lock().get(&local_id).copied()
    }
}

/// One viewer's entity updates. The frame offers; the circuit takes. A
/// waiting update wakes the circuit through [`ViewerFeed::wake`]. Avatar
/// packets C# writes straight onto the task outbox wait beside the queue
/// and are taken first ([`ViewerFeed::take_avatar_packets`]).
pub struct ViewerFeed {
    queue: Mutex<EntityUpdateQueue>,
    property_queue: Mutex<PropertyQueue>,
    objects: Arc<StoredScene>,
    packets: Mutex<AvatarPackets>,
    board: AvatarBoard,
    wake: Arc<Notify>,
    /// `SendInitialData` with zero teleport flags. The circuit takes it once.
    land_pass: AtomicBool,
    /// `m_killRecord` for the update pass `begin_update_pass` opened.
    pass_kills: Mutex<HashSet<u32>>,
    /// Draw, cache and handshake this viewer's culling reads. The frame publishes the pose.
    cull: Mutex<CullRuntime>,
    /// `LLClientView.GroupsInView`: root local ids inside the range.
    groups_in_view: Mutex<HashSet<u32>>,
    /// Pose copied at `begin_update_pass`. `ProcessEntityUpdates` reads it once.
    pass_cull: Mutex<PassCull>,
    /// `GroupsNeedFullUpdate` for the pass `begin_update_pass` opened.
    needs_full: Mutex<NeedsFull>,
    /// `Scene.TimeDilation` bits. The circuit reads this when it writes packets.
    time_dilation: Arc<AtomicU32>,
    /// The wind `LayerData` the frame produced for this viewer. Wind is a
    /// state broadcast: a new packet replaces one still waiting, as a waiting
    /// minimap update is replaced (`AvatarPackets::push`). The circuit takes
    /// the newest onto its wind slot.
    wind: Mutex<Option<WindPacket>>,
}

/// Interest state for one viewer. The handshake starts with bit 1 set (`0x2`),
/// so the first cache-on pass still sends full updates and then clears it.
#[derive(Clone, Copy)]
struct CullRuntime {
    enabled: bool,
    distance: f32,
    viewer_cache: bool,
    handshake: u32,
    position: [f32; 3],
    draw: f32,
    /// This viewer's agent. Re-entry priorities use it as the looker.
    agent_id: Uuid,
}

impl Default for CullRuntime {
    fn default() -> Self {
        Self {
            enabled: false,
            distance: 32.0,
            viewer_cache: true,
            handshake: 0x7,
            position: [0.0; 3],
            draw: 0.0,
            agent_id: Uuid::nil(),
        }
    }
}

/// One `ProcessEntityUpdates` snapshot. Disabled until `begin_update_pass`.
#[derive(Clone, Copy)]
struct PassCull {
    enabled: bool,
    viewer_cache: bool,
    position: [f32; 3],
    range: f32,
    agent_id: Uuid,
}

impl Default for PassCull {
    fn default() -> Self {
        Self {
            enabled: false,
            viewer_cache: true,
            position: [0.0; 3],
            range: 0.0,
            agent_id: Uuid::nil(),
        }
    }
}

/// Roots that re-entered during `ProcessEntityUpdates`. Their `CancelKill`
/// parts are queued after the pass, in the order the loop first saw them.
#[derive(Default)]
struct NeedsFull {
    order: Vec<u32>,
    seen: HashSet<u32>,
}

impl NeedsFull {
    fn clear(&mut self) {
        self.order.clear();
        self.seen.clear();
    }

    fn contains(&self, root: u32) -> bool {
        self.seen.contains(&root)
    }

    fn push(&mut self, root: u32) {
        if self.seen.insert(root) {
            self.order.push(root);
        }
    }
}

impl ViewerFeed {
    pub fn new(board: AvatarBoard) -> Self {
        Self::with_objects(board, Arc::default())
    }

    pub(crate) fn with_objects(board: AvatarBoard, objects: Arc<StoredScene>) -> Self {
        Self::sharing(board, objects, Arc::new(AtomicU32::new(1.0f32.to_bits())))
    }

    /// A feed that reads the frame's dilation word.
    pub(crate) fn sharing(
        board: AvatarBoard,
        objects: Arc<StoredScene>,
        time_dilation: Arc<AtomicU32>,
    ) -> Self {
        Self {
            objects,
            queue: Mutex::new(EntityUpdateQueue::new()),
            property_queue: Mutex::new(PropertyQueue::default()),
            packets: Mutex::new(AvatarPackets::default()),
            board,
            wake: Arc::new(Notify::new()),
            land_pass: AtomicBool::new(false),
            pass_kills: Mutex::new(HashSet::new()),
            cull: Mutex::new(CullRuntime::default()),
            groups_in_view: Mutex::new(HashSet::new()),
            pass_cull: Mutex::new(PassCull::default()),
            needs_full: Mutex::new(NeedsFull::default()),
            time_dilation,
            wind: Mutex::new(None),
        }
    }

    /// `Scene.TimeDilation`.
    pub fn time_dilation(&self) -> f32 {
        f32::from_bits(self.time_dilation.load(Ordering::Acquire))
    }

    fn cull(&self) -> MutexGuard<'_, CullRuntime> {
        self.cull
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
    }

    fn pass_cull(&self) -> MutexGuard<'_, PassCull> {
        self.pass_cull
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
    }

    fn groups_in_view(&self) -> MutexGuard<'_, HashSet<u32>> {
        self.groups_in_view
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
    }

    fn needs_full(&self) -> MutexGuard<'_, NeedsFull> {
        self.needs_full
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
    }

    /// `ObjectsCullingByDistance` and the cache flag from the region ini.
    pub(crate) fn configure_culling(&self, settings: CullSettings) {
        let mut runtime = self.cull();
        runtime.enabled = settings.enabled;
        runtime.distance = settings.distance;
        runtime.viewer_cache = settings.viewer_cache;
    }

    /// `m_viewerHandShakeFlags` (`HandlerRegionHandshakeReply`,
    /// `LLClientView.cs` 9311–9323): the region's `RegionInfo.Flags` while the
    /// region object cache is on, and 0 when it is off. Bit value 2 is the
    /// viewer's empty cache, which `CheckGroupsInView` reads at 5947.
    pub(crate) fn set_handshake_flags(&self, flags: u32) {
        self.cull().handshake = flags;
    }

    /// `m_viewerHandShakeFlags` as this viewer holds it. `CheckGroupsInView`
    /// clears bit 2 once (5962), so a test reads it back.
    #[cfg(test)]
    pub(crate) fn handshake_flags(&self) -> u32 {
        self.cull().handshake
    }

    /// `LLClientView.GroupsInView` as this viewer holds it (5923): the root
    /// local ids the last `CheckGroupsInView` found inside the range, sorted.
    /// The fixture replay compares the set with the recording, because a set
    /// Ferroan left populated hides a missing kill as a group the range still
    /// covers.
    #[cfg(test)]
    pub(crate) fn in_view_roots(&self) -> Vec<u32> {
        let mut roots: Vec<u32> = self.groups_in_view().iter().copied().collect();
        roots.sort_unstable();
        roots
    }

    /// The agent whose priorities a re-entry uses. Attach stores it.
    pub(crate) fn set_viewer(&self, agent: Uuid) {
        self.cull().agent_id = agent;
    }

    /// The pose `ProcessEntityUpdates` and `CheckGroupsInView` measure from.
    /// A disabled filter keeps the constructor pose.
    pub(crate) fn publish_pose(&self, position: [f32; 3], draw: f32) {
        let mut runtime = self.cull();
        if !runtime.enabled {
            return;
        }
        runtime.position = position;
        runtime.draw = draw;
    }

    /// Start of `ProcessEntityUpdates`. The kill record is empty and the pose
    /// is the one published for this pass.
    pub fn begin_update_pass(&self) {
        let runtime = self.cull();
        let snapshot = PassCull {
            enabled: runtime.enabled,
            viewer_cache: runtime.viewer_cache,
            position: runtime.position,
            range: runtime.draw + runtime.distance + 16.0,
            agent_id: runtime.agent_id,
        };
        drop(runtime);
        *self.pass_cull() = snapshot;
        self.pass_kills().clear();
        self.needs_full().clear();
    }

    /// After the budget loop and `SendKillObject`. Groups collected while
    /// dequeuing are marked in view and each part is queued `CancelKill`,
    /// in link order, with this viewer's looker (`LLClientView.cs` 5796–5807).
    /// A cachable group's parts also carry `UpdateProbe` when the viewer cache
    /// is on (5802–5803).
    pub fn finish_update_pass(&self) {
        let pass = *self.pass_cull();
        if !pass.enabled {
            self.needs_full().clear();
            return;
        }
        let looker = PriorityViewer {
            agent_id: pass.agent_id,
            position: Some(pass.position),
            sitting_on: None,
        };
        // Same order as `take_update_for_viewer`: queue, then view, then needs.
        let mut queue = self.queue();
        let mut view = self.groups_in_view();
        let mut needs = self.needs_full();
        let mut queued = false;
        let roots: Vec<u32> = std::mem::take(&mut needs.order);
        needs.seen.clear();
        let now = self.objects.now_ticks();
        for root in roots {
            view.insert(root);
            let Some(group) = self.objects.cull_group(root) else {
                continue;
            };
            // `viewerCache && grp.IsViewerCachable` (LLClientView.cs 5802–5803).
            let flags = if pass.viewer_cache && self.objects.viewer_cachable(root, now) {
                CANCEL_KILL | UPDATE_PROBE
            } else {
                CANCEL_KILL
            };
            for member in &group.members {
                let priority = best_avatar_responsiveness(&looker, &member_entity(&group, member));
                queued |= queue.enqueue(priority, member.local_id, flags);
            }
        }
        needs.seen.clear();
        drop(needs);
        drop(view);
        drop(queue);
        if queued {
            self.wake.notify_one();
        }
    }

    /// `CheckGroupsInView` (`LLClientView.cs` 5856–5972) after `Reprioritize`.
    /// A root that leaves is a queued `Kill` only. A root that enters is a
    /// `CancelKill` per part, and with `sendProbes` a cachable group's parts
    /// also carry `UpdateProbe` (5945–5969). Sitting avatars and crossing
    /// hides are not represented.
    pub(crate) fn check_groups_in_view(
        &self,
        viewer: &PriorityViewer,
        own_local_id: u32,
        draw: f32,
    ) {
        let (enabled, distance, viewer_cache, handshake) = {
            let runtime = self.cull();
            (
                runtime.enabled,
                runtime.distance,
                runtime.viewer_cache,
                runtime.handshake,
            )
        };
        if !enabled {
            return;
        }
        let position = viewer.position.unwrap_or([0.0; 3]);
        let range = draw + distance + 16.0;
        // `sendProbes` (LLClientView.cs 5947): the region cache is on and the
        // viewer's `m_viewerHandShakeFlags` has the empty-cache bit (value 2)
        // clear. The reply stores those flags (`HandlerRegionHandshakeReply`,
        // 9311–9323).
        let send_probes = viewer_cache && (handshake & 2) == 0;
        let objects = Arc::clone(&self.objects);
        let board = self.board.clone();
        let now = objects.now_ticks();
        let current = self.groups_in_view().clone();
        let mut next = HashSet::new();
        let mut kills = Vec::new();
        let mut entering = Vec::new();
        let mut child_drops = Vec::new();
        // The queue stays unlocked for the walk. Bounds were cached at admission.
        for group in objects.cull_groups() {
            // `CheckGroupsInView`'s skip, `LLClientView.cs` 5887
            // (`grp.IsDeleted || grp.IsAttachment || grp.HiddenForCrossing`).
            // `CullGroup.attachment` carries that shape half from admission and
            // stops there, so the group flag is read here and added to it rather
            // than replacing it: a worn group is never culled out of view
            // whatever its state byte holds (Q571a).
            if group.attachment || objects.is_attachment(group.root_local_id) {
                continue;
            }
            let was = current.contains(&group.root_local_id);
            let inside = !culling::outside(group.center, position, group.radius, range);
            if inside {
                next.insert(group.root_local_id);
                if !was {
                    // `GroupsNeedFullUpdate.Add(grp)` and
                    // `NewGroupsInView.Add(grp)` (5914–5916). The probe or the
                    // full update is decided once below (5945–5969), not here.
                    let probe = send_probes && objects.viewer_cachable(group.root_local_id, now);
                    for member in &group.members {
                        let priority =
                            best_avatar_responsiveness(viewer, &member_entity(&group, member));
                        entering.push((priority, member.local_id, probe));
                    }
                }
            } else if was {
                let priority = group
                    .members
                    .iter()
                    .find(|member| member.is_root)
                    .map(|member| {
                        best_avatar_responsiveness(viewer, &member_entity(&group, member))
                    })
                    .unwrap_or((QUEUE_COUNT - 1) as u8);
                kills.push((priority, group.root_local_id));
                for member in &group.members {
                    if !member.is_root {
                        child_drops.push(member.local_id);
                    }
                }
            }
        }
        let queued_any;
        let clear_handshake;
        {
            let mut queue = self.queue();
            queue.reprioritize(|local_id| {
                Some(queued_priority(
                    &objects,
                    &board,
                    viewer,
                    own_local_id,
                    local_id,
                ))
            });
            *self.groups_in_view() = next;
            for &(priority, local_id) in &kills {
                queue.enqueue(priority, local_id, KILL);
            }
            if !child_drops.is_empty() {
                queue.remove(&child_drops);
            }
            for &(priority, local_id, probe) in &entering {
                // 5953–5957 with `sendProbes`, 5963–5967 without it.
                let flags = if probe {
                    CANCEL_KILL | UPDATE_PROBE
                } else {
                    CANCEL_KILL
                };
                queue.enqueue(priority, local_id, flags);
            }
            queued_any = !kills.is_empty() || !entering.is_empty();
            // 5962: the next re-entry sends probes once the bit is clear.
            clear_handshake = !entering.is_empty() && !send_probes;
        }
        if !child_drops.is_empty() {
            self.drop_properties(&child_drops);
        }
        if clear_handshake {
            self.cull().handshake &= !2u32;
        }
        if queued_any {
            self.wake.notify_one();
        }
    }

    fn pass_kills(&self) -> MutexGuard<'_, HashSet<u32>> {
        self.pass_kills
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
    }

    /// Record `local_id` in this pass's kill set. False when it was already there.
    fn note_pass_kill(&self, local_id: u32) -> bool {
        self.pass_kills().insert(local_id)
    }

    /// `ScenePresence.SendInitialData` asked for terrain and the overlay again.
    /// The circuit's entity wake is the same notify an avatar offer uses.
    pub fn request_land_pass(&self) {
        self.land_pass.store(true, Ordering::Release);
        self.wake.notify_one();
    }

    /// Take that request. A later call is false until the frame asks again.
    pub fn take_land_pass(&self) -> bool {
        self.land_pass.swap(false, Ordering::AcqRel)
    }

    /// `WindModule.WindUpdate`'s send to this viewer: the frame's wind
    /// `LayerData`. The slot holds the newest; a packet still waiting is
    /// replaced, and the circuit is woken to take it.
    pub fn push_wind(&self, packet: WindPacket) {
        *self
            .wind
            .lock()
            .unwrap_or_else(|poison| poison.into_inner()) = Some(packet);
        self.wake.notify_one();
    }

    /// Take the waiting wind packet, if any. A later call is `None` until the
    /// frame produces another.
    pub fn take_wind(&self) -> Option<WindPacket> {
        self.wind
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
            .take()
    }

    fn queue(&self) -> MutexGuard<'_, EntityUpdateQueue> {
        self.queue
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
    }

    fn packets(&self) -> MutexGuard<'_, AvatarPackets> {
        self.packets
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
    }

    fn properties(&self) -> MutexGuard<'_, PropertyQueue> {
        self.property_queue
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
    }

    /// Queue one avatar packet for the circuit. A kill first drops the
    /// waiting updates for those ids (`SendKillObject` removes them from
    /// `m_entityUpdates` and `m_entityProps`). The entity lock is released
    /// before the property lock.
    pub fn send_avatar_packet(&self, packet: AvatarPacket) {
        if let AvatarPacket::Kill(ids) = &packet {
            self.queue().remove(ids);
            self.drop_properties(ids);
        }
        if self.packets().push(packet) {
            self.wake.notify_one();
        }
    }

    /// `SendObjectPropertiesFamilyData` for the root local id.
    pub(crate) fn enqueue_family(&self, local_id: u32, request_flags: u32) {
        self.properties().enqueue_family(local_id, request_flags);
        self.wake.notify_one();
    }

    /// `SendObjectPropertiesReply`.
    pub(crate) fn enqueue_object(&self, local_id: u32) {
        self.properties().enqueue_object(local_id);
        self.wake.notify_one();
    }

    /// `SendPartPhysicsProprieties` without an object-properties block.
    pub(crate) fn enqueue_physics(&self, local_id: u32) {
        self.properties().enqueue_physics(local_id);
        self.wake.notify_one();
    }

    pub(crate) fn drop_properties(&self, local_ids: &[u32]) {
        self.properties().remove(local_ids);
    }

    /// Immediate `SendKillObject`, then the delayed `PrimUpdateFlags.Kill`.
    /// The immediate remove runs first, so the delayed entry survives it.
    pub(crate) fn kill_object(&self, local_id: u32) {
        self.send_avatar_packet(AvatarPacket::Kill(vec![local_id]));
        if self.queue().enqueue(DELAYED_KILL_PRIORITY, local_id, KILL) {
            self.wake.notify_one();
        }
    }

    /// `ProcessEntityPropertyRequests`. A missing part and a zero flag cost nothing.
    /// One item is taken when the budget is still positive, then its cost is subtracted.
    pub fn drain_properties(&self, mut budget: i32) -> PropertyDrain {
        let mut objects = Vec::new();
        let mut families = Vec::new();
        let mut physics = Vec::new();
        while budget > 0 {
            let Some(slot) = self.properties().pop() else {
                break;
            };
            if slot.flags == 0 {
                continue;
            }
            let Some((part, root)) = self.objects.parts_of(slot.local_id) else {
                continue;
            };
            if slot.flags & OBJECT != 0 {
                objects.push(object_block(&part, &root));
                physics.push(physics_of(&part));
                budget = budget.saturating_sub(OBJECT_COST);
            } else if slot.flags & PHYSICS != 0 {
                physics.push(physics_of(&part));
                budget = budget.saturating_sub(PHYSICS_COST);
            }
            if slot.flags & FAMILY != 0 {
                families.push(family_payload(&part, &root, slot.request_flags));
                budget = budget.saturating_sub(FAMILY_COST);
            }
        }
        PropertyDrain {
            objects,
            families,
            physics,
        }
    }

    /// The oldest `max` waiting avatar packets, in the order the frame sent
    /// them. The rest stay for the next pass.
    pub fn take_avatar_packets(&self, max: usize) -> Vec<AvatarPacket> {
        self.packets().take(max)
    }

    /// `SendEntityUpdate` for an avatar's terse flags. A full queue refuses
    /// the update (`region.entity-updates`); priorities 0 and 1 are kept.
    pub(crate) fn offer_terse(&self, priority: u8, local_id: u32) {
        let queued = self.queue().enqueue(priority, local_id, TERSE_UPDATE);
        if queued {
            self.wake.notify_one();
        }
    }

    /// Drop every queued update for these ids, as `SendEntityUpdate` with
    /// `SendInTransit` alone does. A crossed group's queue is emptied this
    /// way before its transit mark is cleared.
    pub(crate) fn drop_queued(&self, local_ids: &[u32]) {
        self.queue().remove(local_ids);
    }

    /// One full prim update.
    pub fn offer_full(&self, priority: u8, local_id: u32) {
        let queued = self.queue().enqueue(priority, local_id, FULL_UPDATE);
        if queued {
            self.wake.notify_one();
        }
    }

    /// `ScheduleFullAnimUpdate` when the part has animations and the root
    /// carries the mesh-flags entry.
    pub fn offer_full_anim(&self, priority: u8, local_id: u32) {
        let queued = self
            .queue()
            .enqueue(priority, local_id, FULL_UPDATE_WITH_ANIM);
        if queued {
            self.wake.notify_one();
        }
    }

    /// `ScheduleUpdate(PrimUpdateFlags.Animations)` for a part whose group is
    /// no attachment (Q477): the animations bit alone. `SendEntityUpdate`
    /// masks a word with no full-update bit to None (`LLClientView.cs`
    /// 5239-5244), so no entity update rides it — only the dequeue
    /// reservation and the `ObjectAnimation` packet, whose send the root's
    /// mesh-flags entry and the viewer's support gate (5196-5203,
    /// 5698-5700).
    pub fn offer_animation(&self, priority: u8, local_id: u32) {
        let queued = self.queue().enqueue(priority, local_id, ANIMATIONS);
        if queued {
            self.wake.notify_one();
        }
    }

    /// `ScheduleUpdate(PrimUpdateFlags.MaterialOvr | PrimUpdateFlags.FullUpdate)`
    /// (Q505): a full prim update that also sends the part's material overrides,
    /// the separate datagram `needMaterials` writes after the full block. The
    /// `MATERIAL_OVR` bit is what `classify` reads to set `material_override`,
    /// and `FULL_UPDATE` alone strips it, so the word carries both.
    pub fn offer_material(&self, priority: u8, local_id: u32) {
        let queued = self
            .queue()
            .enqueue(priority, local_id, FULL_UPDATE | MATERIAL_OVR);
        if queued {
            self.wake.notify_one();
        }
    }

    /// One `ProcessEntityUpdates` pass. When only a probe fits in the open
    /// datagram, check each queue head under the dequeue lock. A rez follow-up
    /// is offered on a later frame (`Scene::schedule_rez_follow_ups`).
    pub fn drain_pass<B>(
        &self,
        supports_object_animations: bool,
        batch: &mut B,
        mut accepts: impl FnMut(&B, bool) -> bool,
        mut accept: impl FnMut(&mut B, ViewerUpdate),
    ) {
        while accepts(batch, true) {
            let Some(update) =
                self.take_update_for_viewer(supports_object_animations, !accepts(batch, false))
            else {
                break;
            };
            accept(batch, update);
        }
    }

    /// `SendInitialData` with culling off. `probes` is the region cache on and
    /// the viewer's empty-cache bit clear. A cachable group then queues
    /// `UpdateProbe`; every other group keeps its full-update flags.
    pub(crate) fn offer_stored_parts(&self, viewer: &PriorityViewer, probes: bool) {
        let mut queued = false;
        for (entity, local_id, flags) in self.objects.initial_parts() {
            let flags = if probes
                && self
                    .objects
                    .viewer_cachable(local_id, self.objects.now_ticks())
            {
                crate::entity_queue::UPDATE_PROBE
            } else {
                flags
            };
            let priority = best_avatar_responsiveness(viewer, &entity);
            queued |= self.queue().enqueue(priority, local_id, flags);
        }
        if queued {
            self.wake.notify_one();
        }
    }

    /// `LLClientView.ReprioritizeUpdates` while object culling is off.
    /// An unknown local id takes the last queue and does not stop the walk.
    /// `CheckGroupsInView` returns immediately in that configuration.
    pub(crate) fn reprioritize(&self, viewer: &PriorityViewer, avatars: &HashMap<u32, uuid::Uuid>) {
        let objects = Arc::clone(&self.objects);
        let mut queue = self.queue();
        queue.reprioritize(|local_id| {
            let entity = if let Some(agent) = avatars.get(&local_id) {
                PriorityEntity::Avatar { id: *agent }
            } else if let Some(entity) = objects.priority_entity(local_id) {
                entity
            } else {
                return Some((QUEUE_COUNT - 1) as u8);
            };
            Some(best_avatar_responsiveness(viewer, &entity))
        });
    }

    /// `RequestPrim`: queue a full update. `MaterialOvr` follows
    /// `RenderMaterials` being present, not the arrival flags. A probe still
    /// waiting stays a probe, matching `EntityUpdates.UpdateFromNew`.
    pub(crate) fn request_stored(&self, viewer: &PriorityViewer, ids: &[u32]) {
        let mut queued = false;
        for id in ids.iter().take(255) {
            let Some((entity, flags)) = self.objects.request_update(*id) else {
                continue;
            };
            let priority = best_avatar_responsiveness(viewer, &entity);
            queued |= self.queue().enqueue(priority, *id, flags);
        }
        if queued {
            self.wake.notify_one();
        }
    }

    /// Queue one flag word. Tests use this for a probe that is still waiting
    /// when a full update arrives.
    #[cfg(test)]
    pub(crate) fn enqueue_flags(&self, priority: u8, local_id: u32, flags: u32) -> bool {
        let queued = self.queue().enqueue(priority, local_id, flags);
        if queued {
            self.wake.notify_one();
        }
        queued
    }

    /// Dequeue one full or terse entry in Q42 priority order. A caller can
    /// stop at its batch budget without consuming the following entry.
    pub fn take_update(&self) -> Option<ViewerUpdate> {
        self.take_update_for_viewer(false, false)
    }

    /// Reserve a separate animation when this viewer supports it and the queued
    /// part still has a collection. The packet itself also needs the stored
    /// root's mesh-flags entry. A root that lost the entry keeps the full
    /// update and the byte reservation, and skips the animation packet
    /// (`LLClientView.cs` 5196–5203, then 5698–5700). The queue lock is dropped
    /// before the part is read.
    pub fn take_update_for_viewer(
        &self,
        supports_object_animations: bool,
        probe_only: bool,
    ) -> Option<ViewerUpdate> {
        let pass = *self.pass_cull();
        loop {
            let queued = {
                let mut queue = self.queue();
                // Recheck the head under the dequeue lock after every skipped entry.
                if probe_only && queue.peek()?.flags & UPDATE_PROBE == 0 {
                    return None;
                }
                let queued = queue.dequeue()?;
                if queued.flags & KILL != 0 {
                    let local_id = queued.local_id;
                    queue.remove(&[local_id]);
                    drop(queue);
                    self.drop_properties(&[local_id]);
                    if self.note_pass_kill(local_id) {
                        return Some(ViewerUpdate::Kill { local_id });
                    }
                    continue;
                }
                // `LLClientView.cs` 5070: a group a crossing has taken sends
                // nothing unless the update is flagged `SendInTransit`.
                if queued.flags & crate::entity_queue::SEND_IN_TRANSIT == 0
                    && self.objects.in_transit(queued.local_id)
                {
                    continue;
                }
                // Distance test for a part that is not already in view. Kills are
                // not culled. A group already in view keeps the update it had.
                // Lock order: queue (held), then view, then needs. The part
                // lookup waits until that lock is dropped.
                let cull = {
                    let view = self.groups_in_view();
                    let mut needs = self.needs_full();
                    cull_dequeued(&self.objects, &pass, &view, &mut needs, &queued)
                };
                if cull {
                    continue;
                }
                queued
            };
            if let Some(view) = self.objects.view(queued.local_id) {
                if queued.flags & UPDATE_PROBE != 0 {
                    let Ok(update) = view.update.as_ref() else {
                        continue;
                    };
                    return Some(ViewerUpdate::Probe {
                        local_id: queued.local_id,
                        crc: update.crc(),
                        flags: update.viewer_update_flags(pass.agent_id),
                    });
                }
                let classified = classify(queued.flags, true);
                // An animation rides on the full update. A terse-only word does not.
                if classified.field == Some(FieldPacket::Terse) && !classified.animations {
                    let point = self.objects.attachment_point(queued.local_id);
                    // `RelativePosition`'s selector, read for the group the part
                    // belongs to: a worn root writes `AttachedPos` (Q571a).
                    let is_attachment = self.objects.is_attachment(queued.local_id);
                    return Some(ViewerUpdate::PrimTerse(prim_block(
                        &view.part,
                        point,
                        is_attachment,
                    )));
                }
                // The charge is the dequeue (`LLClientView.cs` 5196–5203). The
                // root check only decides whether the packet is emitted.
                let collection = if supports_object_animations
                    && queued.flags & crate::entity_queue::ANIMATIONS != 0
                {
                    view.part.animations.clone()
                } else {
                    None
                };
                let animation_count = collection.as_ref().map(Vec::len);
                let animations = if self.objects.root_has_mesh_flags(queued.local_id) {
                    collection
                } else {
                    None
                };
                return Some(ViewerUpdate::Full {
                    queued,
                    part: view.part,
                    animations,
                    animation_count,
                    update: view.update,
                    cachable: pass.viewer_cache
                        && self
                            .objects
                            .viewer_cachable(queued.local_id, self.objects.now_ticks()),
                });
            }
            // `ProcessEntityUpdates`: a queued update for a deleted group's root
            // becomes one root kill when this pass has not already recorded it.
            // A child update is dropped (`part == grp.RootPart`, LLClientView.cs
            // 5075–5087).
            if let Some(removed) = self.objects.removed_part(queued.local_id) {
                if removed.is_root && self.note_pass_kill(removed.root_local_id) {
                    let local_id = removed.root_local_id;
                    self.drop_properties(&[local_id]);
                    return Some(ViewerUpdate::Kill { local_id });
                }
                continue;
            }
            if let Some(avatar) = self.board.get(queued.local_id) {
                return Some(ViewerUpdate::Terse(avatar_block(&avatar)));
            }
        }
    }

    /// Whether an avatar-only consumer can dequeue a terse entry without taking stored parts.
    pub fn has_avatar_terse(&self) -> bool {
        self.queue().has_avatar_terse()
    }

    /// Notified after an offer. A permit is kept while nobody waits.
    pub fn wake(&self) -> Arc<Notify> {
        Arc::clone(&self.wake)
    }

    /// `HandleHasUpdates` for the task category.
    pub fn has_updates(&self) -> bool {
        !self.queue().is_empty() || !self.properties().is_empty()
    }

    /// `ProcessEntityUpdates(maxUpdatesBytes)` for avatar terse updates. A
    /// budget of 0 or less is a flush. An avatar that left the region is
    /// skipped. Each block is built from the board as it is taken.
    pub fn take_terse(&self, max_bytes: i32) -> Vec<[u8; AVATAR_TERSE_LEN]> {
        let mut budget = if max_bytes <= 0 { i32::MAX } else { max_bytes };
        let mut blocks = Vec::new();
        let mut queue = self.queue();
        while budget > 0 {
            let Some(update) = queue.dequeue_avatar_terse() else {
                break;
            };
            let Some(avatar) = self.board.get(update.local_id) else {
                continue;
            };
            if blocks.is_empty() {
                budget = budget.saturating_sub(TERSE_LIST_BYTES);
            }
            budget = budget.saturating_sub(AVATAR_TERSE_BYTES);
            blocks.push(avatar_block(&avatar));
        }
        blocks
    }
}

/// `CheckGroupsInView`'s priority walk. `None` would stop the walk, so an
/// unknown id stays on the last queue.
fn queued_priority(
    objects: &StoredScene,
    board: &AvatarBoard,
    viewer: &PriorityViewer,
    own_local_id: u32,
    local_id: u32,
) -> u8 {
    if own_local_id != 0 && local_id == own_local_id {
        return 0;
    }
    if board.get(local_id).is_some() {
        return u8::from(local_id != own_local_id);
    }
    let Some(group) = objects.cull_group(local_id) else {
        return (QUEUE_COUNT - 1) as u8;
    };
    let Some(member) = group
        .members
        .iter()
        .find(|member| member.local_id == local_id)
    else {
        return (QUEUE_COUNT - 1) as u8;
    };
    best_avatar_responsiveness(viewer, &member_entity(&group, member))
}

fn member_entity(group: &CullGroup, member: &CullMember) -> PriorityEntity {
    PriorityEntity::Prim {
        id: member.uuid,
        linkset: group.root_uuid,
        attachment: group.attachment,
        physical: group.physical,
        position: group.group_position,
    }
}

/// The update-loop distance test (`LLClientView.cs` 5152–5181).
///
/// True when this dequeued update must not be delivered. A group that is
/// inside and not yet in view is collected. `finish_update_pass` marks it in
/// view and queues `CancelKill`, plus `UpdateProbe` for a cachable group,
/// after the pass (5795–5807). A probe of a group inside the range still
/// reaches the viewer: 5175 adds the group to `GroupsNeedFullUpdate` only
/// when the cache is off or the update is not a probe.
fn cull_dequeued(
    objects: &StoredScene,
    pass: &PassCull,
    view: &HashSet<u32>,
    needs: &mut NeedsFull,
    queued: &QueuedUpdate,
) -> bool {
    if !pass.enabled {
        return false;
    }
    let Some(span) = objects.group_span(queued.local_id) else {
        return false;
    };
    // In view, or an attachment, before the bounds test. The attachment half is
    // `IsAttachmentCheckFull()` (816–820): the admission shape test or the group
    // flag the attach writer sets (Q571a).
    if span.attachment
        || objects.is_attachment(span.root_local_id)
        || view.contains(&span.root_local_id)
    {
        return false;
    }
    if needs.contains(span.root_local_id) {
        return true;
    }
    if culling::outside(span.center, pass.position, span.radius, pass.range) {
        return true;
    }
    if pass.viewer_cache && queued.flags & UPDATE_PROBE != 0 {
        // 5175 falls through: the probe is delivered, and the group is not
        // marked as needing a full update.
        return false;
    }
    needs.push(span.root_local_id);
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_still_root_packs_the_improved_terse_block() {
        let mut part = crate::xml::blank_part();
        part.local_id = 7;
        part.parent_id = 0;
        part.shape.pcode = 9;
        part.shape.state = 0;
        part.group_position = [128.0, 130.0, 22.25];
        part.rotation = [0.0, 0.0, 0.0, 1.0];
        let block = prim_block(&part, 0, false);
        assert_eq!(u32::from_le_bytes(block[0..4].try_into().unwrap()), 7);
        assert_eq!(block[4], 0);
        assert_eq!(block[5], 0);
        assert_eq!(
            [
                f32::from_le_bytes(block[6..10].try_into().unwrap()),
                f32::from_le_bytes(block[10..14].try_into().unwrap()),
                f32::from_le_bytes(block[14..18].try_into().unwrap()),
            ],
            [128.0, 130.0, 22.25]
        );
        assert_eq!(&block[18..24], &[0xff, 0x7f, 0xff, 0x7f, 0xff, 0x7f]);
        assert_eq!(
            &block[30..38],
            &[0xff, 0x7f, 0xff, 0x7f, 0xff, 0x7f, 0xff, 0xff]
        );
    }

    /// A tree keeps its species in `Shape.State` (`VegetationModule.cs` 83).
    /// Byte 4 is that species, nibble-swapped. The position stays the group
    /// position: the tree is not an attachment (`PCode.Tree` is 255).
    #[test]
    fn a_tree_writes_its_species_and_its_group_position() {
        let mut part = crate::xml::blank_part();
        part.local_id = 11;
        part.shape.pcode = 255;
        part.shape.state = 3;
        part.group_position = [10.0, 20.0, 30.0];
        part.attached_pos = [0.0, 0.0, 0.0];
        let block = prim_block(&part, part.shape.state, false);
        assert_eq!(block[4], 0x30);
        assert_eq!(
            [
                f32::from_le_bytes(block[6..10].try_into().unwrap()),
                f32::from_le_bytes(block[10..14].try_into().unwrap()),
                f32::from_le_bytes(block[14..18].try_into().unwrap()),
            ],
            [10.0, 20.0, 30.0]
        );
    }

    /// `ParentGroup.AttachmentPoint` is the root's shape state on every part.
    /// The root position is the group position: this group is not attached.
    #[test]
    fn a_child_of_an_attachment_writes_the_root_attachment_byte() {
        use uuid::Uuid;

        let mut root = crate::xml::blank_part();
        root.uuid = Uuid::from_u128(1);
        root.shape.pcode = 9;
        root.shape.state = 0x12;
        root.attached_pos = [1.0, 2.0, 3.0];
        root.group_position = [7.0, 8.0, 9.0];
        let mut child = crate::xml::blank_part();
        child.uuid = Uuid::from_u128(2);
        child.shape.pcode = 9;
        child.offset = [4.0, 5.0, 6.0];
        let mut next = 10u32;
        let scene = crate::stored_scene::StoredScene::admit(
            Arc::new(vec![crate::ObjectGroup {
                from_item_id: Uuid::nil(),
                rez_parameter: None,
                parts: vec![root, child],
            }]),
            None,
            crate::PhysicsScaleLimits::default(),
            true,
            false,
            || {
                let id = next;
                next += 1;
                id
            },
        );
        let root_id = scene.groups[0].parts[0].local_id;
        let child_id = scene.groups[0].parts[1].local_id;
        let feed = ViewerFeed::with_objects(AvatarBoard::default(), Arc::new(scene));
        // The pin's nibble swap written out as the byte it produces, not as the
        // swap recomputed: `LLClientView.cs` 7181–7182 takes
        // `attachPoint = 0xff & ParentGroup.AttachmentPoint` and writes
        // `(byte)(attachPoint << 4 | attachPoint >> 4)`, so the root's state
        // `0x12` comes out `0x21`. `a_tree_writes_its_species_and_its_group_position`
        // above does the same with state 3 and `0x30`. (Q571a)
        let point = 0x21u8;
        feed.offer_terse(1, child_id);
        let Some(ViewerUpdate::PrimTerse(block)) = feed.take_update() else {
            panic!("child terse missing");
        };
        assert_eq!(block[4], point);
        assert_eq!(
            [
                f32::from_le_bytes(block[6..10].try_into().unwrap()),
                f32::from_le_bytes(block[10..14].try_into().unwrap()),
                f32::from_le_bytes(block[14..18].try_into().unwrap()),
            ],
            [4.0, 5.0, 6.0]
        );
        feed.offer_terse(1, root_id);
        let Some(ViewerUpdate::PrimTerse(block)) = feed.take_update() else {
            panic!("root terse missing");
        };
        assert_eq!(block[4], point);
        assert_eq!(
            [
                f32::from_le_bytes(block[6..10].try_into().unwrap()),
                f32::from_le_bytes(block[10..14].try_into().unwrap()),
                f32::from_le_bytes(block[14..18].try_into().unwrap()),
            ],
            [7.0, 8.0, 9.0]
        );
    }

    /// The same group with `IsAttachment` set. `RelativePosition`
    /// (`SceneObjectPart.cs` 973–989) reads `ParentGroup.IsAttachment`, not the
    /// state byte, so the worn root writes `AttachedPos` while byte 4 keeps the
    /// point. The test above pins the false side of the same selector, and a
    /// wrong implementation that keeps selecting on the state byte passes it and
    /// fails here (Q571a).
    #[test]
    fn a_worn_root_writes_its_attached_position() {
        use uuid::Uuid;

        let mut root = crate::xml::blank_part();
        root.uuid = Uuid::from_u128(1);
        root.shape.pcode = 9;
        root.shape.state = 0x12;
        root.attached_pos = [1.0, 2.0, 3.0];
        root.group_position = [7.0, 8.0, 9.0];
        let mut next = 10u32;
        let scene = crate::stored_scene::StoredScene::admit(
            Arc::new(vec![crate::ObjectGroup {
                from_item_id: Uuid::nil(),
                rez_parameter: None,
                parts: vec![root],
            }]),
            None,
            crate::PhysicsScaleLimits::default(),
            true,
            false,
            || {
                let id = next;
                next += 1;
                id
            },
        );
        let root_id = scene.groups[0].parts[0].local_id;
        // The group-side half of the writer the attach path drives (P2.13c). An
        // admitted group has no runtime part, so the registry carries the fact
        // and the stored part keeps its own `AttachedPos`.
        scene.set_attachment(root_id, 0x12);
        let feed = ViewerFeed::with_objects(AvatarBoard::default(), Arc::new(scene));
        feed.offer_terse(1, root_id);
        let Some(ViewerUpdate::PrimTerse(block)) = feed.take_update() else {
            panic!("root terse missing");
        };
        // `0x21`, the byte `LLClientView.cs` 7182's nibble swap produces from
        // the point `0x12` seated above, and not `0x12.rotate_right(4)`
        // recomputed with the operation `prim_block` is being checked against.
        // (Q571a)
        assert_eq!(block[4], 0x21, "byte 4 is still the point");
        assert_eq!(
            [
                f32::from_le_bytes(block[6..10].try_into().unwrap()),
                f32::from_le_bytes(block[10..14].try_into().unwrap()),
                f32::from_le_bytes(block[14..18].try_into().unwrap()),
            ],
            [1.0, 2.0, 3.0],
            "a worn root writes AttachedPos, not the group position"
        );
    }

    /// The same worn root seated at a point over a zero stored byte — the
    /// shape the review's third finding names. The admitted half is immutable,
    /// so `set_attachment` wrote the registry only, and before the registry
    /// read byte 4 was built from the stored 0: "worn, at point 0" while
    /// `IsAttachment` was set. The pin cannot reach that state, because
    /// `AttachmentPoint`'s setter writes `Shape.State` on the mutable part it
    /// seats (`SceneObjectGroup.cs` 453–457), so the block follows the seat:
    /// byte 4 is `0x40`, the nibble swap `LLClientView.cs` 7182–7183 produces
    /// from 4. The test above pre-sets the stored byte to the seated point
    /// and cannot see the difference; this one cannot pre-set it and does.
    /// (Q571a)
    #[test]
    fn a_worn_root_over_a_zero_stored_byte_writes_its_registry_point() {
        use uuid::Uuid;

        let mut root = crate::xml::blank_part();
        root.uuid = Uuid::from_u128(1);
        root.shape.pcode = 9;
        root.shape.state = 0;
        root.attached_pos = [1.0, 2.0, 3.0];
        root.group_position = [7.0, 8.0, 9.0];
        let mut next = 10u32;
        let scene = crate::stored_scene::StoredScene::admit(
            Arc::new(vec![crate::ObjectGroup {
                from_item_id: Uuid::nil(),
                rez_parameter: None,
                parts: vec![root],
            }]),
            None,
            crate::PhysicsScaleLimits::default(),
            true,
            false,
            || {
                let id = next;
                next += 1;
                id
            },
        );
        let root_id = scene.groups[0].parts[0].local_id;
        // The group-side half of the writer the attach path drives (P2.13c).
        // The registry carries the fact and the point; the stored part keeps
        // its zero byte.
        scene.set_attachment(root_id, 4);
        let feed = ViewerFeed::with_objects(AvatarBoard::default(), Arc::new(scene));
        feed.offer_terse(1, root_id);
        let Some(ViewerUpdate::PrimTerse(block)) = feed.take_update() else {
            panic!("root terse missing");
        };
        assert_eq!(
            block[4], 0x40,
            "byte 4 is the registry point 4 swapped, not the stored 0"
        );
        assert_eq!(
            [
                f32::from_le_bytes(block[6..10].try_into().unwrap()),
                f32::from_le_bytes(block[10..14].try_into().unwrap()),
                f32::from_le_bytes(block[14..18].try_into().unwrap()),
            ],
            [1.0, 2.0, 3.0],
            "a worn root writes AttachedPos, not the group position"
        );
    }

    /// `CheckGroupsInView`'s skip, `LLClientView.cs` 5887
    /// (`grp.IsDeleted || grp.IsAttachment || grp.HiddenForCrossing`): a worn
    /// group is neither added to `GroupsInView` nor killed, whatever the range
    /// covers. Both groups are inside a 64 m range here, so the same scene
    /// tracks both before the mark and only the unworn one after it: the skip is
    /// the flag, not the position, and a wrong implementation that drops the
    /// registry read tracks both throughout (Q571a).
    #[test]
    fn a_worn_group_is_not_tracked_as_in_view() {
        use uuid::Uuid;

        let group = |uuid: u128, position: [f32; 3]| {
            let mut part = crate::xml::blank_part();
            part.uuid = Uuid::from_u128(uuid);
            part.group_position = position;
            part.shape.pcode = 9;
            part.shape.scale = [1.0, 1.0, 1.0];
            crate::ObjectGroup {
                from_item_id: Uuid::nil(),
                rez_parameter: None,
                parts: vec![part],
            }
        };
        let mut next = 10u32;
        let scene = crate::stored_scene::StoredScene::admit(
            Arc::new(vec![
                group(2, [150.0, 128.0, 25.0]),
                group(1, [132.0, 128.0, 25.0]),
            ]),
            None,
            crate::PhysicsScaleLimits::default(),
            true,
            false,
            || {
                let id = next;
                next += 1;
                id
            },
        );
        let worn = scene.groups[0].parts[0].local_id;
        let kept = scene.groups[1].parts[0].local_id;
        let objects = Arc::new(scene);
        let feed = ViewerFeed::with_objects(AvatarBoard::default(), Arc::clone(&objects));
        feed.configure_culling(crate::culling::settings(true, false, 5000.0, 32.0));
        feed.set_viewer(Uuid::from_u128(7));
        feed.publish_pose([128.0, 128.0, 25.0], 16.0);
        let looker = crate::prioritizer::PriorityViewer {
            agent_id: Uuid::from_u128(7),
            position: Some([128.0, 128.0, 25.0]),
            sitting_on: None,
        };
        // `in_view_roots` sorts, and `admit` hands the ids out in group order,
        // so the expected list is sorted here too rather than in admission order.
        let mut both = vec![kept, worn];
        both.sort_unstable();
        feed.check_groups_in_view(&looker, 0, 16.0);
        assert_eq!(
            feed.in_view_roots(),
            both,
            "unmarked: both groups are inside the range"
        );
        objects.set_attachment(worn, 4);
        feed.check_groups_in_view(&looker, 0, 16.0);
        assert_eq!(
            feed.in_view_roots(),
            vec![kept],
            "worn: skipped, and no kill either"
        );
        assert_ne!(kept, worn);
    }

    /// `cull_dequeued`'s attachment term, driven through the real dequeue. A
    /// group outside the viewer's range, not in view and not owing a full
    /// update is dropped from the pass, so deleting
    /// `objects.is_attachment(span.root_local_id)` drops a seated group's queued
    /// update and this test goes red. The rule is the one `CheckGroupsInView`
    /// applies at `LLClientView.cs` 5887 (Q571a).
    #[test]
    fn a_worn_group_outside_the_range_keeps_its_queued_update() {
        use crate::entity_queue::FULL_UPDATE;
        use uuid::Uuid;

        let mut part = crate::xml::blank_part();
        part.uuid = Uuid::from_u128(1);
        // 272 m from the viewer, against a 64 m range.
        part.group_position = [400.0, 128.0, 25.0];
        part.shape.pcode = 9;
        part.shape.scale = [1.0, 1.0, 1.0];
        let mut next = 10u32;
        let objects = Arc::new(crate::stored_scene::StoredScene::admit(
            Arc::new(vec![crate::ObjectGroup {
                from_item_id: Uuid::nil(),
                rez_parameter: None,
                parts: vec![part],
            }]),
            None,
            crate::PhysicsScaleLimits::default(),
            true,
            false,
            || {
                let id = next;
                next += 1;
                id
            },
        ));
        let root_id = objects.groups[0].parts[0].local_id;
        let feed = ViewerFeed::with_objects(AvatarBoard::default(), Arc::clone(&objects));
        feed.configure_culling(crate::culling::settings(true, false, 5000.0, 32.0));
        feed.set_viewer(Uuid::from_u128(7));
        feed.publish_pose([128.0, 128.0, 25.0], 16.0);

        feed.begin_update_pass();
        assert!(feed.queue().enqueue(4, root_id, FULL_UPDATE));
        assert!(
            feed.take_update().is_none(),
            "outside the range, not in view: dropped"
        );

        // The same group, seated. Nothing else about the scene changes, and the
        // span's own shape term is still false: `blank_part` carries no
        // primitive state, so only the registry can answer.
        objects.set_attachment(root_id, 4);
        feed.begin_update_pass();
        assert!(feed.queue().enqueue(4, root_id, FULL_UPDATE));
        let Some(update) = feed.take_update() else {
            panic!("a worn group's queued update survives the distance test");
        };
        assert!(matches!(update, ViewerUpdate::Full { .. }));
    }

    #[tokio::test]
    async fn animation_dequeue_requires_the_flag_viewer_support_and_a_collection() {
        use crate::entity_queue::{FULL_UPDATE, FULL_UPDATE_WITH_ANIM};
        use crate::test_store::CopiedStore;
        use crate::{ObjectAnimation, ObjectStoreKind, TerrainFrame, open_objects};
        use uuid::Uuid;

        let store = CopiedStore::new("prim-updates/scene.db");
        let region = Uuid::from_u128(0x6d1a7f4e_0c3b_4f53_9a1e_5f0e3c2a9b01);
        let mut groups = open_objects(&store.connection(), region, ObjectStoreKind::Sqlite)
            .await
            .unwrap();
        let animation = ObjectAnimation {
            id: Uuid::from_u128(1),
            name: "turn".into(),
            sequence: 9,
        };
        let mesh = vec![1, 0x70, 0, 4, 0, 0, 0, 1, 0, 0, 0];
        for (group, collection) in
            groups
                .iter_mut()
                .zip([None, Some(vec![]), Some(vec![animation.clone()])])
        {
            group.parts[0].animations = collection;
            group.parts[0].shape.extra_params = mesh.clone();
        }
        // Queued after the root lost the mesh-flags entry. The full update
        // still leaves and the dequeue still reserves the animation. The
        // animation packet does not.
        assert!(groups.len() > 3, "stale-root fixture");
        groups[3].parts[0].animations = Some(vec![animation.clone()]);
        groups[3].parts[0].shape.extra_params = vec![0];
        let frame = TerrainFrame::with_objects(None, Arc::new(groups), None).unwrap();
        let groups = frame.stored_groups();
        let feed = frame.new_feed();

        // Inject the flag even on the part with no collection, independently
        // of the SendUpdateToClient filter that normally clears it at offer.
        // The last column is the dequeue reservation, which survives a missing
        // root entry (`LLClientView.cs` 5196–5203).
        for (index, flags, supported, packet, charge) in [
            (0, FULL_UPDATE_WITH_ANIM, true, None, None),
            (1, FULL_UPDATE_WITH_ANIM, true, Some(&[][..]), Some(0)),
            (
                2,
                FULL_UPDATE_WITH_ANIM,
                true,
                Some(std::slice::from_ref(&animation)),
                Some(1),
            ),
            (2, FULL_UPDATE_WITH_ANIM, false, None, None),
            (2, FULL_UPDATE, true, None, None),
            (3, FULL_UPDATE_WITH_ANIM, true, None, Some(1)),
        ] {
            let id = groups[index].parts[0].local_id;
            assert!(feed.queue().enqueue(4, id, flags));
            let Some(ViewerUpdate::Full {
                queued,
                animations,
                animation_count,
                ..
            }) = feed.take_update_for_viewer(supported, false)
            else {
                panic!("missing full update for {id}");
            };
            assert_eq!(queued.flags, flags);
            assert_eq!(animations.as_deref(), packet);
            assert_eq!(animation_count, charge);
        }
    }

    #[test]
    fn a_kill_flag_is_taken_without_a_part() {
        let feed = ViewerFeed::new(AvatarBoard::default());
        assert!(feed.queue().enqueue(2, 41, crate::entity_queue::KILL));
        feed.enqueue_object(41);
        let Some(ViewerUpdate::Kill { local_id }) = feed.take_update() else {
            panic!("kill dequeue");
        };
        assert_eq!(local_id, 41);
        assert!(feed.drain_properties(1_000).objects.is_empty());
    }

    /// One slot is already spent on an open probe datagram. A probe for a
    /// deleted child is dropped, and the following full update stays queued.
    #[test]
    fn a_probe_only_pass_drops_a_deleted_child_and_keeps_the_next_update() {
        use std::sync::atomic::{AtomicU32, Ordering};

        use crate::entity_queue::{FULL_UPDATE, UPDATE_PROBE};
        use crate::xml::blank_part;
        use crate::{ObjectGroup, PhysicsScaleLimits};
        use uuid::Uuid;

        const TEMPORARY_ON_REZ: u32 = 0x2000_0000;

        fn group(ids: &[u128], temporary: bool) -> ObjectGroup {
            ObjectGroup {
                from_item_id: Uuid::nil(),
                rez_parameter: None,
                parts: ids
                    .iter()
                    .enumerate()
                    .map(|(index, id)| {
                        let mut part = blank_part();
                        part.uuid = Uuid::from_u128(*id);
                        part.link_num = i32::try_from(index + 1).unwrap();
                        if temporary {
                            part.flags |= TEMPORARY_ON_REZ;
                        }
                        part
                    })
                    .collect(),
            }
        }

        let next = AtomicU32::new(1);
        let scene = Arc::new(crate::stored_scene::StoredScene::admit(
            Arc::new(vec![
                group(&[1], false),
                group(&[2, 3], false),
                group(&[4], true),
            ]),
            None,
            PhysicsScaleLimits::default(),
            false,
            true,
            || next.fetch_add(1, Ordering::Relaxed),
        ));
        let local = |uuid: u128| {
            scene
                .groups
                .iter()
                .flat_map(|group| &group.parts)
                .find(|part| part.uuid == Uuid::from_u128(uuid))
                .unwrap()
                .local_id
        };
        let good = local(1);
        let link_root = local(2);
        let link_child = local(3);
        let temporary = local(4);
        let feed = ViewerFeed::with_objects(AvatarBoard::default(), Arc::clone(&scene));
        assert!(feed.queue().enqueue(4, good, UPDATE_PROBE));
        assert!(feed.queue().enqueue(4, link_root, UPDATE_PROBE));
        assert!(feed.queue().enqueue(4, link_child, UPDATE_PROBE));
        assert!(feed.queue().enqueue(4, temporary, FULL_UPDATE));
        assert!(scene.remove_group(link_root));

        let Some(ViewerUpdate::Probe { local_id, .. }) = feed.take_update_for_viewer(false, true)
        else {
            panic!("the live probe");
        };
        assert_eq!(local_id, good);
        let Some(ViewerUpdate::Kill { local_id }) = feed.take_update_for_viewer(false, true) else {
            panic!("deleted root");
        };
        assert_eq!(local_id, link_root);
        assert!(feed.take_update_for_viewer(false, true).is_none());
        let Some(ViewerUpdate::Full { queued, .. }) = feed.take_update_for_viewer(false, false)
        else {
            panic!("temporary stayed queued");
        };
        assert_eq!(queued.local_id, temporary);
    }

    fn standing(position: [f32; 3], velocity: [f32; 3]) -> AvatarTerse {
        AvatarTerse {
            local_id: 7,
            state: 0,
            collision_plane: UNIT_W,
            position,
            velocity,
            rotation: [0.0, 0.0, 0.0, 1.0],
            angular_velocity: [0.0; 3],
            full_rotation: false,
        }
    }

    fn sent(now: &AvatarTerse) -> LastSent {
        let mut last = LastSent::default();
        last.store(now);
        last
    }

    #[test]
    fn a_fresh_presence_is_due_and_a_still_one_is_not() {
        let now = standing([128.0, 128.0, 26.0], [0.0; 3]);
        assert!(LastSent::default().due(&now));
        assert!(!sent(&now).due(&now));
    }

    #[test]
    fn rotation_past_a_hundredth_on_x_y_or_z_is_due() {
        let base = standing([10.0, 10.0, 22.0], [0.0; 3]);
        let last = sent(&base);
        for axis in 0..3 {
            let mut now = base;
            now.rotation[axis] += 0.0101;
            assert!(last.due(&now), "axis {axis}");
            let mut near = base;
            near.rotation[axis] += 0.009;
            assert!(!last.due(&near), "axis {axis}");
        }
        // W is not compared.
        let mut w = base;
        w.rotation[3] = 0.5;
        assert!(!last.due(&w));
    }

    #[test]
    fn state_and_the_collision_plane_are_due() {
        let base = standing([10.0, 10.0, 22.0], [0.0; 3]);
        let last = sent(&base);
        let mut state = base;
        state.state = 4;
        assert!(last.due(&state));
        let mut plane = base;
        plane.collision_plane[3] = 1.06;
        assert!(last.due(&plane));
        // Z of the plane is not compared.
        let mut z = base;
        z.collision_plane[2] = 0.5;
        assert!(!last.due(&z));
    }

    #[test]
    fn velocity_past_a_tenth_or_a_stop_is_due() {
        let moving = standing([10.0, 10.0, 22.0], [2.4, 0.0, 0.0]);
        let last = sent(&moving);
        let mut faster = moving;
        faster.velocity[0] = 2.51;
        assert!(last.due(&faster));
        let mut close = moving;
        close.velocity[0] = 2.45;
        assert!(!last.due(&close));
        let stopped = standing(moving.position, [0.0; 3]);
        assert!(last.due(&stopped));
        // A stop is due once.
        assert!(!sent(&stopped).due(&stopped));
    }

    #[test]
    fn five_metres_on_one_axis_or_five_centimetres_when_slow_is_due() {
        let moving = standing([10.0, 10.0, 22.0], [2.4, 0.0, 0.0]);
        let last = sent(&moving);
        let mut walked = moving;
        walked.position[0] = 15.01;
        assert!(last.due(&walked));
        let mut short = moving;
        short.position[0] = 14.9;
        short.position[1] = 14.9;
        assert!(!last.due(&short));
        // Below a squared speed of 0.1, 5 cm on one axis is enough.
        let slow = standing([10.0, 10.0, 22.0], [0.3, 0.0, 0.0]);
        let last = sent(&slow);
        let mut crept = slow;
        crept.position[2] = 22.051;
        assert!(last.due(&crept));
        let mut still = slow;
        still.position[2] = 22.04;
        assert!(!last.due(&still));
        // At a squared speed of 0.1 or more it is not.
        let quick = standing([10.0, 10.0, 22.0], [0.32, 0.0, 0.0]);
        let mut moved = quick;
        moved.position[2] = 22.06;
        assert!(!sent(&quick).due(&moved));
    }

    #[test]
    fn the_initial_data_wait_needs_the_reply_and_the_seeds_then_four_frames() {
        use InitialStep::{Send, Test, Wait};
        let mut wait = InitialData::default();
        // No reply yet: seeds alone do not count.
        assert_eq!(wait.frame(true), Wait);
        wait.handshake_reply();
        assert_eq!(wait.frame(false), Wait);
        assert_eq!(wait.frame(false), Wait);
        // Three frames return early, the fourth runs SendInitialData.
        for _ in 0..3 {
            assert_eq!(wait.frame(true), Wait);
        }
        assert_eq!(wait.frame(true), Send);
        assert_eq!(wait.frame(true), Test);
        assert_eq!(wait.frame(false), Test);
        // A second reply does not restart it.
        wait.handshake_reply();
        assert_eq!(wait.frame(true), Test);
        // A child forgets the reply; the next one waits again.
        wait.made_child();
        assert_eq!(wait.frame(true), Test);
        wait.handshake_reply();
        assert_eq!(wait.frame(true), Wait);
    }

    #[test]
    fn the_block_packs_a_standing_turn_and_a_flying_rotation() {
        let mut avatar = standing([134.0, 128.25, 26.0], [2.4, -0.5, 0.0]);
        avatar.local_id = 0x0102_0304;
        avatar.rotation = [0.1, 0.2, 0.3, 0.9];
        let block = avatar_block(&avatar);
        assert_eq!(&block[0..4], &[4, 3, 2, 1]);
        assert_eq!(block[4], 0);
        assert_eq!(block[5], 1);
        assert_eq!(
            &block[6..22],
            &[0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 128, 63]
        );
        assert_eq!(&block[22..26], &134.0f32.to_le_bytes());
        let u16_at = |at: usize| u16::from_le_bytes([block[at], block[at + 1]]);
        assert_eq!(u16_at(34), float_to_u16(2.4, 128.0));
        assert_eq!(u16_at(36), float_to_u16(-0.5, 128.0));
        assert_eq!([u16_at(40), u16_at(42), u16_at(44)], [0x7fff; 3]);
        assert_eq!([u16_at(46), u16_at(48)], [0x7fff; 2]);
        let scale = 1.0 / (0.3f32 * 0.3 + 0.9 * 0.9).sqrt();
        assert_eq!(u16_at(50), float_to_unit_u16(0.3 * scale));
        assert_eq!(u16_at(52), float_to_unit_u16(0.9 * scale));
        assert_eq!(u16_at(54), float_to_u16(0.0, 64.0));
        // No Z or W: Z 0x7fff, W 0xffff.
        avatar.rotation = [0.0, 0.0, 0.0, 0.0];
        let block = avatar_block(&avatar);
        assert_eq!(&block[50..54], &[0xff, 0x7f, 0xff, 0xff]);
        // Flying: the full rotation.
        avatar.rotation = [0.1, 0.2, 0.3, 0.9];
        avatar.full_rotation = true;
        let block = avatar_block(&avatar);
        let u16_at = |at: usize| u16::from_le_bytes([block[at], block[at + 1]]);
        assert_eq!(u16_at(46), float_to_unit_u16(0.1));
        assert_eq!(u16_at(48), float_to_unit_u16(0.2));
        // A zero plane is written as unit W.
        avatar.collision_plane = [0.0; 4];
        assert_eq!(&avatar_block(&avatar)[18..22], &1.0f32.to_le_bytes());
    }

    #[test]
    fn a_fast_velocity_is_scaled_into_the_range() {
        let avatar = standing([1.0, 1.0, 1.0], [256.0, 64.0, 0.0]);
        let block = avatar_block(&avatar);
        let u16_at = |at: usize| u16::from_le_bytes([block[at], block[at + 1]]);
        assert_eq!(u16_at(34), u16::MAX);
        assert_eq!(u16_at(36), float_to_u16(32.0, 128.0));
    }

    /// Dividing by the length, as the SSE path does, is not multiplying by
    /// its reciprocal in the last bit.
    #[test]
    fn look_at_divides_by_the_length() {
        let axis = [0.3, 0.7, 0.2];
        let length = (0.3f32 * 0.3 + 0.7 * 0.7).sqrt();
        let looked = look_at(axis);
        assert_eq!(looked[0].to_bits(), (0.3f32 / length).to_bits());
        assert_eq!(looked[1].to_bits(), (0.7f32 / length).to_bits());
        let reciprocal = 1.0 / length;
        assert_ne!(
            [looked[0].to_bits(), looked[1].to_bits()],
            [
                (0.3f32 * reciprocal).to_bits(),
                (0.7f32 * reciprocal).to_bits()
            ]
        );
    }

    #[test]
    fn look_at_drops_z_and_a_vertical_camera_is_zero() {
        assert_eq!(look_at([3.0, 4.0, 9.0]), [0.6, 0.8, 0.0]);
        assert_eq!(look_at([0.0, 0.0, 1.0]), [0.0; 3]);
        assert_eq!(look_at([0.0005, 0.0, 1.0]), [0.0; 3]);
    }

    /// The five packings `tools/lookat-oracle`'s packing section runs through
    /// the pinned library's own `Vector3.ClampedToShortsBytes` (50 cases, 0
    /// FAIL), read back as the six bytes this port writes. The constants are
    /// the probe's printed output and not a computation over this file, so a
    /// port that scaled, clamped or rounded differently fails here instead of
    /// agreeing with itself. Each case moves one thing the port decides: the
    /// factor and the zero point, the unwritten vector, the scale, the
    /// below-zero step and the floor. The scaled case reads through the scale,
    /// which runs before the packing: (30, 0, 128) at 64 packs as (15, 0, 64),
    /// so its x answers 40447 — the truncation of (15 + 64) / 64 times 32767.5
    /// — and not 48127, which is 30 packed unscaled. The first case is the
    /// field a stored spin offers, which
    /// `frame::tests::lookat_replay::the_offered_update_blocks_carry_the_stored_spin`
    /// reads off the block itself.
    #[test]
    fn clamped_shorts_takes_the_pins_packing_at_its_branches() {
        let cases: &[([f32; 3], f32, [u16; 3])] = &[
            ([0.0, 0.0, 2.0], 64.0, [32767, 32767, 33791]),
            ([0.0, 0.0, 0.0], 64.0, [32767, 32767, 32767]),
            ([30.0, 0.0, 128.0], 64.0, [40447, 32767, 65535]),
            ([0.0, 0.0, -2.0], 64.0, [32767, 32767, 31743]),
            ([0.0, 0.0, -70.0], 64.0, [32767, 32767, 0]),
        ];
        for (value, range, expected) in cases {
            let mut out = [0u8; 6];
            clamped_shorts(*value, *range, &mut out);
            for (index, chunk) in out.as_chunks::<2>().0.iter().enumerate() {
                assert_eq!(
                    u16::from_le_bytes(*chunk),
                    expected[index],
                    "the packing of {value:?} at the {range} range is not the pin's"
                );
            }
        }
    }

    /// A feed the circuit does not drain refuses the packet past its bound
    /// and reports `region.avatar-packets`. A kill still drops its id's
    /// waiting terse update.
    #[test]
    fn an_undrained_feed_refuses_past_its_bound_and_reports_it() {
        let feed = ViewerFeed::new(AvatarBoard::default());
        feed.offer_terse(1, 7);
        for id in 0..crate::avatars::MAX_AVATAR_PACKETS as u32 {
            feed.send_avatar_packet(AvatarPacket::Kill(vec![id + 100]));
        }
        assert!(feed.has_updates());
        feed.send_avatar_packet(AvatarPacket::Kill(vec![7]));
        assert!(ferroan_diag::metrics().contains("region.avatar-packets"));
        assert!(
            !feed.has_updates(),
            "the kill still drops the waiting update"
        );
        assert!(feed.take_avatar_packets(0).is_empty());
        let taken = feed.take_avatar_packets(usize::MAX);
        assert_eq!(taken.len(), crate::avatars::MAX_AVATAR_PACKETS);
        assert_eq!(taken.last(), Some(&AvatarPacket::Kill(vec![4195])));
    }

    #[test]
    fn a_feed_takes_its_own_avatar_first_and_within_the_budget() {
        let board = AvatarBoard::default();
        let feed = ViewerFeed::new(board.clone());
        for local_id in [1, 2, 3] {
            let mut avatar = standing([local_id as f32, 0.0, 0.0], [0.0; 3]);
            avatar.local_id = local_id;
            board.write(avatar);
        }
        feed.offer_terse(1, 2);
        feed.offer_terse(1, 3);
        feed.offer_terse(0, 1);
        // A second offer merges.
        feed.offer_terse(0, 1);
        assert!(feed.has_updates());
        // 18 + 63 fits one block, then the budget is spent.
        let first = feed.take_terse(81);
        assert_eq!(first.len(), 1);
        assert_eq!(&first[0][0..4], &1u32.to_le_bytes());
        // A block is built from the board when it is taken.
        let mut moved = standing([9.0, 0.0, 0.0], [0.0; 3]);
        moved.local_id = 2;
        board.write(moved);
        let rest = feed.take_terse(0);
        assert_eq!(rest.len(), 2);
        assert_eq!(&rest[0][22..26], &9.0f32.to_le_bytes());
        assert!(!feed.has_updates());
        // An avatar that left is skipped.
        feed.offer_terse(1, 3);
        board.remove(3);
        assert!(feed.take_terse(0).is_empty());
    }

    /// The wind slot holds the newest packet: wind is a state broadcast, and
    /// a packet still waiting is replaced, as a waiting minimap update is.
    #[test]
    fn the_wind_slot_holds_the_newest_packet() {
        use crate::wind::WindPacket;

        let feed = ViewerFeed::new(AvatarBoard::default());
        assert!(feed.take_wind().is_none());
        feed.push_wind(WindPacket {
            kind: 0x37,
            data: vec![1, 2, 3],
        });
        feed.push_wind(WindPacket {
            kind: 0x37,
            data: vec![4, 5],
        });
        assert_eq!(
            feed.take_wind(),
            Some(WindPacket {
                kind: 0x37,
                data: vec![4, 5],
            })
        );
        assert!(feed.take_wind().is_none());
    }

    /// `ProcessEntityUpdates` 5075–5087. The delayed kill records the root. A root
    /// full update in that same pass adds nothing. The next pass turns one root
    /// update into one kill. A child update adds none.
    #[test]
    fn a_deleted_root_update_is_one_kill_and_a_child_update_is_dropped() {
        use std::sync::atomic::{AtomicU32, Ordering};

        use crate::entity_queue::FULL_UPDATE;
        use crate::xml::blank_part;
        use crate::{ObjectGroup, PhysicsScaleLimits};
        use uuid::Uuid;

        let mut root = blank_part();
        root.uuid = Uuid::from_u128(1);
        let mut child = blank_part();
        child.uuid = Uuid::from_u128(2);
        child.link_num = 2;
        let group = ObjectGroup {
            from_item_id: Uuid::nil(),
            rez_parameter: None,
            parts: vec![root, child],
        };
        let next = AtomicU32::new(10);
        let scene = Arc::new(StoredScene::admit(
            Arc::new(vec![group]),
            None,
            PhysicsScaleLimits::default(),
            false,
            false,
            || next.fetch_add(1, Ordering::Relaxed),
        ));
        let ids: Vec<u32> = scene.initial_parts().map(|(_, id, _)| id).collect();
        let root_id = ids[0];
        let child_id = ids[1];
        assert!(scene.remove_group(root_id));
        let feed = ViewerFeed::with_objects(AvatarBoard::default(), scene);
        feed.queue().enqueue(8, child_id, FULL_UPDATE);
        feed.kill_object(root_id);
        let immediate = feed.take_avatar_packets(4);
        assert!(immediate.iter().any(|packet| {
            matches!(packet, AvatarPacket::Kill(ids) if ids.as_slice() == [root_id])
        }));

        feed.begin_update_pass();
        assert!(matches!(
            feed.take_update(),
            Some(ViewerUpdate::Kill { local_id }) if local_id == root_id
        ));
        feed.queue().enqueue(8, root_id, FULL_UPDATE);
        assert!(feed.take_update().is_none());

        feed.queue().enqueue(8, root_id, FULL_UPDATE);
        feed.begin_update_pass();
        assert!(matches!(
            feed.take_update(),
            Some(ViewerUpdate::Kill { local_id }) if local_id == root_id
        ));
        feed.queue().enqueue(8, child_id, FULL_UPDATE);
        assert!(feed.take_update().is_none());

        // A fresh pass that holds only the child sends nothing. Pin8 does not
        // turn that update into a root kill.
        feed.begin_update_pass();
        feed.queue().enqueue(8, child_id, FULL_UPDATE);
        assert!(feed.take_update().is_none());
    }
}
