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
//   Source/OpenSim.Region.Framework/Scenes/ScenePresence.cs
//     (CompleteMovement's SendInitialAvatarDataToAllAgents, appearance and
//      animation loop, SendOtherAgentsAvatarFullToMe, SendAnimPack,
//      HasMovedAway, MakeChildAgent's kills, SendKillTo)
//   Source/OpenSim.Region.Framework/Scenes/Scene.cs (RemoveClient's kill)
//   Source/OpenSim.Region.ClientStack.LindenUDP/LLClientView.cs
//     (SendEntityFullUpdateImmediate, CreateAvatarUpdateBlock's live values,
//      SendKillObject)
//   KanikaBreed/OpenSim-Tranquillity @ c401bceecd1684832ae8ba86a31b5ee01a4ded7b
// Camera constraints also follow ScenePresence.cs 2640–2742 (checkCameraCollision,
// UpdateCameraCollisionPlane, RayCastCameraCallback) at Pin9
// 41f18f983bb2bfc82e033fed410d361ba57d5aa4.
// Ferroan changes: Copyright (c) 2026 Ferroan contributors,
// SPDX-License-Identifier: MIT

//! What one viewer is told about the other avatars, outside the entity
//! queue. C# writes these straight onto the viewer's task category:
//! `SendEntityFullUpdateImmediate`, `SendAppearance`, `SendAnimations` and
//! `SendKillObject`.
//! The frame decides when and to whom; the circuit writes the packets in
//! the order they were queued.
//!
//! - An arrival (`CompleteMovement`) sends the avatar's full update to every
//!   other attached viewer, then its appearance to each of them. Its own
//!   viewer gets both from its circuit. Its animations follow, on its own
//!   viewer and on each of the others (`SendAnimPackToAgent`,
//!   `SendAnimPackToAgentNF`).
//! - `SendInitialData` sends every other root avatar's full update,
//!   appearance and animations to the viewer that has just finished its wait.
//! - A root's animation pack (`SendAnimPack`) goes to every viewer, its own
//!   and children included, whenever its animator owes one.
//! - A root that leaves the region (`RemoveClient`) is killed on every other
//!   viewer. A hop away kills it on every root viewer that has no child in
//!   the destination (`MakeChildAgent`), and a hop out of view range kills
//!   it, and every other root on it, both ways first (`HasMovedAway(false)`).
//!
//! - Every 50th frame each viewer whose circuit is open gets the minimap
//!   dots ([`crate::coarse`]), behind whatever is already waiting.
//!
//! A presence wears its groups in an attachment list — the analogue of
//! `ScenePresence.m_attachments` (`ScenePresence.cs` 300) behind its
//! `AttachmentsSyncLock` (302) — which P2.13c's attach path writes and P2.13b's
//! `GetAttachmentsReport` (`AttachmentsModule.cs` 223, reading the list at 231)
//! reads, beside the pin's own three: `LLClientView.cs` 5126, which drops an
//! update for a group the presence does not list, `BunchOfCaps.cs` 1590, and
//! `CameraOnlyModeModule.cs` 141 (Q571a). The group-side half the readers query
//! is `SceneObjectGroup.IsAttachment` (`SceneObjectGroup.cs` 319–331), and the
//! point it carries is the root's one-byte `Shape.State` (445–458). The
//! module's config section, disable gate and console commands are P2.13b, the
//! attach path P2.13c and the packet compare P2.13g.
//!
//! An avatar is hidden by parcel through `ParcelHideThisAvatar`, which
//! `Scene::hides_from` in `frame.rs` already implements: the hide bit stored
//! with the subject's parcel, a differing viewer parcel, and the receiver's own
//! god exception.

use std::collections::VecDeque;
use std::sync::Arc;

use ferroan_diag::{Kind, REGION_AVATAR_PACKETS, refuse};
use uuid::Uuid;

use crate::animation::Anim;
use crate::coarse::CoarseLocations;

/// Waiting avatar packets per viewer. C# writes them to the outbox with no
/// bound; Ferroan refuses the next one past this (`region.avatar-packets`).
/// The circuit takes them only while its reliable window has room, so a
/// viewer that stops acknowledging leaves them here.
pub const MAX_AVATAR_PACKETS: usize = 4096;

