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
//   Source/OpenSim.Region.ClientStack.LindenUDP/LLClientView.cs
//     (ProcessEntityUpdates' terse packets, HandleQueueEmpty, HandleHasUpdates,
//      SendKillObject, SendCoarseLocationUpdate's header, SendAnimations,
//      SendAlertMessage)
//   Source/OpenSim.Region.ClientStack.LindenUDP/LLUDPClient.cs
//     (DequeueOutgoing's empty categories, BeginFireQueueEmpty,
//      GetCatBytesCanSend)
//   KanikaBreed/OpenSim-Tranquillity @ c401bceecd1684832ae8ba86a31b5ee01a4ded7b
// CameraConstraint follows LLClientView.cs 6965–6974 at 41f18f983bb2bfc82e033fed410d361ba57d5aa4.
// Ferroan changes: Copyright (c) 2026 Ferroan contributors,
// SPDX-License-Identifier: MIT

//! One viewer's entity updates, as the circuit sees them. The region fills
//! the feed. When Task asks for more, the circuit takes full prim updates and
//! avatar terse blocks, charging their separate estimated list and block sizes.
//! A negotiated material override follows those packets, unencoded, and is not
//! charged against that estimate.
//!
//! C# asks when the task outbox holds fewer than five packets and the feed
//! has updates, at most every 20 ms, with a budget of what the task bucket
//! drips in 30 ms. The packets are reliable and zero-coded on the task
//! category ("zero code is not as spec").
//!
//! Other avatars' full updates, appearances, animations and kills do not
//! wait for that: C# writes them straight onto the task outbox
//! (`SendEntityFullUpdateImmediate`, `SendAppearance`, `SendAnimations`,
//! `SendKillObject`).
//! The minimap dots (`SendCoarseLocationUpdate`) go the same way, unreliable.
//! The circuit queues them, in order, on every pass.

use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use ferroan_protocol::msgs::improved_terse_object_update::{ObjectData, RegionData};
use ferroan_protocol::msgs::{
    AgentAlertMessage, AlertMessage, AvatarAnimation, AvatarAppearance, AvatarSitResponse,
    CameraConstraint, CoarseLocationUpdate, EconomyData, ImprovedInstantMessage,
    ImprovedTerseObjectUpdate, KillObject, MoneyBalanceReply, ObjectUpdate, ParcelAccessListReply,
    ParcelDwellReply, PayPriceReply, SoundTrigger, avatar_animation, kill_object,
};
use ferroan_protocol::str_field;
use glam::Vec3;
use tokio::sync::Notify;

/// The avatar `ObjectData.Data` length (`CreateAvatartImprovedTerseBlock`).
pub const AVATAR_TERSE_LEN: usize = 60;

/// `LLUDPClient.MIN_CALLBACK_MS`.
pub(crate) const QUEUE_EMPTY_INTERVAL: Duration = Duration::from_millis(20);
/// `HandleQueueEmpty` asks for what the task bucket sends in this time.
pub(crate) const QUEUE_EMPTY_MS: i32 = 30;
/// `DequeueOutgoing` reports a category empty below this many packets.
pub(crate) const QUEUE_EMPTY_BELOW: usize = 5;

/// `LLUDPServer.MAXPAYLOAD`.
const MAX_PAYLOAD: usize = 1200;
/// Header, region data and the block count in front of the first block.
const FIRST_BLOCK_AT: usize = 18;
/// Size byte, block and the empty texture entry.
const AVATAR_BLOCK_BYTES: usize = 1 + AVATAR_TERSE_LEN + 2;

/// `SendKillObject` puts at most this many ids in one packet.
const KILLS_PER_PACKET: usize = 200;