/// What `CreateAvatarUpdateBlock` and `SendAppearance` read that the frame
/// does not own: the name, the group title and the stored appearance.
#[derive(Clone, Debug, PartialEq)]
pub struct AvatarLook {
    pub first_name: String,
    pub last_name: String,
    /// `ScenePresence.Grouptitle`. Empty when no groups module set a title.
    pub title: String,
    pub visual_params: Vec<u8>,
    /// `TextureEntry.GetBakesBytes`.
    pub texture: Vec<u8>,
    /// `AvatarAppearance.AvatarHeight`, the Z of `AvatarSize`.
    pub height: f32,
    /// `AvatarPreferencesHoverZ`.
    pub hover: f32,
}

/// One avatar as `CreateAvatarUpdateBlock` reads it when the packet is
/// built: the live presence values at that moment.
#[derive(Clone, Debug, PartialEq)]
pub struct AvatarFull {
    pub agent: Uuid,
    pub local_id: u32,
    pub look: Arc<AvatarLook>,
    pub collision_plane: [f32; 4],
    /// `OffsetPosition`: the region position of an avatar that does not sit,
    /// and the group-relative seat offset (`m_pos`) of one that does.
    pub position: [f32; 3],
    pub velocity: [f32; 3],
    /// `Rotation`, with X and Y already zeroed when the avatar neither flies
    /// nor sits on an object.
    pub rotation: [f32; 4],
    /// `ParentID`: the linkset root's local id when the avatar sits on a prim,
    /// else 0 (`CreateAvatarUpdateBlock` 7537-7541).
    /// `ParentPart.ParentGroup.LocalId`, the seat group's root local id
    /// (`LLClientView.cs` 7537–7541, `SceneObjectGroup.cs` 2026–2029: the
    /// group's local id is its root's), and zero when the avatar does not sit
    /// (`AddZeros(4)`). It is the local id of the part the avatar sits on's
    /// group root, not of the part itself: a child sit names the root.
    pub parent: u32,
}

/// One packet for one viewer, in queue order.
#[derive(Clone, Debug, PartialEq)]
pub enum AvatarPacket {
    /// `SendEntityFullUpdateImmediate` of an avatar.
    Full(AvatarFull),
    /// `SendAppearanceToAgentNF` with cofVersion -1.
    Appearance { agent: Uuid, look: Arc<AvatarLook> },
    /// `SendAnimations`: `agent`'s set as `GetArrays` reads it when queued,
    /// the default first. The circuit builds the blocks for its viewer.
    Animations { agent: Uuid, animations: Vec<Anim> },
    /// `SendKillObject`.
    Kill(Vec<u32>),
    /// The controlling viewer’s camera collision plane.
    CameraConstraint([f32; 4]),
    /// `SendCoarseLocationUpdate`.
    Coarse(CoarseLocations),
    /// `SendAlertMessage`. The text is the dialog body.
    Alert(String),
    /// `SendAgentAlertMessage` to the receiving viewer (P3.61, Q181): the
    /// dialog body the region task carries. `LLClientView.SendAgentAlertMessage`
    /// (`LLClientView.cs` 3232–3243) stamps the viewer's own agent id and
    /// prepends the "/" when the circuit builds the packet.
    AgentAlert(String),
    /// `SendSimStats`: the reporter's packet, sequence still 0.
    SimStats(Box<ferroan_protocol::msgs::SimStats>),
    /// `SendInventoryItemCreateUpdate` (Q213): one copied item's reply, built
    /// for the resolved recipient. C# writes it on the `Asset` throttle
    /// category; Ferroan's circuit carries it with the other avatar packets
    /// on the task outbox (docs/found/Q213.md).
    CreateUpdate(Box<ferroan_protocol::msgs::UpdateCreateInventoryItem>),
    /// `SendBulkUpdateInventory`'s folder packet (Q683): one packet of the
    /// walk `LLClientView.SendBulkUpdateInventoryFolder` runs over a folder
    /// `load iar` placed, for a logged-in owner. C# writes it on the
    /// `Asset` throttle category; Ferroan's circuit carries it with the
    /// other avatar packets on the task outbox, the Q213 deviation
    /// (docs/found/Q683.md).
    BulkUpdate(Box<ferroan_protocol::msgs::BulkUpdateInventory>),
    /// `SendEconomyData` (Q614): the money module's answer to an
    /// `EconomyDataRequest`. `LLClientView.SendEconomyData` sets the reliable
    /// flag and writes it on the task category (3062–3088).
    EconomyData(ferroan_protocol::msgs::EconomyData),
    /// `SendMoneyBalance` (Q614): the money module's balance reply, written
    /// on the task category (`LLClientView.cs` 2320–2338).
    MoneyBalanceReply(ferroan_protocol::msgs::MoneyBalanceReply),
    /// `SendInstantMessage` (Q625): the rewritten offer a recipient in the
    /// region is sent once the copy is in their inventory
    /// (`InventoryTransferModule.cs` 250-257). The packet is built for the
    /// resolved recipient. C# writes it on the `Unknown` throttle category
    /// (`m_udpServer.SendUDPPacket(m_udpClient, buf, ThrottleOutPacketType.Unknown)`,
    /// `LLClientView.cs` 1255); Ferroan's circuit models only the LAND, RESEND,
    /// TASK and WIND categories, so it carries this with the other avatar
    /// packets on the task outbox, as it does `CreateUpdate` above whose pin
    /// category is `Asset`.
    InstantMessage(Box<ferroan_protocol::msgs::ImprovedInstantMessage>),
    /// `SendPayPrice` (Q615): the money module's pay price reply, written
    /// on the task category (`LLClientView.cs` 2339–2371). The packet class
    /// defaults the reliable flag on and the template leaves it unencoded,
    /// so the circuit writes it reliable and not zero-coded.
    PayPriceReply(ferroan_protocol::msgs::PayPriceReply),
    /// `SendRegionInfoToEstateMenu` (Q616a): the region's live estate and
    /// region-settings state for one client, built by
    /// [`crate::region_info::RegionInfoModel::packet`]. C# writes it with
    /// `OutPacket` on the `Task` category (`LLClientView.cs` 6676), so the
    /// circuit carries it reliable and zero-coded like the other task
    /// packets.
    RegionInfo(Box<ferroan_protocol::msgs::RegionInfo>),
    /// `SendEstateCovenantInformation` (Q724): the `EstateCovenantReply` (204)
    /// the (203) `EstateCovenantRequest` answers, built by
    /// [`crate::region_info::RegionInfoModel::estate_covenant_reply`] from the
    /// live model. C# writes it with `OutPacket` on the `Task` category
    /// (`LLClientView.cs` 6688), like the `RegionInfo` above; the template
    /// marks it `Unencoded`, so the circuit carries it reliable and plain.
    EstateCovenantReply(Box<ferroan_protocol::msgs::EstateCovenantReply>),
    /// `SendEstateList` (Q617): one chunk of the estate access list reply —
    /// the `setaccess` method of the estate owner message — built by
    /// [`crate::estate::estate_list_packets`]. C# writes it with `OutPacket`
    /// on the `Task` category (`LLClientView.cs` 6562–6563), so the circuit
    /// carries it reliable and, as the template marks 260, zero-coded. The
    /// frame builds the packet and leaves `AgentData.SessionID` nil; this
    /// side stamps the circuit's own session, which is what `SessionId` is.
    EstateAccessList(Box<ferroan_protocol::msgs::EstateOwnerMessage>),
    /// `SendRegionHandshake` (Q621): the region handshake the estate terrain
    /// write resends, built by the region's installed
    /// [`crate::terrain_handshake::HandshakeBuilder`] for this viewer and
    /// carrying that viewer's post-write terrain. C# writes it
    /// with `SendUDPPacket` on the `Unknown` category
    /// (`LLClientView.cs` 1049), a category Ferroan's circuit does not model,
    /// so the circuit carries it on the task outbox as it does `CreateUpdate`
    /// and `BulkUpdate` above (docs/found/Q213.md, docs/found/Q683.md). The
    /// packet's own coding is the template's: reliable and zero-coded, the same
    /// bytes the login send writes.
    RegionHandshake(Box<ferroan_protocol::msgs::RegionHandshake>),
    /// `SendHealth` (Q572): the health the heal tick, `setHealthWithUpdate` and
    /// the damage door hand the presence's own viewer, as a `HealthMessage` on
    /// the task throttle (`LLClientView.cs` 3439–3445).
    Health(f32),
    /// `SendSitResponse` (Q198a): the sit response the frame builds for a
    /// viewer that asked to sit on a prim. `LLClientView.SendSitResponse`
    /// (3498–3512) writes it on the task throttle.
    SitResponse(ferroan_protocol::msgs::AvatarSitResponse),
    /// `SendBlueBoxMessage` (Q711): the money module's buy refusal, the
    /// message text from `UUID.Zero` and the empty name
    /// (`SampleMoneyModule.cs` 805, 811). The frame gates it on the buyer not
    /// being a child (3408); the region's mapping builds the instant message
    /// (`LLClientView.SendInstantMessage` 1167–1256), which the pin hand-builds
    /// without spec zero coding (1160–1165), and the circuit sends plain.
    BlueBox(String),
    /// `SendInventoryUpdate`'s `InventoryDescendents` packets (Q711): the buy
    /// worker builds them from the folder read-back after a copy or a contents
    /// move, and the frame delivers them to the buyer. C# writes them on the
    /// `Asset` throttle category without automatic splitting
    /// (`LLClientView.cs` 2432–2495); Ferroan's circuit carries them with the
    /// other avatar packets on the task outbox, as the create-update reply
    /// does (docs/found/Q213.md).
    Descendents(Box<ferroan_protocol::msgs::InventoryDescendents>),
    /// `SendParcelOverlay` (Q647): one 4 m-cell chunk of the region's parcel
    /// map, built for this recipient (`LandManagementModule.SendParcelOverlay`
    /// 1429+). The C# category is land, not avatar; this rides the avatar
    /// feed the way `CreateUpdate` rides the asset one, because a post-edit
    /// re-send has no other route to a seated viewer and the arrival path
    /// only ever sends the circuit's staged copy.
    ParcelOverlay {
        sequence_id: i32,
        data: Box<[u8; 1024]>,
    },
    /// `SendParcelDwellReply` (Q654): the dwell answer to one viewer's
    /// `ParcelDwellRequest`, built for the recipient with its own agent id
    /// (`DwellModule.cs` 97-106, `LLClientView.cs` 4437-4450). C# writes it
    /// on the land category; the circuit encodes it from the land bucket.
    ParcelDwellReply(ferroan_protocol::msgs::ParcelDwellReply),
    /// `SendParcelInfo` (Q701b): the `ParcelInfoReply` the
    /// `ParcelInfoRequest` handler answers with, built by
    /// [`crate::parcels::info::reply_packet`] from the 30-second cache or a
    /// fresh lookup (`LandManagementModule.cs` 2296-2373,
    /// `LLClientView.cs` 3836-3868). The C# category is land, not avatar;
    /// this rides the avatar feed the way `ParcelOverlay` does, reliable and
    /// zero-coded as the template marks packet 55.
    ParcelInfoReply(Box<ferroan_protocol::msgs::ParcelInfoReply>),
    /// `SendForceClientSelectObjects` (Q705): one chunk of the local ids a
    /// parcel selection forces onto this viewer
    /// (`LLClientView.cs` 6920-6962). `reset_list` is the packet's
    /// `Header.ResetList`, set on the first chunk of a selection and clear on
    /// the rest. The frame chunks at `MAX_OBJECTS_PER_PACKET` (251) and sends
    /// nothing for an empty selection, as the pin's loop does. C# writes it on
    /// the task category with `Header.Zerocoded` set (6959) and never clears
    /// the reliable bit the constructed header carries, so it leaves reliable;
    /// the circuit zero codes it the way the terse update does and `build_raw`
    /// clears the flag when coding does not help, as `SendPacketData` does.
    ForceObjectSelect {
        reset_list: bool,
        local_ids: Vec<u32>,
    },
    /// `LLClientView.SendTriggeredSound` (3327–3339): one viewer's
    /// `SoundTrigger`. `SoundModule.TriggerSound` and
    /// `TriggerSoundLimited` send one per root presence they serve.
    TriggeredSound(TriggeredSound),
    /// `SendLandAccessListData` (Q651): one `ParcelAccessListReply` of the
    /// parcel access and ban lists, built by the frame for the requesting
    /// viewer (`LandObject.SendAccessList` 1075-1113,
    /// `LLClientView.SendLandAccessListData` 6895-6920). C# writes it on the
    /// task category, reliable and zero-coded (`OutPacket`, 6917); the packet
    /// class defaults the reliable flag and the template marks 216 zerocoded,
    /// which is what the circuit's default encoding gives.
    AccessListReply(Box<ferroan_protocol::msgs::ParcelAccessListReply>),
    /// `LLClientView.SendAttachedSoundGainChange` (3341–3348): one viewer's
    /// attached-sound volume. `SceneObjectPart.AdjustSoundGain`
    /// (`SceneObjectPart.cs` 2209–2220) sends one to every root client.
    AttachedSoundGainChange(AttachedSoundGainChange),
    /// `ClientSendDetailedEstateData` (Q715): one packet of the estate
    /// floater's reply — the `estateupdateinfo` packet or one `setaccess`
    /// list — built by [`crate::estate_floater::estate_floater`] for the one
    /// client that opened the floater. C# writes both through
    /// `LLClientView.OutPacket` on the `Task` category (`LLClientView.cs`
    /// 6563 and 6724), so this rides the task outbox reliable and zero-coded
    /// as the template marks 260. On the `setaccess` packets the frame stamps
    /// `AgentID` and `TransactionID` and leaves `SessionID` nil; the
    /// `estateupdateinfo` packet leaves both ids nil (6698-6701), so the
    /// circuit stamps a session into neither.
    EstateOwnerMessage(Box<ferroan_protocol::msgs::EstateOwnerMessage>),
    /// `LLClientView.SendParcelMediaUpdate` (Q661, 13081-13097): one viewer's
    /// `ParcelMediaUpdate` (420), built by
    /// [`crate::parcel_media::parcel_media_update`] from the eight fields the
    /// parcel's media change carries. `LandManagementModule`'s cap path does
    /// not send this; the script rows do (P4.G10.5, Q491). C# writes it with
    /// `OutPacket` on the `Task` category (13096), and the template marks 420
    /// `Unencoded` (`message_template.msg` 8991), so the circuit carries it
    /// reliable and plain as the pin's own packet class does — the recording
    /// in `fixtures/parcel-media` shows the `0x40` reliable flag and no zero
    /// coding.
    ParcelMediaUpdate(Box<ferroan_protocol::msgs::ParcelMediaUpdate>),
    /// `LLClientView.SendParcelMediaCommand` (Q661, 13071-13079): one viewer's
    /// `ParcelMediaCommandMessage` (419), the flags, the command and the time
    /// a play, pause, stop or seek carries. Built by
    /// [`crate::parcel_media::parcel_media_command`]. The same `Task` category
    /// (13078) and the same `Unencoded` marking (8978) as the update above.
    ParcelMediaCommandMessage(Box<ferroan_protocol::msgs::ParcelMediaCommandMessage>),
}