/// One packet C# writes straight onto the task outbox.
#[derive(Clone, Debug, PartialEq)]
pub enum AvatarPacket {
    /// `SendEntityFullUpdateImmediate`: reliable and zero-coded.
    Full(ObjectUpdate),
    /// `SendAppearance`: reliable and zero-coded.
    Appearance(AvatarAppearance),
    /// `SendKillObject`: reliable, not zero-coded.
    Kill(KillObject),
    /// `SendAnimations`: reliable, not zero-coded.
    Animation(AvatarAnimation),
    /// `SendCameraConstraint`: reliable, zero-coded task packet.
    CameraConstraint(CameraConstraint),
    /// `SendCoarseLocationUpdate`: unreliable, not zero-coded.
    Coarse(CoarseLocationUpdate),
    /// `SendAlertMessage`: reliable, not zero-coded. `AlertInfo` is empty and
    /// `AgentInfo` is omitted, matching the template Pin8 encodes.
    Alert(AlertMessage),
    /// `SendAgentAlertMessage`: reliable, not zero-coded, queued on the task
    /// category (`LLClientView.cs` 3232–3243). The message carries the
    /// receiving viewer's own agent id.
    AgentAlert(AgentAlertMessage),
    /// `SendSimStats`: `SendUDPPacket` on the task category, unreliable and
    /// not zero-coded (`LLClientView.cs` 6126–6170).
    SimStats(Box<ferroan_protocol::msgs::SimStats>),
    /// `SendInventoryItemCreateUpdate` (Q213): one copied item's reply, the
    /// packet class reliable and zero-coded. C# writes it on the `Asset`
    /// throttle category; Ferroan's circuit carries it with the other avatar
    /// packets on the task outbox (docs/found/Q213.md).
    CreateUpdate(Box<ferroan_protocol::msgs::UpdateCreateInventoryItem>),
    /// `SendBulkUpdateInventory`'s folder packet (Q683): one packet of the
    /// walk `LLClientView.SendBulkUpdateInventoryFolder` runs over a folder
    /// `load iar` placed. C# writes it on the `Asset` throttle category;
    /// Ferroan's circuit carries it with the other avatar packets on the
    /// task outbox, the Q213 deviation (docs/found/Q683.md).
    BulkUpdate(Box<ferroan_protocol::msgs::BulkUpdateInventory>),
    /// `SendEconomyData` (Q614): the money module's answer to an
    /// `EconomyDataRequest`. `LLClientView.SendEconomyData` sets the reliable
    /// flag; the packet class is zero-coded (3062–3088).
    EconomyData(EconomyData),
    /// `SendMoneyBalance` (Q614): the money module's balance reply, zero-coded
    /// and reliable (`LLClientView.cs` 2320–2338).
    MoneyBalanceReply(MoneyBalanceReply),
    /// `SendInstantMessage` (Q625): the rewritten offer a recipient in the
    /// region is sent once the copy is in their inventory
    /// (`InventoryTransferModule.cs` 250-257). C# builds this packet by hand
    /// from a fixed header that carries `MSG_RELIABLE` and leaves the zero
    /// coding off, so the message is reliable and **not** zero-coded even
    /// though the template marks it zerocoded (`LLClientView.cs` 1160-1165, and
    /// the captured server datagram in `fixtures/trailing/`).
    InstantMessage(Box<ferroan_protocol::msgs::ImprovedInstantMessage>),
    /// `SendPayPrice` (Q615): the money module's pay price reply. The packet
    /// class defaults the reliable flag on and the template leaves it
    /// unencoded, so the circuit writes it reliable and not zero-coded
    /// (`LLClientView.cs` 2339–2371).
    PayPriceReply(PayPriceReply),
    /// `SendRegionInfoToEstateMenu` (Q616a): the region's live estate and
    /// region-settings state for this client. C# writes it with `OutPacket` on
    /// the `Task` category (`LLClientView.cs` 6676), so it is reliable and, as
    /// the template marks 142, zero-coded. The frame builds the packet and
    /// leaves `AgentData.SessionID` nil; this side stamps the circuit's own
    /// session, which is what `SessionId` is.
    RegionInfo(Box<ferroan_protocol::msgs::RegionInfo>),
    /// `SendEstateCovenantInformation` (Q724): the `EstateCovenantReply` (204)
    /// the (203) request answers, already built by the frame from the live
    /// model. C# writes it with `OutPacket` on the `Task` category
    /// (`LLClientView.cs` 6688), so it is reliable and, as the template marks
    /// 204 `Unencoded` and the packet class leaves `Zerocoded` off, plain.
    /// Unlike `RegionInfo` it carries no `AgentData`, so there is no session
    /// for the circuit to stamp.
    EstateCovenantReply(Box<ferroan_protocol::msgs::EstateCovenantReply>),
    /// `SendEstateList` (Q617): one chunk of the `setaccess` estate access
    /// list reply — the manager list the estate delta commits. C# writes it
    /// with `OutPacket` on the `Task` category (`LLClientView.cs`
    /// 6562–6563), so it is reliable and, as the template marks 260,
    /// zero-coded. The frame builds the packet and leaves `AgentData.SessionID`
    /// nil; this side stamps the circuit's own session, which is what
    /// `SessionId` is.
    EstateAccessList(Box<ferroan_protocol::msgs::EstateOwnerMessage>),
    /// `SendRegionHandshake` (Q621): the region handshake the estate terrain
    /// write resends to every open client, built by the region's installed
    /// builder for this viewer and carrying that viewer's post-write terrain.
    /// C# writes it with `SendUDPPacket` on the `Unknown` category
    /// (`LLClientView.cs` 1049), a category this circuit does not model, so
    /// the task outbox carries it as it carries `CreateUpdate` above
    /// (docs/found/Q213.md, docs/found/Q683.md). The packet class is reliable
    /// and the template marks it zero-coded, so `encode_payload` gives the
    /// same bytes the login send writes. Unlike `RegionInfo` it carries no
    /// `AgentData`, so there is no session for the circuit to stamp.
    RegionHandshake(Box<ferroan_protocol::msgs::RegionHandshake>),
    /// `SendHealth` (Q572): the health the heal tick, `setHealthWithUpdate` and
    /// the damage door hand the presence's own viewer. Reliable, and zero-coded
    /// as the template declares it (`LLClientView.cs` 3439–3445).
    Health(f32),
    /// `SendSitResponse` (Q198a): the sit response the frame builds for a viewer
    /// that asked to sit. `LLClientView.SendSitResponse` (3498–3512) writes it on
    /// the task throttle; the packet class is zero-coded and trusted.
    SitResponse(AvatarSitResponse),
    /// `SendBlueBoxMessage` (Q711): the money module's buy refusal. The pin
    /// hand-builds the packet with a header that sets the reliable flag only —
    /// "not doing spec zeroencode on this" (`LLClientView.cs` 1160–1165) — so
    /// the circuit overrides the template's zerocoding to plain.
    BlueBox(ImprovedInstantMessage),
    /// `SendInventoryUpdate`'s `InventoryDescendents` packet (Q711): the buy
    /// worker's folder read-back, addressed to the buyer. Reliable and
    /// zero-coded as the template declares it (`LLClientView.cs` 2432–2495).
    Descendents(Box<ferroan_protocol::msgs::InventoryDescendents>),
    /// `SendParcelOverlay` (Q647): one 1024-cell chunk of the region's parcel
    /// map for this recipient, `LandManagementModule.SendParcelOverlay`
    /// (1429+). C# writes it on the task category as a reliable, zero-coded
    /// `ParcelOverlay`; the circuit encodes the chunk the way the arrival
    /// path stages its copies.
    ParcelOverlay { sequence_id: i32, data: Vec<u8> },
    /// `SendParcelDwellReply` (Q654): the frame's dwell answer to this
    /// viewer's `ParcelDwellRequest`, built with the recipient's own agent
    /// id. C# writes it on the land category as a reliable, not zero-coded
    /// `ParcelDwellReply` (`LLClientView.cs` 4437-4450, template 219
    /// `Trusted Unencoded`); the circuit encodes it from the land bucket.
    ParcelDwellReply(ParcelDwellReply),
    /// `SendParcelInfo` (Q701b): the `ParcelInfoReply` the frame's
    /// `ParcelInfoRequest` handler answers with, already built. C# writes it
    /// on the land category as a reliable, zero-coded packet; the circuit
    /// carries it on the task outbox the way `ParcelOverlay` does.
    ParcelInfoReply(Box<ferroan_protocol::msgs::ParcelInfoReply>),
    /// `SendForceClientSelectObjects` (Q705): one chunk of the local ids a
    /// parcel selection forces onto this viewer, `LLClientView.cs`
    /// 6920-6962. C# writes it on the task category, reliable: the pin sets
    /// only `ResetList`, `Data` and `Header.Zerocoded` (6959) and never clears
    /// the reliable bit the constructed header carries. The circuit zero-codes
    /// it and `build_raw` clears the flag when coding does not help, as
    /// `SendPacketData` does (`LLUDPServer.cs` 774-783).
    ForceObjectSelect {
        reset_list: bool,
        local_ids: Vec<u32>,
    },
    /// `SendTriggeredSound` (`LLClientView.cs` 3327–3339): `OutPacket` on the
    /// task category. The generated `SoundTriggerPacket` sets
    /// `Header.Reliable` and leaves `Zerocoded` clear, so this is reliable and
    /// not zero-coded, as the template's `High 29 NotTrusted Unencoded` says.
    TriggeredSound(ferroan_protocol::msgs::SoundTrigger),
    /// `SendLandAccessListData` (Q651): one `ParcelAccessListReply` of the
    /// access or the ban bucket, built by the frame for the requesting viewer.
    /// C# writes it reliable on the task category (`OutPacket`,
    /// `LLClientView.cs` 6917) and zero-codes it (`Header.Zerocoded`, 6916;
    /// the packet class defaults the reliable flag), as the template marks 216.
    AccessListReply(ParcelAccessListReply),
    /// `SendAttachedSoundGainChange` (`LLClientView.cs` 3341–3348): `OutPacket`
    /// on the task category, like the trigger above. The generated packet class
    /// sets `Header.Reliable` and leaves `Zerocoded` clear, and the template
    /// marks packet 14 `Medium 14 Trusted Unencoded`, so this is reliable and
    /// not zero-coded.
    AttachedSoundGainChange(ferroan_protocol::msgs::AttachedSoundGainChange),
    /// `ClientSendDetailedEstateData` (Q715): one packet of the estate
    /// floater's reply to this client — the `estateupdateinfo` packet or one
    /// `setaccess` list, built by the scene's `estate_floater`. C# writes both
    /// through `LLClientView.OutPacket` on the `Task` category
    /// (`LLClientView.cs` 6563 and 6724), so this is reliable and zero-coded
    /// as the template marks 260. The `setaccess` packets carry the viewer's
    /// agent id and leave `SessionID` for this side to stamp (6518-6519); the
    /// `estateupdateinfo` packet carries neither id (6698-6701) and must not
    /// be stamped, so `take_avatar_packets` tells the two apart on the
    /// method name.
    EstateOwnerMessage(Box<ferroan_protocol::msgs::EstateOwnerMessage>),
    /// `SendParcelMediaUpdate` (Q661, `LLClientView.cs` 13081-13097): this
    /// viewer's `ParcelMediaUpdate` (420), built by the scene's
    /// `parcel_media` for every root viewer stamped on the parcel whose media
    /// changed. C# writes it through `LLClientView.OutPacket` on the `Task`
    /// category (13096) and the template marks 420 `Unencoded`
    /// (`message_template.msg` 8991), so this is reliable and not zero-coded;
    /// the pin's own packet class sets `Header.Reliable` and leaves
    /// `Zerocoded` clear, as the recording in `fixtures/parcel-media` shows.
    ParcelMediaUpdate(Box<ferroan_protocol::msgs::ParcelMediaUpdate>),
    /// `SendParcelMediaCommand` (Q661, `LLClientView.cs` 13071-13079): this
    /// viewer's `ParcelMediaCommandMessage` (419), the flags, the command and
    /// the time. The same `Task` category (13078) and the same `Unencoded`
    /// marking (8978), so reliable and not zero-coded like the update above.
    ParcelMediaCommandMessage(Box<ferroan_protocol::msgs::ParcelMediaCommandMessage>),
}