/// The two fields `SendAttachedSoundGainChange` (`LLClientView.cs`
/// 3341–3348) writes into `DataBlock`: the part's own UUID and the gain it
/// narrows from the `double` `AdjustSoundGain` clamped (`SceneObjectPart.cs`
/// 2211–2214, 2218).
///
/// `gain` stays an `f32` because the packet carries an `F32`, and the clamp
/// that produced it is `AdjustSoundGain`'s own pair of `if`s, not
/// `SendSound`'s `Utils.Clamp`: a NaN survives the first and reaches the
/// packet, while the second answers 1 for it (`crate::sound`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct AttachedSoundGainChange {
    /// `DataBlock.ObjectID`: `SceneObjectPart.UUID`, the part the volume
    /// belongs to. The packet carries no sound id, so the viewer reads it off
    /// the object it already knows.
    pub object_id: Uuid,
    /// `DataBlock.Gain`, already narrowed as 2218 narrows it.
    pub gain: f32,
}

/// The seven fields `SendTriggeredSound` writes into `SoundData`, in the
/// order the packet carries them. `handle` is the region handle for
/// `TriggerSoundLimited` (451) and the packet's own `Handle` for
/// `TriggerSound` (206), which `HandleSoundTrigger` reads from the viewer.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TriggeredSound {
    pub sound_id: Uuid,
    pub owner_id: Uuid,
    pub object_id: Uuid,
    pub parent_id: Uuid,
    pub handle: u64,
    /// `Position`: the region-local position the sound is triggered at.
    pub position: [f32; 3],
    /// `Gain`, already narrowed to a `float` as the pin narrows it.
    pub gain: f32,
}

// Normalization follows OpenMetaverse.Types/Vector3.cs at a3596616c1c8cf23d2cfb9c71e0b0b4dd36d7d6b.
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
/// Per-viewer state of `ScenePresence.checkCameraCollision` and
/// `RayCastCameraCallback` (`ScenePresence.cs` 2640–2742):
/// `m_doingCamRayCast`, `m_lastCameraRayCastPos`, `m_lastCameraRayCastCam`,
/// `CameraConstraintActive` and `m_lastCameraCollisionPlane`.
pub(crate) struct CameraConstraint {
    active: bool,
    last: [f32; 4],
    casting: bool,
    last_pos: [f32; 3],
    last_cam: [f32; 3],
}

impl Default for CameraConstraint {
    fn default() -> Self {
        Self {
            active: false,
            last: [0.0, 0.0, 0.0, 1.0],
            casting: false,
            last_pos: [0.0; 3],
            last_cam: [0.0; 3],
        }
    }
}

/// What one `checkCameraCollision` did.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum CameraCheck {
    /// Nothing to send and no ray.
    Idle,
    /// `UpdateCameraCollisionPlane` sent this plane.
    Plane([f32; 4]),
    /// `RaycastWorld` with this ray. The reply goes to [`CameraConstraint::callback`].
    Cast(ferroan_physics::CameraRay),
}