/// `LLClientView.SendAttachedSoundGainChange` (`LLClientView.cs`
/// 3341–3348): the part's UUID and the clamped gain into `DataBlock`, in the
/// order the template carries them. The method touches no header field, so the
/// generated packet's own defaults are the wire's.
pub fn attached_sound_gain_change(
    change: &ferroan_scene::avatars::AttachedSoundGainChange,
) -> ferroan_protocol::msgs::AttachedSoundGainChange {
    let mut packet = ferroan_protocol::msgs::AttachedSoundGainChange::default();
    packet.data_block.object_id = change.object_id;
    packet.data_block.gain = change.gain;
    packet
}

/// `LLClientView.SendTriggeredSound` (`LLClientView.cs` 3327–3339): the seven
/// fields into `SoundData`, in the order the template carries them. `SendTriggeredSound`
/// is `OutPacket` on the task category, and the generated packet class sets
/// `Header.Reliable` while leaving `Zerocoded` clear.
pub fn triggered_sound(sound: &ferroan_scene::avatars::TriggeredSound) -> SoundTrigger {
    let mut packet = SoundTrigger::default();
    packet.sound_data.sound_id = sound.sound_id;
    packet.sound_data.owner_id = sound.owner_id;
    packet.sound_data.object_id = sound.object_id;
    packet.sound_data.parent_id = sound.parent_id;
    packet.sound_data.handle = sound.handle;
    packet.sound_data.position = Vec3::from(sound.position);
    packet.sound_data.gain = sound.gain;
    packet
}

/// `SendAlertMessage` (`LLClientView.cs` 3186–3192). The body is
/// `Util.StringToBytes256(message)` — `Utils.StringToBytes` with a 255 length
/// (`Util.cs` 2880–2883), the same rule and the same probed boundary inputs
/// [`agent_alert`] carries: the text stops at its first NUL, the content is
/// cut at 254 bytes on a character boundary, the terminator NUL is appended
/// only when content was produced, and empty content is an empty field. An
/// empty `AlertInfo` is a count of zero, and nothing follows it.
///
/// Q691 (P5.75b) routes caller-controlled text here — a remote-admin
/// broadcast's message is as long as the request body allows — so the field
/// is the pinned 255-byte one and not the whole text with a terminator
/// appended: before this row the builder was `str_field`, which the short
/// constants every earlier caller sends cannot tell from the pinned rule, and
/// a long or NUL-carrying message would have written a field the pin never
/// writes. docs/found/Q691.md records the change.
pub fn alert_message(text: &str) -> AlertMessage {
    let mut message = AlertMessage::default();
    message.alert_data.message = crate::arrival::string_to_bytes(text, 255);
    message
}

/// `SendAgentAlertMessage` (`LLClientView.cs` 3232–3243): the "/" that puts
/// the message in the viewer's top-right box, unless it is modal or already
/// carries one of the special formats the aware modules send. The agent id is
/// the receiving viewer's own. `StringToBytes256` hands the text to
/// `Utils.StringToBytes` with a 255 length (`Util.cs` 2851–2868), and the
/// pin's own assembly (UtopiaSkye.OpenMetaverse.Types 1.2.9, the version the
/// pin's `Directory.Build.props` references) was probed with the boundary
/// inputs: the text stops at its first NUL, the content is cut at 254 bytes
/// on a character boundary, the terminator NUL is appended only when content
/// was produced, and empty content is an empty field — so the whole field is
/// at most 255 bytes, and a message of 255 or more characters loses its tail.
pub fn agent_alert(agent: uuid::Uuid, message: &str, modal: bool) -> AgentAlertMessage {
    let special = message.starts_with("ALERT: ")
        || message.starts_with("NOTIFY: ")
        || message == "Home position set."
        || message == "You died and have been teleported to your home location";
    let text = if !modal && !special {
        format!("/{message}")
    } else {
        message.to_owned()
    };
    let mut alert = AgentAlertMessage::default();
    alert.agent_data.agent_id = agent;
    alert.alert_data.modal = modal;
    // The stop the probe read off the pin: the first NUL, else the content
    // bound; `floor_char_boundary` then never cuts a character, and empty
    // content is the empty field the pin emits, not a lone terminator.
    let end = text.floor_char_boundary(text.find('\0').unwrap_or(text.len()).min(254));
    alert.alert_data.message = if end == 0 {
        Vec::new()
    } else {
        str_field(&text[..end])
    };
    alert
}

/// `SendAgentAlertMessage(text, false)` (Q73) — the same rule under the
/// name the rez path landed with (`LLClientView.cs` 3232–3244). It
/// delegates to [`agent_alert`] with `modal` false, so the slash rule, the
/// receiving viewer's agent id and the 255-byte field are written once and
/// the two rows cannot drift apart.
pub fn agent_alert_message(agent: uuid::Uuid, text: &str) -> AgentAlertMessage {
    agent_alert(agent, text, false)
}

/// `SendBlueBoxMessage` (Q711): the money module's buy refusal as an
/// `ImprovedInstantMessage`, addressed to the refusing client's viewer.
/// `SendInstantMessage` (`LLClientView.cs` 1167–1256) hand-builds the packet
/// from the `GridInstantMessage` the module constructs (`SampleMoneyModule.cs`
/// 805, 811 through `SendBlueBoxMessage` 3409): the from and session ids zero,
/// the recipient, dialog 1, the im session the zero from xors to the
/// recipient, the wall timestamp the constructor stamps
/// (`GridInstantMessage.cs` 105–112), and the message NUL-terminated —
/// `osUTF8Getbytes` appends the terminator and counts it (`Util.cs`
/// 3063–3067), the shape [`string_to_bytes`] keeps at the same 1024 limit.
/// The empty name and bucket, the zero region, position and estate the
/// constructors leave are the defaults.
pub fn blue_box_message(to: uuid::Uuid, text: &str) -> ImprovedInstantMessage {
    let mut message = ImprovedInstantMessage::default();
    message.message_block.to_agent_id = to;
    message.message_block.dialog = 1;
    message.message_block.id = to;
    message.message_block.timestamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs() as u32;
    message.message_block.message = crate::arrival::string_to_bytes(text, 1024);
    message
}

impl AvatarPacket {
    pub fn camera_constraint(plane: [f32; 4]) -> Self {
        let mut packet = CameraConstraint::default();
        packet.camera_collide_plane.plane = plane.into();
        Self::CameraConstraint(packet)
    }
}

/// `SendAnimations` (`LLClientView.cs` 4666–4732) of `source`'s set to
/// `viewer`. Its own viewer gets the animations that name an object first,
/// then the rest, and the objects of the first group: an animation whose
/// object is the agent or nil names none. Every other viewer gets the
/// animations in set order and no objects. `PhysicalAvatarEventList` is
/// empty. The set holds at most 255 animations (`region.agent-animations`),
/// so the one-byte count C# writes always matches the blocks.
pub fn avatar_animation(
    viewer: uuid::Uuid,
    source: uuid::Uuid,
    set: &[crate::Anim],
) -> AvatarAnimation {
    let block = |anim: &crate::Anim| avatar_animation::AnimationList {
        anim_id: anim.animation,
        anim_sequence_id: anim.sequence,
    };
    let mut message = AvatarAnimation {
        sender: avatar_animation::Sender { id: source },
        omitted_trailing_blocks: 0,
        ..Default::default()
    };
    if source == viewer {
        let names_object =
            |anim: &&crate::Anim| !(anim.object_id == source || anim.object_id.is_nil());
        let (with, without): (Vec<&crate::Anim>, Vec<&crate::Anim>) =
            set.iter().partition(names_object);
        message.animation_list = with
            .iter()
            .chain(&without)
            .map(|anim| block(anim))
            .collect();
        message.animation_source_list = with
            .iter()
            .map(|anim| avatar_animation::AnimationSourceList {
                object_id: anim.object_id,
            })
            .collect();
    } else {
        message.animation_list = set.iter().map(block).collect();
    }
    message
}