/// The far reset `checkCameraCollision` sends (`ScenePresence.cs` 2649 and 2682).
const FAR_RESET: [f32; 4] = [0.9, 0.0, 0.361, -10000.0];
/// The reset `RayCastCameraCallback` sends on a miss (2736).
const MISS_RESET: [f32; 4] = [0.9, 0.0, 0.361, -9000.0];

impl CameraConstraint {
    /// `checkCameraCollision`. `supported` is `SupportsRayCast()`. `seated`
    /// is `ParentID != 0`. `position` is `AbsolutePosition` and `camera` is
    /// `CameraPosition`.
    pub(crate) fn check(
        &mut self,
        supported: bool,
        mouse_look: bool,
        seated: bool,
        position: [f32; 3],
        camera: [f32; 3],
    ) -> CameraCheck {
        if self.casting || !supported {
            return CameraCheck::Idle;
        }
        if mouse_look || seated {
            return self.release(FAR_RESET);
        }
        let mut origin = position;
        origin[2] += 1.0;
        if approx_equals(origin, self.last_pos, 0.2) && approx_equals(camera, self.last_cam, 0.2) {
            return CameraCheck::Idle;
        }
        self.last_cam = camera;
        self.last_pos = origin;
        let mut to_cam = [
            camera[0] - origin[0],
            camera[1] - origin[1],
            camera[2] - origin[2],
        ];
        let squared = to_cam[0] * to_cam[0] + to_cam[1] * to_cam[1] + to_cam[2] * to_cam[2];
        if squared > 0.01 && squared < 400.0 {
            // `(float)Math.Sqrt` of a float is the float square root.
            let length = squared.sqrt();
            let scale = 1.0 / length;
            to_cam = to_cam.map(|x| x * scale);
            self.casting = true;
            return CameraCheck::Cast(ferroan_physics::CameraRay {
                origin,
                direction: to_cam,
                length: length + 1.0,
            });
        }
        self.release(FAR_RESET)
    }

    /// The reset branch: send `plane` and clear the constraint, if one is active.
    fn release(&mut self, plane: [f32; 4]) -> CameraCheck {
        if !self.active {
            return CameraCheck::Idle;
        }
        let sent = self.update(plane);
        self.active = false;
        sent.map_or(CameraCheck::Idle, CameraCheck::Plane)
    }

    /// `UpdateCameraCollisionPlane`: send only a changed plane.
    fn update(&mut self, plane: [f32; 4]) -> Option<[f32; 4]> {
        if plane == self.last {
            return None;
        }
        self.last = plane;
        Some(plane)
    }

    /// `RayCastCameraCallback`. Always clears the cast in flight.
    pub(crate) fn callback(
        &mut self,
        ray: ferroan_physics::CameraReply,
        viewer: u32,
        solid: bool,
    ) -> Option<[f32; 4]> {
        self.casting = false;
        if ray.hit && ray.id != viewer {
            if ray.id != 0 && !solid {
                return None;
            }
            let point = ray.position_bits.map(f32::from_bits);
            let normal = ray.normal_bits.map(f32::from_bits);
            if !point.into_iter().chain(normal).all(f32::is_finite) {
                return None;
            }
            let round =
                |x: f32, scale: f64| ((f64::from(x) * scale).round_ties_even() / scale) as f32;
            let point = point.map(|x| round(x, 10.0));
            let normal = normal.map(|x| round(x, 100.0));
            let squared = normal[0] * normal[0] + normal[1] * normal[1] + normal[2] * normal[2];
            let n = camera_normal(normal, squared);
            self.active = true;
            self.update([
                n[0],
                n[1],
                n[2],
                point[0] * n[0] + point[1] * n[1] + point[2] * n[2],
            ])
        } else if self.active {
            self.active = false;
            self.update(MISS_RESET)
        } else {
            None
        }
    }
}

/// OpenMetaverse `Vector3.ApproxEquals(vec, tolerance)`: each axis within
/// `tolerance`, or within `float.Epsilon` relative to the larger magnitude.
fn approx_equals(a: [f32; 3], b: [f32; 3], tolerance: f32) -> bool {
    a.into_iter().zip(b).all(|(a, b)| {
        let dif = (a - b).abs();
        dif <= tolerance || dif <= a.abs().max(b.abs()) * f32::from_bits(1)
    })
}

fn camera_normal(normal: [f32; 3], squared: f32) -> [f32; 3] {
    if squared <= 1e-6 {
        return [0.0; 3];
    }
    let length = squared.sqrt();
    // Vector3.Normalize uses DIVPS when .NET's Sse41.IsSupported.
    #[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
    if std::is_x86_feature_detected!("sse4.1") {
        return normal.map(|x| x / length);
    }
    let reciprocal = 1.0 / length;
    normal.map(|x| x * reciprocal)
}

/// The packets waiting for one viewer's circuit.
#[derive(Debug, Default)]
pub(crate) struct AvatarPackets {
    waiting: VecDeque<AvatarPacket>,
}

impl AvatarPackets {
    /// Queue one packet. Past [`MAX_AVATAR_PACKETS`] the packet is refused.
    /// A minimap update replaces one still waiting at the back: the circuit
    /// has not taken the older list, and the viewer keeps only the newest.
    pub(crate) fn push(&mut self, packet: AvatarPacket) -> bool {
        if let AvatarPacket::Coarse(_) = &packet
            && let Some(last @ AvatarPacket::Coarse(_)) = self.waiting.back_mut()
        {
            *last = packet;
            return true;
        }
        if self.waiting.len() >= MAX_AVATAR_PACKETS {
            refuse(
                REGION_AVATAR_PACKETS,
                Kind::Hard,
                MAX_AVATAR_PACKETS as u64,
                self.waiting.len() as u64 + 1,
                "avatar-packets",
            );
            return false;
        }
        self.waiting.push_back(packet);
        true
    }

    /// The oldest `max` packets, in order.
    pub(crate) fn take(&mut self, max: usize) -> Vec<AvatarPacket> {
        let count = max.min(self.waiting.len());
        self.waiting.drain(..count).collect()
    }

    #[cfg(test)]
    pub(crate) fn is_empty(&self) -> bool {
        self.waiting.is_empty()
    }
}