/// `SendKillObject`: the ids in order, 200 to a packet.
pub fn kill_packets(ids: &[u32]) -> Vec<KillObject> {
    ids.chunks(KILLS_PER_PACKET)
        .map(|chunk| KillObject {
            object_data: chunk
                .iter()
                .map(|id| kill_object::ObjectData { id: *id })
                .collect(),
            omitted_trailing_blocks: 0,
        })
        .collect()
}

/// `SendCoarseLocationUpdate`'s body: one location per listed avatar (X, Y,
/// Z/4), the viewer's own index and `Prey`, then the agents. Both counts are
/// written, empty or not.
pub fn coarse_update(
    locations: &[[u8; 3]],
    you: i16,
    prey: i16,
    agents: &[uuid::Uuid],
) -> CoarseLocationUpdate {
    use ferroan_protocol::msgs::coarse_location_update::{AgentData, Index, Location};
    CoarseLocationUpdate {
        location: locations
            .iter()
            .map(|[x, y, z]| Location {
                x: *x,
                y: *y,
                z: *z,
            })
            .collect(),
        index: Index { you, prey },
        agent_data: agents
            .iter()
            .map(|agent| AgentData { agent_id: *agent })
            .collect(),
        omitted_trailing_blocks: 0,
    }
}

/// Object-property payloads from one `ProcessEntityPropertyRequests` pass.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PropertySend {
    /// Zero-coded `ObjectProperties` payloads, message id included.
    pub objects: Vec<Vec<u8>>,
    /// Raw `ObjectPropertiesFamily` payloads. The circuit zero-codes them.
    pub families: Vec<Vec<u8>>,
}

/// The region's side of one viewer's entity updates.
pub trait EntityUpdates: Send + Sync {
    /// `HandleHasUpdates` for the task category.
    fn has_updates(&self) -> bool;
    /// `ProcessEntityUpdates(max_bytes)` for stored full and avatar terse updates.
    fn take_updates(&self, batch: &mut crate::TaskBatch);
    /// At most `max` waiting avatar packets, the oldest first, in the order
    /// the region sent them. The rest wait for a later pass.
    fn take_avatar_packets(&self, max: usize) -> Vec<AvatarPacket>;
    /// `SendInitialData` asked for another terrain and overlay pass.
    /// A feed that never reaches that gate leaves this false.
    fn take_land_pass(&self) -> bool {
        false
    }
    /// The wind `LayerData` the frame produced for this viewer since the last
    /// take. `SendWindData` writes the cached packet on every wind update; the
    /// packet is reliable and zero-coded. A feed that never reaches the wind
    /// gate leaves this `None`.
    fn take_wind(&self) -> Option<ferroan_scene::wind::WindPacket> {
        None
    }
    /// At most `max` of the terrain `LayerData` patches the frame's terrain
    /// check produced for this viewer since the last take, oldest first. The
    /// pin's legacy `SendToClients` (`TerrainModule.cs` 1126-1165) sends one
    /// patch per tainted patch to every client at once; a feed that never
    /// reaches the terrain gate leaves this empty. The circuit asks for the
    /// room the land bucket's reliable window leaves and the rest wait in the
    /// feed, bounded by `region.terrain-patches`, as
    /// [`Self::take_avatar_packets`] does for the avatar queue.
    fn take_terrain_patches(&self, _max: usize) -> Vec<ferroan_scene::TerrainLayer> {
        Vec::new()
    }
    /// `ProcessEntityPropertyRequests` with a fresh task budget.
    fn take_properties(&self, _budget: i32) -> PropertySend {
        PropertySend::default()
    }

    /// `Scene.TimeDilation`. A feed that is not a Jolt scene stays at 1,
    /// which is also the window's initial value.
    fn time_dilation(&self) -> f32 {
        1.0
    }
}

/// The feed and the wake an offer notifies.
#[derive(Clone)]
pub struct EntityFeed {
    pub updates: Arc<dyn EntityUpdates>,
    pub wake: Arc<Notify>,
}

impl std::fmt::Debug for EntityFeed {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str("EntityFeed")
    }
}

/// The terse packets for `blocks`, in order. A block that would end at or
/// past `MAXPAYLOAD` starts the next packet. C# keeps the last such block in
/// the packet without counting it, so the viewer never reads it (TB85); here
/// it starts a packet like the others (D69).
pub(crate) fn terse_packets<T: AsRef<[u8]>, U: AsRef<[u8]>>(
    region_handle: u64,
    blocks: &[(T, U)],
    time_dilation: f32,
) -> Vec<ImprovedTerseObjectUpdate> {
    let mut packets = Vec::new();
    let mut current: Vec<ObjectData> = Vec::new();
    let mut end = FIRST_BLOCK_AT;
    for (block, texture) in blocks {
        let bytes = block.as_ref();
        let texture = texture.as_ref();
        let block_bytes = if bytes.len() == AVATAR_TERSE_LEN {
            AVATAR_BLOCK_BYTES
        } else {
            1 + bytes.len() + 2 + texture.len()
        };
        end += block_bytes;
        if end >= MAX_PAYLOAD && !current.is_empty() {
            packets.push(packet(
                region_handle,
                std::mem::take(&mut current),
                time_dilation,
            ));
            end = FIRST_BLOCK_AT + block_bytes;
        }
        current.push(ObjectData {
            data: bytes.to_vec(),
            texture_entry: texture.to_vec(),
        });
    }
    if !current.is_empty() {
        packets.push(packet(region_handle, current, time_dilation));
    }
    packets
}

fn packet(
    region_handle: u64,
    object_data: Vec<ObjectData>,
    time_dilation: f32,
) -> ImprovedTerseObjectUpdate {
    ImprovedTerseObjectUpdate {
        region_data: RegionData {
            region_handle,
            time_dilation: ferroan_types::float_zero_one_to_u16(time_dilation),
        },
        object_data,
        omitted_trailing_blocks: 0,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn block(id: u32) -> ([u8; AVATAR_TERSE_LEN], Vec<u8>) {
        let mut out = [0u8; AVATAR_TERSE_LEN];
        out[0..4].copy_from_slice(&id.to_le_bytes());
        (out, Vec::new())
    }

    /// The list keeps its order, `You` and `Prey`, and an empty list still
    /// writes both counts.
    #[test]
    fn a_minimap_list_keeps_its_order_and_indexes() {
        let first = uuid::Uuid::from_u128(1);
        let second = uuid::Uuid::from_u128(2);
        let message = coarse_update(&[[128, 128, 6], [131, 40, 0]], 1, -1, &[first, second]);
        assert_eq!(message.location[1].x, 131);
        assert_eq!(message.location[1].y, 40);
        assert_eq!((message.index.you, message.index.prey), (1, -1));
        assert_eq!(message.agent_data[0].agent_id, first);
        assert_eq!(message.agent_data[1].agent_id, second);
        let empty = coarse_update(&[], -1, -1, &[]);
        let mut writer = ferroan_protocol::Writer::new();
        ferroan_protocol::Msg::encode_body(&empty, &mut writer);
        assert_eq!(writer.buf, [0, 0xff, 0xff, 0xff, 0xff, 0]);
    }

    fn anim(animation: u128, sequence: i32, object_id: uuid::Uuid) -> crate::Anim {
        crate::Anim {
            animation: uuid::Uuid::from_u128(animation),
            object_id,
            sequence,
        }
    }

    /// The three `AvatarAnimation` packets C# sent the walker in
    /// `fixtures/walk/walk.cap` (`STAND` 1, `WALK`, `STAND`), each built again
    /// from its own set and framed with the captured header, sequence and
    /// acks, are the captured datagram byte for byte. Each default names the
    /// agent (or nothing), so its own viewer gets no objects.
    #[test]
    fn the_csharp_walk_animation_packets_are_built_byte_for_byte() {
        use ferroan_protocol::{Msg, Writer, parse_packet, reencode_datagram};
        let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../fixtures/walk/walk.cap");
        let records = ferroan_capture::read_capture(&std::fs::read(path).unwrap()).unwrap();
        let mut built = 0;
        for record in records
            .iter()
            .filter(|record| record.kind == ferroan_capture::Kind::UdpOut)
        {
            let packet = parse_packet(&record.bytes).unwrap();
            if packet.id != AvatarAnimation::ID {
                continue;
            }
            // The capture re-encodes as it is before anything is built from it.
            assert_eq!(reencode_datagram(&record.bytes).unwrap(), record.bytes);
            let sent = packet.decode::<AvatarAnimation>().unwrap();
            assert!(sent.animation_source_list.is_empty());
            assert!(sent.physical_avatar_event_list.is_empty());
            let agent = sent.sender.id;
            let set: Vec<crate::Anim> = sent
                .animation_list
                .iter()
                .map(|block| crate::Anim {
                    animation: block.anim_id,
                    object_id: agent,
                    sequence: block.anim_sequence_id,
                })
                .collect();
            let message = avatar_animation(agent, agent, &set);
            let mut payload = Writer::new();
            AvatarAnimation::ID.encode(&mut payload.buf);
            message.encode_body(&mut payload);
            let mut datagram = Vec::new();
            ferroan_protocol::packet::build_raw(
                &payload.buf,
                AvatarAnimation::ZEROCODED,
                packet.sequence,
                true,
                packet.resent(),
                &packet.acks,
                &mut datagram,
            );
            assert_eq!(datagram, record.bytes);
            built += 1;
        }
        assert_eq!(built, 3);
    }

    /// `SendAnimations` to the agent's own viewer: the animations that name
    /// another object first, then the rest (the agent or nil), each group in
    /// set order, and the objects of the first group. Any other viewer gets
    /// the set in order and no objects.
    #[test]
    fn its_own_viewer_gets_the_object_animations_first_with_their_objects() {
        let agent = uuid::Uuid::from_u128(10);
        let viewer = uuid::Uuid::from_u128(11);
        let object = uuid::Uuid::from_u128(12);
        let other = uuid::Uuid::from_u128(13);
        let set = [
            anim(1, 5, agent),
            anim(2, 6, object),
            anim(3, 7, uuid::Uuid::nil()),
            anim(4, 8, other),
        ];
        let own = avatar_animation(agent, agent, &set);
        assert_eq!(own.sender.id, agent);
        let order: Vec<(u128, i32)> = own
            .animation_list
            .iter()
            .map(|block| (block.anim_id.as_u128(), block.anim_sequence_id))
            .collect();
        assert_eq!(order, [(2, 6), (4, 8), (1, 5), (3, 7)]);
        let objects: Vec<_> = own
            .animation_source_list
            .iter()
            .map(|block| block.object_id)
            .collect();
        assert_eq!(objects, [object, other]);
        assert!(own.physical_avatar_event_list.is_empty());

        let seen = avatar_animation(viewer, agent, &set);
        let order: Vec<(u128, i32)> = seen
            .animation_list
            .iter()
            .map(|block| (block.anim_id.as_u128(), block.anim_sequence_id))
            .collect();
        assert_eq!(order, [(1, 5), (2, 6), (3, 7), (4, 8)]);
        assert!(seen.animation_source_list.is_empty());
        // Every block count is written: one animation, then two empty lists.
        let mut writer = ferroan_protocol::Writer::new();
        ferroan_protocol::Msg::encode_body(
            &avatar_animation(viewer, agent, &set[..1]),
            &mut writer,
        );
        let mut expected = agent.as_bytes().to_vec();
        expected.push(1);
        expected.extend_from_slice(uuid::Uuid::from_u128(1).as_bytes());
        expected.extend_from_slice(&5i32.to_le_bytes());
        expected.extend_from_slice(&[0, 0]);
        assert_eq!(writer.buf, expected);
    }

    #[test]
    fn kills_go_two_hundred_to_a_packet_in_order() {
        let ids: Vec<u32> = (1..=401).collect();
        let packets = kill_packets(&ids);
        assert_eq!(
            packets
                .iter()
                .map(|packet| packet.object_data.len())
                .collect::<Vec<_>>(),
            [200, 200, 1]
        );
        assert_eq!(packets[2].object_data[0].id, 401);
        assert_eq!(kill_packets(&[7])[0].object_data[0].id, 7);
        assert!(kill_packets(&[]).is_empty());
    }

    #[test]
    fn eighteen_blocks_fit_one_packet_and_the_nineteenth_starts_another() {
        let blocks: Vec<_> = (0..40).map(block).collect();
        let packets = terse_packets(7, &blocks[..18], 1.0);
        assert_eq!(packets.len(), 1);
        assert_eq!(packets[0].object_data.len(), 18);
        let packets = terse_packets(7, &blocks[..19], 1.0);
        assert_eq!(
            packets
                .iter()
                .map(|packet| packet.object_data.len())
                .collect::<Vec<_>>(),
            [18, 1]
        );
        let packets = terse_packets(7, &blocks, 1.0);
        assert_eq!(
            packets
                .iter()
                .map(|packet| packet.object_data.len())
                .collect::<Vec<_>>(),
            [18, 18, 4]
        );
        // Order is kept across packets.
        let ids: Vec<u32> = packets
            .iter()
            .flat_map(|packet| &packet.object_data)
            .map(|object| u32::from_le_bytes(object.data[0..4].try_into().unwrap()))
            .collect();
        assert_eq!(ids, (0..40).collect::<Vec<_>>());
        assert!(terse_packets::<[u8; AVATAR_TERSE_LEN], Vec<u8>>(7, &[], 1.0).is_empty());
    }

    /// The last hop that puts a texture section on the wire (Q604): a prim
    /// block paired with a section emits that section in its own `ObjectData`,
    /// and the section's bytes are counted in the `MAX_PAYLOAD` split, so the
    /// boundary lands where the charged bytes put it. Nothing else in the
    /// crate reaches either half. Every other `terse_packets` call in this file
    /// is given `block(id)`, a 60-byte avatar block whose texture half is
    /// empty, which takes the `AVATAR_BLOCK_BYTES` arm and never reads
    /// `texture.len()`, and the region's end-to-end test stops at
    /// `TaskPackets.terse`, which is this function's input rather than its
    /// output. Reverting the copy to `Vec::new()`, or the charge to
    /// `1 + bytes.len() + 2`, leaves the whole suite green.
    ///
    /// The arithmetic: `MAX_PAYLOAD` is 1200 and `FIRST_BLOCK_AT` is 18, so a
    /// 44-byte block behind a 64-byte section is charged 1 + 44 + 2 + 64 = 111
    /// and the eleventh crosses the limit, leaving ten in the first packet. The
    /// flat 47 that dropping the section's bytes would charge reaches only 582
    /// by the twelfth and keeps all twelve in one packet, so the split below is
    /// what tells the two apart.
    #[test]
    fn a_textured_prim_block_carries_its_section_and_is_charged_for_it() {
        let section = vec![5u8; 64];
        let blocks: Vec<([u8; 44], Vec<u8>)> = (0..12u32)
            .map(|id| {
                let mut data = [9u8; 44];
                data[0..4].copy_from_slice(&id.to_le_bytes());
                (data, section.clone())
            })
            .collect();

        let packets = terse_packets(7, &blocks, 1.0);
        assert_eq!(
            packets
                .iter()
                .map(|packet| packet.object_data.len())
                .collect::<Vec<_>>(),
            [10, 2],
            "the section's bytes are charged, so the boundary moves"
        );
        // The ids keep their order across the boundary, and both packets carry
        // the section into the emitted `ObjectData`.
        let ids: Vec<u32> = packets
            .iter()
            .flat_map(|packet| &packet.object_data)
            .map(|object| u32::from_le_bytes(object.data[0..4].try_into().unwrap()))
            .collect();
        assert_eq!(ids, (0..12).collect::<Vec<_>>());
        assert_eq!(packets[0].object_data[0].texture_entry, section);
        assert_eq!(packets[0].object_data[9].texture_entry, section);
        assert_eq!(packets[1].object_data[0].texture_entry, section);
        assert_eq!(packets[1].object_data[1].texture_entry, section);
    }

    /// The pin's improved-terse block for the recorded textured prim, written
    /// the way the template writes it, is byte for byte the recording's
    /// (Q604): the `Data` variable writes the size byte and the 44-byte
    /// block, and the `TextureEntry` variable writes the section behind its
    /// `u16` count. The random asset id is the recording's token on both
    /// sides, so what is compared here is the encoder against the pin's
    /// `CreatePartImprovedTerseBlock`.
    #[test]
    fn the_recorded_improved_terse_texture_block_encodes_byte_for_byte() {
        let document: serde_json::Value = serde_json::from_str(include_str!(
            "../../../fixtures/dynamic-texture/record.json"
        ))
        .expect("the dynamic texture recording parses");
        let case = document["cases"]
            .as_array()
            .expect("the cases array")
            .iter()
            .find(|case| case["name"].as_str() == Some("vector_data_all_sides"))
            .expect("the recording carries the wire case");
        let wire = &case["wire"];
        let hex = |text: &str| -> Vec<u8> {
            assert!(
                text.len().is_multiple_of(2),
                "the recorded hex has a half byte"
            );
            (0..text.len() / 2)
                .map(|index| {
                    u8::from_str_radix(&text[index * 2..index * 2 + 2], 16).expect("a hex byte")
                })
                .collect()
        };
        let block = hex(wire["block_hex"].as_str().expect("the block hex"));
        let section = hex(wire["texture_section_hex"]
            .as_str()
            .expect("the section hex"));
        assert_eq!(block.len(), 44, "the block is the pin's 44 bytes");
        assert_eq!(wire["size_byte"].as_u64(), Some(44), "the size byte");
        // The section: the u16 total length, the u32 length, the entry.
        let totlen = u16::from_le_bytes(section[0..2].try_into().expect("totlen"));
        let len = u32::from_le_bytes(section[2..6].try_into().expect("len"));
        assert_eq!(totlen as usize, len as usize + 4, "the pin's totlen");
        assert_eq!(section.len(), 6 + len as usize, "the section's length");
        let payload = section[6..].to_vec();

        // The template's write of the same block: variable 1 behind its u8
        // count, variable 2 behind its u16 count.
        let mut expected = vec![44u8];
        expected.extend_from_slice(&block);
        expected.extend_from_slice(&section);

        let data = ObjectData {
            data: block,
            texture_entry: {
                let mut out = Vec::with_capacity(4 + payload.len());
                out.extend_from_slice(&(payload.len() as u32).to_le_bytes());
                out.extend_from_slice(&payload);
                out
            },
        };
        let mut writer = ferroan_protocol::Writer::new();
        data.encode(&mut writer);
        assert_eq!(writer.buf, expected);
    }

    /// Each stored ratio's region word is `FloatZeroOneToushort` of that ratio.
    #[test]
    fn packet_words_match_the_recorded_dilation() {
        let text = std::fs::read_to_string(fixture()).expect("wire");
        assert!(text.starts_with("format 1\n"));
        assert!(text.contains("method FloatZeroOneToushort\n"));
        let wire = crate::AvatarWire::standing(uuid::Uuid::from_u128(1), 1, "A", "B");
        let mut saw_ratio = false;
        let mut lines = text.lines();
        while let Some(line) = lines.next() {
            let Some(bits) = line.strip_prefix("dilation ") else {
                continue;
            };
            let word_line = lines.next().unwrap_or_else(|| panic!("wire after {bits}"));
            let word = word_line
                .strip_prefix("wire ")
                .unwrap_or_else(|| panic!("wire {word_line}"));
            let dilation = f32::from_bits(u32::from_str_radix(bits, 16).expect("dilation"));
            let encoded = ferroan_types::float_zero_one_to_u16(dilation);
            assert_eq!(format!("{encoded:04X}"), word, "{bits}");
            let packets = terse_packets(1, &[block(1)], dilation);
            assert_eq!(packets[0].region_data.time_dilation, encoded);
            let update = wire.object_update(1, [0.0; 3], [0.0; 3], dilation);
            assert_eq!(update.region_data.time_dilation, encoded);
            saw_ratio = true;
        }
        assert!(saw_ratio);
        for line in text.lines().filter_map(|line| line.strip_prefix("value ")) {
            let (bits, word) = line.split_once(" wire ").expect("clamp");
            let dilation = if bits == "nan" {
                f32::NAN
            } else {
                f32::from_bits(u32::from_str_radix(bits, 16).expect("clamp bits"))
            };
            let encoded = ferroan_types::float_zero_one_to_u16(dilation);
            assert_eq!(format!("{encoded:04X}"), word, "{bits}");
        }
    }

    fn fixture() -> std::path::PathBuf {
        std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../fixtures/jolt-file/note-dilation/wire.txt")
    }

    /// Pin8 writes an empty `AlertInfo` and nothing after it.
    #[test]
    fn a_denied_rez_alert_writes_an_empty_info_block() {
        let text = "You cannot create objects here.";
        let message = alert_message(text);
        assert_eq!(message.omitted_trailing_blocks, 0);
        assert!(message.alert_info.is_empty());
        let mut writer = ferroan_protocol::Writer::new();
        ferroan_protocol::Msg::encode_body(&message, &mut writer);
        let body = str_field(text);
        let mut expect = Vec::new();
        expect.push(body.len() as u8);
        expect.extend_from_slice(&body);
        expect.push(0);
        assert_eq!(writer.buf, expect);
    }

    /// The recorded byte rule: `fixtures/alert-bytes/str2bytes.txt`, written by
    /// `tools/alert-bytes-oracle` from the OpenMetaverse 1.2.9 assembly (1.2.0.0)
    /// the pin references. Each case is its input's UTF-8 hex and the exact
    /// bytes the assembly returned for it; `-` is the empty field.
    fn alert_bytes_recording() -> Vec<(String, String, Vec<u8>)> {
        let recording = include_str!("../../../fixtures/alert-bytes/str2bytes.txt");
        assert!(
            recording.starts_with("env openmetaverse=1.2.0.0\n"),
            "the recording is not the 1.2.9 assembly's"
        );
        recording
            .lines()
            .filter_map(|line| line.strip_prefix("case "))
            .map(|rest| {
                let (name, fields) = rest
                    .split_once(" in=")
                    .expect("case line without an input field");
                let (in_hex, out_hex) = fields
                    .split_once(" out=")
                    .unwrap_or_else(|| panic!("case {name} without an output field: {fields}"));
                let input = String::from_utf8(alert_bytes_hex(in_hex)).unwrap_or_else(|error| {
                    panic!("case {name}'s recorded input is not UTF-8: {error}")
                });
                let out = if out_hex == "-" {
                    Vec::new()
                } else {
                    alert_bytes_hex(out_hex)
                };
                (name.to_owned(), input, out)
            })
            .collect()
    }

    fn alert_bytes_hex(hex: &str) -> Vec<u8> {
        (0..hex.len())
            .step_by(2)
            .map(|i| {
                u8::from_str_radix(&hex[i..i + 2], 16)
                    .unwrap_or_else(|error| panic!("bad hex {hex}: {error}"))
            })
            .collect()
    }

    /// The recorded bytes for one case, with the case's recorded input checked
    /// against the text the caller feeds, so no case can answer for a
    /// different one.
    fn alert_bytes_case(name: &str, input: &str) -> Vec<u8> {
        let (_, recorded_input, out) = alert_bytes_recording()
            .into_iter()
            .find(|(case, _, _)| case == name)
            .unwrap_or_else(|| panic!("the recording carries no case {name}"));
        assert_eq!(
            recorded_input, input,
            "case {name}'s recorded input is not the test's"
        );
        out
    }

    /// P3.61 (Q181): `SendAgentAlertMessage` (LLClientView.cs 3232–3243) —
    /// the "/" that shows the message in the viewer's top-right box unless it
    /// is modal or already carries one of the special formats; the receiving
    /// viewer's own agent id; and the byte rule as the recording carries it
    /// (`fixtures/alert-bytes/str2bytes.txt`, written by
    /// `tools/alert-bytes-oracle` from the pin's OpenMetaverse 1.2.9
    /// assembly): the field's exact bytes for the row's own alert and for the
    /// two long forms whose content cuts at the bound.
    #[test]
    fn the_agent_alert_applies_the_slash_rule_the_agent_id_and_the_bound() {
        let agent = uuid::Uuid::from_u128(7);
        let text = "Object was too complex to be made physical: (4 of 3 convex hulls)";
        let alert = agent_alert(agent, text, false);
        assert_eq!(alert.agent_data.agent_id, agent);
        assert!(!alert.alert_data.modal);
        assert_eq!(
            alert.alert_data.message,
            alert_bytes_case("row-alert", &format!("/{text}"))
        );
        // The formats the aware modules send ride as they are.
        for special in [
            "ALERT: look",
            "NOTIFY: look",
            "Home position set.",
            "You died and have been teleported to your home location",
        ] {
            let alert = agent_alert(agent, special, false);
            assert_eq!(
                ferroan_protocol::field_str(&alert.alert_data.message),
                special
            );
        }
        // A modal message takes no slash.
        let alert = agent_alert(agent, text, true);
        assert!(alert.alert_data.modal);
        assert_eq!(ferroan_protocol::field_str(&alert.alert_data.message), text);
        // The bound at the two long forms the recording carries: "/" plus 300
        // two-byte characters keeps 126 of them — the 127th straddles byte 254
        // and is dropped whole — and "/" plus 300 ASCII characters keeps 253,
        // every byte of the run being a cut point.
        let long = format!("/{}", "é".repeat(300));
        let alert = agent_alert(agent, &long, true);
        assert_eq!(
            alert.alert_data.message,
            alert_bytes_case("slash-mb-long", &long)
        );
        let ascii = format!("/{}", "a".repeat(300));
        let alert = agent_alert(agent, &ascii, true);
        assert_eq!(
            alert.alert_data.message,
            alert_bytes_case("slash-a-long", &ascii)
        );
    }

    /// P3.61 (Q181): the byte rule at every edge the recording carries
    /// (`fixtures/alert-bytes/str2bytes.txt`, written by
    /// `tools/alert-bytes-oracle` from the pin's OpenMetaverse 1.2.9
    /// assembly): the first NUL stops the text, a character straddling the
    /// 254-byte content bound is dropped whole, and empty content is the
    /// empty field — not a lone terminator, against the wrapper's own doc
    /// comments, which claim both.
    #[test]
    fn the_agent_alert_byte_rule_holds_at_every_edge_of_the_recording() {
        let agent = uuid::Uuid::from_u128(7);
        // Empty content is an empty field; non-modal empty text still gains
        // its slash and is one byte plus the terminator.
        let alert = agent_alert(agent, "", true);
        assert_eq!(alert.alert_data.message, alert_bytes_case("empty", ""));
        let alert = agent_alert(agent, "", false);
        assert_eq!(alert.alert_data.message, alert_bytes_case("slash", "/"));
        // A NUL stops the text: what follows it never reaches the wire, in
        // either mode — the modal text as it is, the non-modal with its
        // slash in front.
        let alert = agent_alert(agent, "a\0b", true);
        assert_eq!(
            alert.alert_data.message,
            alert_bytes_case("embedded-nul-short", "a\0b")
        );
        let alert = agent_alert(agent, "a\0b", false);
        assert_eq!(
            alert.alert_data.message,
            alert_bytes_case("slash-embedded-nul-short", "/a\0b")
        );
        // A two-byte character straddling the bound is dropped whole: 127
        // a's and 63 of the 65 é's — 253 content bytes, a 254-byte field.
        let straddle = format!("{}{}", "a".repeat(127), "é".repeat(65));
        let alert = agent_alert(agent, &straddle, true);
        assert_eq!(
            alert.alert_data.message,
            alert_bytes_case("mb-straddle", &straddle)
        );
        // A four-byte character starting at byte 253 is dropped whole too:
        // the 253 a's and the terminator.
        let emoji = format!("{}😀", "a".repeat(253));
        let alert = agent_alert(agent, &emoji, true);
        assert_eq!(
            alert.alert_data.message,
            alert_bytes_case("emoji-straddle", &emoji)
        );
        // The special formats exactly as the pin spells them (LLClientView.cs
        // 3237): each near-miss gains the slash, each exact format does not.
        for near_miss in [
            "ALERT:x",
            "NOTIFY:x",
            "Home position set",
            "You died and have been teleported to your home location.",
        ] {
            let alert = agent_alert(agent, near_miss, false);
            assert_eq!(
                ferroan_protocol::field_str(&alert.alert_data.message),
                format!("/{near_miss}")
            );
        }
        for exact in [
            "ALERT: x",
            "NOTIFY: x",
            "Home position set.",
            "You died and have been teleported to your home location",
        ] {
            let alert = agent_alert(agent, exact, false);
            assert_eq!(
                ferroan_protocol::field_str(&alert.alert_data.message),
                exact
            );
        }
    }

    /// P3.61 (Q181): every case the recording carries — the ASCII saturation
    /// at and past the bound, the lone NUL, the exact-255 two-byte input,
    /// the leading two-byte character, the long NUL tail and every slash
    /// form — fed through the port's modal path, where the text goes to the
    /// byte rule as it is, must come back with the recorded bytes exactly.
    #[test]
    fn the_agent_alert_matches_the_recording_at_every_case_it_carries() {
        let agent = uuid::Uuid::from_u128(7);
        let recording = alert_bytes_recording();
        assert_eq!(recording.len(), 19, "the recording's case count");
        for (name, input, out) in &recording {
            let alert = agent_alert(agent, input, true);
            assert_eq!(&alert.alert_data.message, out, "case {name}");
        }
    }

    /// Q73: `SendAgentAlertMessage(text, false)` (`LLClientView.cs`
    /// 3232–3244) gains a leading slash unless the text already carries one of
    /// the special formats, and the text is `Util.StringToBytes256`: the 255
    /// cap includes the terminator.
    #[test]
    fn the_agent_alert_gains_a_slash_unless_the_text_already_carries_one() {
        let agent = uuid::Uuid::from_u128(7);
        let text = "Unable to rez: could not find asset 00000000-0000-0000-0000-000000000041 for item Inventory Name";
        let message = agent_alert_message(agent, text);
        assert_eq!(message.agent_data.agent_id, agent);
        assert!(!message.alert_data.modal);
        assert_eq!(
            message.alert_data.message,
            crate::arrival::string_to_bytes(&format!("/{text}"), 255)
        );
        for plain in [
            "ALERT: an alert",
            "NOTIFY: a notification",
            "Home position set.",
            "You died and have been teleported to your home location",
        ] {
            let message = agent_alert_message(agent, plain);
            assert_eq!(
                message.alert_data.message,
                crate::arrival::string_to_bytes(plain, 255),
                "{plain}"
            );
        }
        // The slash counts against the cap: 254 bytes of text plus the NUL.
        let long = "x".repeat(300);
        let message = agent_alert_message(agent, &long);
        assert_eq!(message.alert_data.message.len(), 255);
        assert!(message.alert_data.message.starts_with(b"/xxx"));
        assert_eq!(message.alert_data.message[254], 0);
    }

    /// Q691 (P5.75b): `SendAlertMessage`'s field is the same
    /// `Util.StringToBytes256` the agent alert's is
    /// (`LLClientView.cs` 3189, `Util.cs` 2880–2883), and the remote-admin
    /// methods put caller-controlled text through it: the field stops at the
    /// text's first NUL, is cut at 254 bytes on a character boundary, carries
    /// its terminator only with content, and is empty for empty content.
    #[test]
    fn the_alert_message_carries_the_pinned_255_byte_field() {
        // The short texts every caller sent before this row are unchanged:
        // the terminator and the content are all the pinned rule adds.
        assert_eq!(alert_message("abc").alert_data.message, b"abc\0");
        // The content stops at the first NUL, terminator included.
        assert_eq!(
            alert_message("abc\0def").alert_data.message,
            b"abc\0",
            "the text after the first NUL never reaches the wire"
        );
        // The whole field is at most 255 bytes: 254 of content and the
        // terminator, and a longer message loses its tail.
        let long = alert_message(&"x".repeat(300)).alert_data.message;
        assert_eq!(long.len(), 255);
        assert_eq!(long[254], 0, "the terminator closes the cut field");
        assert!(long.iter().take(254).all(|byte| *byte == b'x'));
        // The cut lands on a character boundary: a two-byte character that
        // would straddle byte 254 is dropped whole, and the field stays
        // valid UTF-8 up to its terminator. Byte 254 here is the second byte
        // of the é, so the content ends at 253 and the field is 254 bytes.
        let straddling = "x".repeat(253) + "é" + &"y".repeat(50);
        let multibyte = alert_message(&straddling).alert_data.message;
        assert_eq!(multibyte.len(), 254);
        assert!(multibyte.iter().take(253).all(|byte| *byte == b'x'));
        assert_eq!(multibyte[253], 0, "the straddling character is cut whole");
        let boundary = "x".repeat(254) + "é" + &"y".repeat(50);
        let kept = alert_message(&boundary).alert_data.message;
        assert_eq!(kept.len(), 255, "254 content bytes plus the terminator");
        assert_eq!(kept[254], 0);
        // Empty content is the empty field the pin emits, not a lone
        // terminator — the same boundary the agent alert's probe read.
        assert!(alert_message("").alert_data.message.is_empty());
        // The AlertInfo block stays empty and nothing follows it.
        let message = alert_message("one alert");
        assert!(message.alert_info.is_empty());
        assert_eq!(message.omitted_trailing_blocks, 0);
    }

    /// Q73: the alert the rez sends is the pinned capture's packet shape.
    /// `fixtures/oracle/packet/AgentAlertMessage.bin` (OpenMetaverse oracle,
    /// Pin10 template) fixes the message number and framing — `ff ff 00 87`,
    /// Low(135), reliable, unencoded — and the body layout the typed decode
    /// reads: the agent id, one modal octet, and a message field with a
    /// one-byte length. `LLClientView.cs` 3232–3244 at Pin10 assigns
    /// `AlertData.Modal = modal` and `AlertData.Message =
    /// Util.StringToBytes256(message)` (`Source/OpenSim.Framework/Util.cs`
    /// 2866–2883, `Utils.StringToBytes(str, 255)`). The capture's sample is
    /// modal with a three-byte message; every rez alert Ferroan sends is
    /// non-modal — every call site passes `false` — so the test also pins the
    /// one octet that differs.
    #[test]
    fn the_agent_alert_matches_the_captured_packet_shape() {
        use ferroan_protocol::{Msg, MsgId, PacketFlags, Writer, build_packet, parse_packet};
        let path = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../fixtures/oracle/packet/AgentAlertMessage.bin"
        );
        let bytes = std::fs::read(path).unwrap();
        let packet = parse_packet(&bytes).unwrap();
        // Category and reliability come from the capture's own header.
        assert_eq!(packet.id, <AgentAlertMessage as Msg>::ID);
        assert_eq!(packet.id, MsgId::Low(135));
        assert_eq!(packet.flags & PacketFlags::ZEROCODED, 0, "unencoded");
        assert_ne!(packet.flags & PacketFlags::RELIABLE, 0, "reliable");
        // The body layout the typed decode reads.
        let captured = AgentAlertMessage::decode(&packet.body).unwrap();
        assert_eq!(
            captured.agent_data.agent_id,
            uuid::Uuid::parse_str("00112233-4455-6677-8899-aabbccddeeff").unwrap()
        );
        assert!(captured.alert_data.modal, "the capture's sample is modal");
        assert_eq!(captured.alert_data.message, vec![0x11, 0x22, 0x33]);
        // The whole capture, rebuilt through the typed encoder and the same
        // framing rules, is the capture byte for byte.
        let mut rebuilt = Vec::new();
        build_packet(
            &captured,
            packet.sequence,
            packet.flags & PacketFlags::RELIABLE != 0,
            packet.flags & PacketFlags::RESENT != 0,
            &packet.acks,
            &mut rebuilt,
        );
        assert_eq!(rebuilt, bytes, "the capture re-encodes byte for byte");
        // The modal octet is the only byte that flips: with `modal` false the
        // encoding differs from the capture at exactly one position, sixteen
        // into the body — past the agent id and nothing else.
        let mut flipped = captured.clone();
        flipped.alert_data.modal = false;
        let mut body = Writer::new();
        flipped.encode_body(&mut body);
        let differs: Vec<usize> = body
            .buf
            .iter()
            .zip(&packet.body)
            .enumerate()
            .filter(|(_, (a, b))| a != b)
            .map(|(i, _)| i)
            .collect();
        assert_eq!(differs, vec![16], "the modal octet is the only difference");
        // What the rez sends: the same shape, non-modal, the agent named, and
        // the message the slash rule and the 255 cap produce.
        let agent = uuid::Uuid::from_u128(7);
        let text = "Unable to rez: could not find asset 00000000-0000-0000-0000-000000000052 for item Inv Box";
        let message = agent_alert_message(agent, text);
        assert!(!message.alert_data.modal);
        assert_eq!(message.agent_data.agent_id, agent);
        assert_eq!(
            message.alert_data.message,
            crate::arrival::string_to_bytes(&format!("/{text}"), 255)
        );
        assert!(message.alert_data.message.len() <= 255);
        // The whole packet the circuit frames: the agent id, the modal octet,
        // the one-byte length and the message; it decodes back to itself.
        let mut encoded = Writer::new();
        message.encode_body(&mut encoded);
        assert_eq!(
            encoded.buf.len(),
            18 + message.alert_data.message.len(),
            "sixteen agent bytes, the modal octet, the length byte"
        );
        assert_eq!(encoded.buf[16], 0, "non-modal");
        assert_eq!(&encoded.buf[18..], message.alert_data.message.as_slice());
        assert_eq!(AgentAlertMessage::decode(&encoded.buf).unwrap(), message);
    }
}