/// The rotation `CreateAvatarUpdateBlock` writes: X and Y are zeroed when the
/// avatar neither flies nor sits on an object.
pub(crate) fn block_rotation(rotation: [f32; 4], full: bool) -> [f32; 4] {
    if full {
        rotation
    } else {
        [0.0, 0.0, rotation[2], rotation[3]]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_standing_block_keeps_only_the_yaw() {
        let tilted = [0.1, 0.2, 0.3, 0.9];
        assert_eq!(block_rotation(tilted, false), [0.0, 0.0, 0.3, 0.9]);
        assert_eq!(block_rotation(tilted, true), tilted);
    }

    #[test]
    fn packets_past_the_bound_are_refused_and_the_rest_keep_their_order() {
        let mut packets = AvatarPackets::default();
        for id in 0..MAX_AVATAR_PACKETS as u32 {
            assert!(packets.push(AvatarPacket::Kill(vec![id])));
        }
        assert!(!packets.push(AvatarPacket::Kill(vec![u32::MAX])));
        let first = packets.take(1);
        assert_eq!(first, [AvatarPacket::Kill(vec![0])]);
        let taken = packets.take(usize::MAX);
        assert_eq!(taken.len(), MAX_AVATAR_PACKETS - 1);
        assert_eq!(taken[0], AvatarPacket::Kill(vec![1]));
        assert_eq!(
            taken[MAX_AVATAR_PACKETS - 2],
            AvatarPacket::Kill(vec![MAX_AVATAR_PACKETS as u32 - 1])
        );
        assert!(packets.is_empty());
    }

    fn coarse(you: i16) -> AvatarPacket {
        AvatarPacket::Coarse(CoarseLocations {
            locations: Vec::new(),
            you,
            prey: -1,
            agents: Vec::new(),
        })
    }

    #[test]
    fn a_waiting_minimap_update_is_replaced_only_at_the_back() {
        let mut packets = AvatarPackets::default();
        assert!(packets.push(coarse(0)));
        assert!(packets.push(coarse(1)));
        assert!(packets.push(AvatarPacket::Kill(vec![7])));
        assert!(packets.push(coarse(2)));
        assert_eq!(
            packets.take(usize::MAX),
            [coarse(1), AvatarPacket::Kill(vec![7]), coarse(2)]
        );
    }

    /// Whether `camera_normal` takes the dividing branch the fixture recorded.
    fn divides_on_this_host() -> bool {
        #[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
        {
            std::is_x86_feature_detected!("sse4.1")
        }
        #[cfg(not(any(target_arch = "x86", target_arch = "x86_64")))]
        {
            false
        }
    }

    /// Distance in units in the last place between two finite floats.
    fn ulps(a: u32, b: u32) -> u32 {
        let key = |bits: u32| {
            if bits & 0x8000_0000 == 0 {
                i64::from(bits)
            } else {
                -i64::from(bits & 0x7fff_ffff)
            }
        };
        key(a).abs_diff(key(b)).try_into().unwrap_or(u32::MAX)
    }

    /// Pin9 `checkCameraCollision` and `RayCastCameraCallback` driven step by
    /// step by the file oracle. Part 42 is solid, part 43 is volume detect,
    /// the presence is local 7.
    ///
    /// The fixture was recorded on x86-64, where OpenMetaverse's
    /// `Vector3.Normalize` takes its `Sse41.IsSupported` branch and divides.
    /// Each ray, and on such a host each plane, matches bit for bit. On other
    /// hosts (aarch64 macOS in CI) .NET multiplies by the reciprocal square
    /// root instead (`Vector3.cs` `Normalize` else branch), so the plane
    /// normal may move by one unit in the last place and the plane distance
    /// by a few.
    #[test]
    fn camera_checks_match_the_pinned_presence() {
        let plane_ulps = if divides_on_this_host() { 0 } else { 8 };
        let text = include_str!("../../../fixtures/jolt-file/camera/rays.txt");
        let hex = |t: &str| u32::from_str_radix(t, 16).unwrap();
        let vec3 = |t: &[&str]| [hex(t[0]), hex(t[1]), hex(t[2])];
        struct Step<'a> {
            input: Vec<&'a str>,
            rays: Vec<[u32; 7]>,
            reply: Option<Vec<&'a str>>,
            planes: Vec<[u32; 4]>,
        }
        let mut steps: Vec<Step> = Vec::new();
        for line in text.lines() {
            let t: Vec<&str> = line.split(' ').collect();
            match t[0] {
                "check" => steps.push(Step {
                    input: t,
                    rays: Vec::new(),
                    reply: None,
                    planes: Vec::new(),
                }),
                "check_cast" => {
                    let step = steps.last_mut().unwrap();
                    let o = vec3(&t[2..5]);
                    let d = vec3(&t[6..9]);
                    step.rays
                        .push([o[0], o[1], o[2], d[0], d[1], d[2], hex(t[10])]);
                }
                "check_reply" => steps.last_mut().unwrap().reply = Some(t),
                "check_plane" => {
                    let step = steps.last_mut().unwrap();
                    step.planes
                        .push([hex(t[1]), hex(t[2]), hex(t[3]), hex(t[4])]);
                }
                _ => {}
            }
        }
        assert_eq!(steps.len(), 17);
        let mut camera = CameraConstraint::default();
        let mut casts = 0;
        let mut sent = 0;
        for Step {
            input,
            rays,
            reply,
            planes,
        } in steps
        {
            let name = input[1];
            let f = |t: &[&str]| vec3(t).map(f32::from_bits);
            let mouse_look = input[3] == "1";
            let seated = input[5] != "0";
            let position = f(&input[7..10]);
            let at = f(&input[11..14]);
            let mut got_rays = Vec::new();
            let mut got_planes = Vec::new();
            match camera.check(true, mouse_look, seated, position, at) {
                CameraCheck::Idle => {}
                CameraCheck::Plane(plane) => got_planes.push(plane.map(f32::to_bits)),
                CameraCheck::Cast(ray) => {
                    let o = ray.origin.map(f32::to_bits);
                    let d = ray.direction.map(f32::to_bits);
                    got_rays.push([o[0], o[1], o[2], d[0], d[1], d[2], ray.length.to_bits()]);
                }
            }
            if let Some(t) = reply {
                let id: u32 = t[4].parse().unwrap();
                let answer = ferroan_physics::CameraReply {
                    hit: t[2] == "1",
                    position_bits: vec3(&t[6..9]),
                    id,
                    depth_bits: 3.0f32.to_bits(),
                    normal_bits: vec3(&t[10..13]),
                };
                if let Some(plane) = camera.callback(answer, 7, id == 42) {
                    got_planes.push(plane.map(f32::to_bits));
                }
            }
            casts += rays.len();
            sent += planes.len();
            assert_eq!(got_rays, rays, "{name} ray");
            assert_eq!(got_planes.len(), planes.len(), "{name} planes");
            for (got, want) in got_planes.iter().zip(&planes) {
                let close = got
                    .iter()
                    .zip(want)
                    .all(|(&g, &w)| ulps(g, w) <= plane_ulps);
                assert!(close, "{name} planes: {got:?} against {want:?}");
            }
        }
        assert!(casts >= 8 && sent >= 8, "{casts} casts, {sent} planes");
    }
}
