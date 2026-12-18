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
//   Source/OpenSim.Region.ClientStack.LindenUDP/LLUDPServer.cs
//     (PacketReceived, HandleUseCircuitCode, SendAckImmediate, SendAcks,
//      CompletePing, SendPing, HandleUnacked, OutgoingPacketHandler,
//      SendPacketFinal, LogoutHandler, DeactivateClientDueToTimeout, AddClient)
//   Source/OpenSim.Region.ClientStack.LindenUDP/LLUDPClient.cs
//     (constructor, UpdateRoundTrip, TickLastPacketReceived,
//      throttle setup, SetThrottles, resend and category send gate)
//   Source/OpenSim.Region.ClientStack.LindenUDP/TokenBucket.cs
//   Source/OpenSim.Region.ClientStack.LindenUDP/ThrottleRates.cs
//   Source/OpenSim.Region.ClientStack.LindenUDP/LLClientView.cs
//     (SendLogoutPacket, Close, CloseWithoutChecks, Kick,
//      SendShutdownConnectionNotice, HandleCompleteAgentMovement,
//      HandleAgentPause, HandleAgentResume, SendChatMessage,
//      SendAgentAlertMessage, HandleTeleportLocationRequest,
//      SendTeleportStart, SendLocalTeleport, SendTeleportFailed, SendMapBlock,
//      SendAgentDataUpdate)
//   Addons/OpenSim.Addons.Groups/GroupsModule.cs
//     (Initialise, OnAgentDataUpdateRequest, SendAgentGroupDataUpdate,
//      SendDataUpdate)
//   Source/OpenSim.Region.ClientStack.LindenUDP/UnackedPacketCollection.cs
//     (Oldest, GetExpiredPackets)
//   Source/OpenSim.Region.Framework/Scenes/Scene.cs
//     (Close, CloseAgent, NewUserConnection)
//   Source/OpenSim.Region.Framework/Scenes/ScenePresence.cs
//     (MakeRootAgent, CompleteMovement)
//   Source/OpenSim.Region.CoreModules/ServiceConnectorsOut/Presence/PresenceDetector.cs
//     (OnMakeRootAgent, DoOnMakeRootAgent)
//   Source/OpenSim.Region.CoreModules/ServiceConnectorsOut/GridUser/ActivityDetector.cs
//     (OnMakeRootAgent, DoOnMakeRootAgent)
//   Source/OpenSim.Region.Framework/Scenes/Scene.LoginArrivals.cs
//   KanikaBreed/OpenSim-Tranquillity @ 40432e0f83d3802434f898a4e28687bd977d5cf5
// Throttle setup, SetThrottles, the resend and category send gate,
// TokenBucket.cs, ThrottleRates.cs and the scene bucket in LLUDPServer.cs
// were read at c401bceecd1684832ae8ba86a31b5ee01a4ded7b.
// Chat registration follows HandleUseCircuitCode in LLUDPServer.cs and
// Source/OpenSim.Region.CoreModules/Avatar/Chat/ChatModule.cs at the same Pin8 revision.
// Local teleport admission and Task ordering were checked against
// ScenePresence.CompleteMovement, EntityTransferModule.Teleport and
// LLClientView.SendLocalTeleport at that Pin8 revision.
// Socket-error behavior compared with OpenSimUDPBase.cs (no code copied).
// Ferroan changes: Copyright (c) 2026 Ferroan contributors,
// SPDX-License-Identifier: MIT

//! Initial UseCircuitCode ACKs bypass the ordinary sequence counter.
//! Established ACKs are queued. Reliable packets remain until acknowledgment or
//! inactivity, with the pinned server's ping-derived RTO and timer intervals.

use crate::arrival::{land_at_complete, land_at_initial, string_to_bytes};
use crate::chat::{ChatSeat, DEBUG_CHANNEL, RegionChat, ViewerBound};
use crate::datagram_log::DatagramLog;
use crate::entity_feed::{
    AvatarPacket, EntityFeed, QUEUE_EMPTY_BELOW, QUEUE_EMPTY_INTERVAL, QUEUE_EMPTY_MS, agent_alert,
    alert_message, kill_packets, terse_packets,
};
use crate::names::{CircuitNames, RegionNames, Requested, UserName};
use crate::server_teleport::{
    HomeOutcome, HomeSource, ServerTeleportCommand, ServerTeleportHub, ServerTeleportSeat,
};
use crate::source_hop::{HopCommand, HopOut, HopPose, HopRequest, SourceHop};
use crate::teleport::{self, FAIL_INCOMPLETE, FAIL_PROCESS, GODLIKE, IS_FLYING, VIA_LOCATION};
use crate::throttle::{
    CircuitThrottle, LAND, RESEND, SceneThrottle, TASK, ThrottleClock, ThrottleShare, WIND,
};
use crate::viewer_bakes::{
    MAX_PENDING_WEARABLES, WEARABLES_DELAY, cached_texture_response, wearables_update,
};
use crate::world_map::{
    CircuitWorldMap, MapBlockRequestData, MapSearchAlert, NO_MATCHES_ALERT, SHORT_NAME_ALERT,
    WorldMap,
};
use crate::{ArrivalConfig, HandshakeConfig};
use ferroan_diag::{
    self, Kind, REGION_INBOUND_RETRY, REGION_MOVEMENT_LISTENER, UDP_CIRCUIT_INBOX, UDP_DATAGRAM,
    UDP_PENDING_LOGIN_BURST, UDP_PENDING_LOGINS, UDP_UNACKED, UDP_WEARABLES_PENDING,
};
use ferroan_protocol::msgs::{
    AgentAnimation, AgentCachedTexture, AgentDataUpdate, AgentDataUpdateRequest, AgentPause,
    AgentRequestSit, AgentResume, AgentSetAppearance, AgentSit, AgentThrottle, AgentUpdate,
    AgentWearablesRequest, ChatFromViewer, CompleteAgentMovement, CompletePingCheck, DeRezObject,
    DisableSimulator, EconomyDataRequest, EstateCovenantRequest, EstateOwnerMessage,
    ForceObjectSelect, ImprovedInstantMessage, KickUser, LayerData, LogoutReply, LogoutRequest,
    MapBlockRequest, MapNameRequest, ModifyLand, MoneyBalanceRequest, MultipleObjectUpdate,
    ObjectAdd, ObjectBuy, ObjectClickAction, ObjectDelink, ObjectDescription, ObjectDeselect,
    ObjectDuplicate, ObjectExtraParams, ObjectFlagUpdate, ObjectImage, ObjectLink, ObjectMaterial,
    ObjectName, ObjectPermissions, ObjectSaleInfo, ObjectSelect, ObjectShape, PacketAck,
    ParcelAccessListRequest, ParcelAccessListUpdate, ParcelBuy, ParcelDivide, ParcelDwellRequest,
    ParcelInfoRequest, ParcelOverlay, ParcelPropertiesRequest, ParcelPropertiesUpdate,
    ParcelReturnObjects, ParcelSelectObjects, ParcelSetOtherCleanTime, RegionHandshakeReply,
    RequestMultipleObjects, RequestObjectPropertiesFamily, RequestPayPrice, RequestRegionInfo,
    RezObject, SetAlwaysRun, SoundTrigger, StartPingCheck, TeleportLocal, TeleportLocationRequest,
    UUIDNameRequest, UseCircuitCode, force_object_select, logout_reply, packet_ack,
    start_ping_check,
};
use ferroan_protocol::packet::{self, MAX_DATAGRAM};
use ferroan_protocol::reliability::{
    MAX_UNACKED, RecentSequences, ReliableWindow, SequenceCounter,
};
use ferroan_protocol::{IncomingPacket, Msg, Writer, field_str};
use std::collections::{HashMap, HashSet, VecDeque};
use std::future::Future;
use std::io;
use std::net::{Ipv4Addr, SocketAddr};
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use tokio::net::UdpSocket;
use tokio::sync::{Notify, mpsc, oneshot};
use tokio::time::Instant;
use uuid::Uuid;

const RESEND_AFTER: Duration = Duration::from_millis(1000);
const RESEND_INTERVAL: Duration = Duration::from_millis(100);
const PING_INTERVAL: Duration = Duration::from_secs(5);
const ACK_INTERVAL: Duration = Duration::from_millis(500);
const MAX_PENDING_ACKS: usize = 4096;
/// `LLUDPClient.DequeueOutgoing` sends only resends while more than this many
/// reliable packets wait for an ack.
const ACK_STALL: usize = 50;
/// `DeRezAction.TakeCopy`.
const DEREZ_TAKE_COPY: u8 = 1;
/// `DeRezAction.Take`.
const DEREZ_TAKE: u8 = 4;
/// `DeRezAction.Delete`.
const DEREZ_DELETE: u8 = 6;

/// One `HandlerDeRezObject` transaction still waiting for its packets.
struct DeRezCollect {
    seen: HashSet<u8>,
    ids: Vec<u32>,
}

/// Pending multi-packet `DeRezObject` transactions kept per circuit.
const MAX_DEREZ_TRANSACTIONS: usize = 8;

/// `HandlerDeRezObject` (`LLClientView.cs` 9218–9276). `PacketCount` of 1 or 0
/// acts at once. A larger count collects by `TransactionID`, ignores a repeated
/// `PacketNumber`, and returns the ids only when the current packet's count
/// has all arrived. A new transaction past `MAX_DEREZ_TRANSACTIONS` is refused
/// and not stored. One already in the map still accepts its remaining packets.
fn collect_derez(
    pending: &mut HashMap<Uuid, DeRezCollect>,
    transaction: Uuid,
    count: u8,
    number: u8,
    ids: Vec<u32>,
) -> Option<Vec<u32>> {
    if count <= 1 {
        return Some(ids);
    }
    if !pending.contains_key(&transaction) && pending.len() >= MAX_DEREZ_TRANSACTIONS {
        ferroan_diag::refuse(
            ferroan_diag::UDP_DEREZ_TRANSACTIONS,
            Kind::Hard,
            MAX_DEREZ_TRANSACTIONS as u64,
            pending.len() as u64 + 1,
            "udp",
        );
        return None;
    }
    let entry = pending.entry(transaction).or_insert_with(|| DeRezCollect {
        seen: HashSet::new(),
        ids: Vec::new(),
    });
    if !entry.seen.insert(number) {
        return None;
    }
    entry.ids.extend(ids);
    if entry.seen.len() >= usize::from(count) {
        pending.remove(&transaction).map(|done| done.ids)
    } else {
        None
    }
}
const ACKS_PER_PACKET: usize = 255;
/// Maximum unsent TeleportLocal replies per circuit, independent of Land and other Task traffic.
const MAX_PENDING_TELEPORTS: usize = 256;
/// A name reply is dropped when this many task packets already wait.
/// C#'s task outbox has no bound.
pub const MAX_NAME_REPLIES: usize = 1024;
/// Group bridges one circuit may have in flight. C# runs the 386 handler on
/// the client's async job queue, bounded at 5000 jobs per client and dropped
/// past that (`JobEngine.cs` 66, 182–215). Every Ferroan bridge holds two
/// HTTP calls with 30 s timeouts, so the per-circuit cap is much tighter.
const MAX_GROUP_UPDATES: usize = 8;
/// Home reads one circuit may have in flight (Q482c). The seat queue bounds
/// queued commands, but a drained command leaves the queue while its read
/// runs, so the concurrent-read count needs its own bound — the
/// [`MAX_GROUP_UPDATES`] shape. Sixteen is the seat queue's own number, far
/// past the pin's shape: `TeleportHome` runs synchronously on the caller's
/// thread, `llTeleportAgentHome` sleeps 5 s on every path
/// (`LSLSystemAPI.cs` 4452-4473) and the sibling bodies carry
/// `SlTeleportBurst = 4` (4383). A command past the cap is dropped with a
/// readout and no packet, the shape a connector exception's dropped command
/// already has (`EntityTransferModule.cs` 1722).
const MAX_HOME_READS: usize = 16;

/// `[ClientStack.LindenUDP]` timing values. RTO settings use milliseconds in
/// Tranquillity configuration; inactivity settings use seconds. Zero RTO values
/// select the C# defaults before this configuration is constructed.
#[derive(Debug, Clone, Copy)]
pub struct CircuitTiming {
    pub default_rto: Duration,
    pub max_rto: Duration,
    pub ack_timeout: Duration,
    pub paused_ack_timeout: Duration,
}
impl Default for CircuitTiming {
    fn default() -> Self {
        Self {
            default_rto: RESEND_AFTER,
            max_rto: Duration::from_secs(3),
            ack_timeout: Duration::from_secs(60),
            paused_ack_timeout: Duration::from_secs(300),
        }
    }
}
impl CircuitTiming {
    pub fn valid(self) -> bool {
        [
            self.default_rto,
            self.max_rto,
            self.ack_timeout,
            self.paused_ack_timeout,
        ]
        .into_iter()
        .all(|value| !value.is_zero() && value <= Duration::from_millis(i32::MAX as u64))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CircuitExpect {
    pub agent_id: Uuid,
    pub session_id: Uuid,
    pub circuit_code: u32,
    pub region_id: Uuid,
}

/// One validated root transition, before AgentMovementComplete is sent.
///
/// The region dispatcher completes its bounded Presence/GridUser work under
/// the accepted generation's lifecycle lock, then consumes this token. Dropping
/// the token also releases arrival: C#'s detectors do not turn service failures
/// into a failed movement. Dropping the circuit future cancels the continuation.
/// The token carries no credentials and is emitted at most once per circuit.
pub struct RootArrival {
    completed: oneshot::Sender<()>,
    /// The pose the frame stored for this transition. Login uses the arrival
    /// position. A return uses the hop completion.
    pub position: [f32; 3],
}

impl RootArrival {
    pub fn complete(self) {
        let _ = self.completed.send(());
    }
}

/// One `CompleteAgentMovement` packet whose circuit code matched, raised for
/// the region's arrival listener.
///
/// The pin raises `OnCompleteMovementToRegion` for every
/// `CompleteAgentMovement` whose `AgentData.CircuitCode` equals the view's
/// (`LLClientView.cs` 9456–9463): no root-or-child guard and no dedup, so a
/// view child's packet and a second root packet raise it too. The region's
/// Hypergrid arrival listener (`hg_arrival.rs`) runs here; its fetch consumes
/// the stored set, so a later firing finds the list empty exactly as the
/// pin's does (`OfflineIMService.cs` 116–117).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MovementComplete;

#[derive(Debug, thiserror::Error)]
pub enum CircuitError {
    #[error("udp: {0}")]
    Udp(#[from] io::Error),
    #[error("circuit inactivity timeout")]
    Timeout,
    #[error("reliable window is full ({0} unacked)")]
    TooManyUnacked(usize),
    #[error("packet exceeds the datagram limit")]
    TooLarge,
    #[error("arrival position or look-at is not finite")]
    InvalidArrival,
    #[error("circuit timing must be positive and fit the C# millisecond clock")]
    InvalidTiming,
    #[error("circuit closed")]
    Closed,
    /// The source hop closed this circuit after a far teleport. No kick and no
    /// `DisableSimulator`: that close matches `Close(false, false)`.
    #[error("source child closed after a far teleport")]
    Departed,
    /// The frame thread refused the login pose or had already stopped.
    #[error("scene did not accept the login pose")]
    SceneInbound,
}

/// Pose posted for one login. A fresh root has identity body rotation, zero
/// velocity, no control flags, and the shipped draw distance of 255.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LoginPose {
    pub position: [f32; 3],
    pub rotation: [f32; 4],
    pub velocity: [f32; 3],
    pub control_flags: u32,
    pub draw_distance: f32,
}

/// Identity `(x, y, z, w)` before any `AgentUpdate`.
pub const LOGIN_ROTATION: [f32; 4] = [0.0, 0.0, 0.0, 1.0];

/// `DefaultDrawDistance` when the viewer has not sent a far plane above 32.
pub const LOGIN_DRAW_DISTANCE: f32 = 255.0;

/// A same-region `TeleportLocationRequest` after the circuit accepted it.
/// The frame applies the landing. This post is one inbound slot.
#[derive(Clone, Copy, Debug)]
pub struct TeleportRequest {
    pub position: [f32; 3],
    pub look_at: [f32; 3],
    pub half_height: f32,
    pub default_landing: [f32; 3],
    pub size_x: f32,
    pub size_y: f32,
    pub flags: u32,
}

/// Position, look and flags the local-teleport packets use.
#[derive(Clone, Copy, Debug)]
pub struct SceneMove {
    pub position: [f32; 3],
    pub look_at: [f32; 3],
    pub flags: u32,
}

/// One decoded `AgentUpdate`. The frame applies the significance filters.
/// One inbound slot. `received` is the monotonic receive instant; the frame
/// reads its own clock from the same source.
#[derive(Clone, Copy, Debug)]
pub struct AgentMotionUpdate {
    pub received: std::time::Instant,
    pub sequence: u32,
    pub child: bool,
    pub in_transit: bool,
    pub body_rotation: [f32; 4],
    pub head_rotation: [f32; 4],
    pub state: u8,
    pub camera_center: [f32; 3],
    pub camera_at: [f32; 3],
    pub camera_left: [f32; 3],
    pub camera_up: [f32; 3],
    pub far: f32,
    pub control_flags: u32,
    pub flags: u8,
}

/// What the circuit asks the frame thread to do.
#[derive(Clone, Debug)]
pub enum SceneCall {
    /// Seat a login pose for chat. The actor waits for the arrival.
    /// The uuid is the circuit generation that owns the presence.
    Pose(LoginPose, Uuid),
    /// An arrival. An existing record keeps its position and gets an actor
    /// at rest; with none, this pose is stored with an actor. The avatar
    /// turns to the look `AgentMovementComplete` carries (`RotateToLookAt`),
    /// and the other viewers are told of it. One call.
    Arrive(LoginPose, [f32; 3]),
    /// The parcel element `sendClientInitialLandInfo` queues after
    /// `AgentMovementComplete` is sent (`ScenePresence.cs` 2441, then 2475).
    InitialLand,
    /// `ChatFromViewer` forwarded so distance uses the stored poses.
    Places(Vec<Uuid>),
    /// `TeleportLocationRequest` for this region. The frame owns the landing
    /// and adds `IsFlying` when the avatar flies.
    Teleport(TeleportRequest),
    /// Hop completion with the returning `UpdateAgent`.
    Complete(crate::return_hop::ReturnPose),
    /// `ScenePresence.Flying` and the pose `CopyTo` sends, for a source hop.
    Departure,
    /// `AgentUpdate`. One inbound slot, no answer. A refused post waits on
    /// the circuit (the latest only) and is posted again.
    AgentUpdate(AgentMotionUpdate),
    /// `SetAlwaysRun`. One inbound slot, no answer. A refused post waits on
    /// the circuit (the latest only) and is posted again first.
    AlwaysRun(bool),
    /// `AgentAnimation`: each block's id and `StartAnim`. One inbound slot,
    /// no answer. A refused post waits on the circuit, behind any animation
    /// post already waiting, and is posted again.
    AgentAnimation(Vec<(Uuid, bool)>),
    /// `AgentSetAppearance`: the visual parameters, baked texture entry and size
    /// (`Client_OnSetAppearance`). One inbound slot, no answer. A refused post
    /// waits on the circuit (the latest only) and is posted again, because a
    /// viewer sends its bake once and does not resend.
    SetAppearance(ferroan_scene::set_appearance::SetAppearanceInput),
    /// `RegionHandshakeReply`, which starts `SendInitialData`'s wait. One
    /// inbound slot, no answer. A refused post waits on the circuit.
    /// The `u32` is `RegionInfo.Flags`.
    HandshakeReply(u32),
    /// `ParcelPropertiesRequest`. The frame queues the elements, then answers.
    ParcelRequest(ParcelQuery),
    /// `RequestObjectPropertiesFamily`. One post, no answer. A full inbound
    /// queue drops it.
    PropertiesFamily { object_id: Uuid, request_flags: u32 },
    /// `ObjectSelect`. One post, no answer. A full inbound queue drops it.
    ObjectSelect(Vec<u32>),
    /// `DeRezObject` with destination Delete. `destination_id` is the packet's
    /// `DestinationID`: `CreateItemForObject` reads it for a delete twice
    /// (794–877), once as the guard on the second Trash lookup at 813–818 and
    /// once as the folder itself at 869–871 when the type lookup finds nothing.
    /// One post, no answer.
    DeRezDelete {
        destination_id: Uuid,
        local_ids: Vec<u32>,
    },
    /// `DeRezObject` with destination Take or TakeCopy. `take_copy` selects
    /// the action and `destination_id` is the packet's `DestinationID`, the
    /// folder a take uses when it is not zero. One post, no answer.
    DeRezTake {
        take_copy: bool,
        destination_id: Uuid,
        local_ids: Vec<u32>,
    },
    /// `ObjectAdd`. One post, no answer. A mismatched agent or session is dropped.
    ObjectAdd(AddedPrim),
    /// `RezObject` with `FromTaskID` zero: rez from the agent's own
    /// inventory. One post, no answer.
    RezObject(InventoryRez),
    /// `ImprovedInstantMessage` whose dialog is `InventoryOffered` (4)
    /// (Q625). One post, no answer. The other dialogs belong to modules this
    /// row does not port and post nothing.
    InventoryOffer(ferroan_scene::inventory_transfer::OfferPacket),
    /// `ObjectName`. One post, no answer.
    ObjectName(Vec<(u32, String)>),
    /// `ObjectDescription`. One post, no answer.
    ObjectDescription(Vec<(u32, String)>),
    /// `ObjectSaleInfo`. One post carries every block in packet order: the
    /// addressed local id, the sale type and the price. The frame decides per
    /// block; the circuit reads no AgentData, because the pin's handler reads
    /// the client's own ids and `NeedValidateIDs` already dropped a mismatch
    /// before the handler.
    ObjectSaleInfo(Vec<(u32, u8, i32)>),
    /// `ObjectBuy`. One post carries every block in packet order: the
    /// addressed local id, the sale type and the price. Unlike the sale, the
    /// pin's handler passes the packet's own AgentData to the money module
    /// (LLClientView 11468–11473), and the module reads only the category —
    /// where a bought copy lands — and ignores the group, so the post carries
    /// the category. `NeedValidateIDs` already dropped a packet whose agent or
    /// session mismatched the circuit.
    ObjectBuy {
        category: Uuid,
        blocks: Vec<(u32, u8, i32)>,
    },
    /// `ParcelPropertiesUpdate` (Q647). The parcel's local id and the packet's
    /// fields as `LandUpdateArgs`, the pin's own handler builds them
    /// (`LLClientView.cs` 10908-10930). One post, no answer.
    ParcelPropertiesUpdate {
        local_id: i32,
        args: ferroan_scene::parcels::edit::LandUpdateArgs,
    },
    /// `ParcelBuy` (Q659). The packet's buy fields as `LandBuyArgs`, with the
    /// circuit's own agent id the way `HandleParcelBuyRequest`
    /// (`LLClientView.cs` 8958-8966) passes it; the five fields no input
    /// carries keep `LandBuyArgs`' defaults, the pin's field initializers
    /// (`EventManager.cs` 1115-1146). One post, no answer.
    ParcelBuy(ferroan_scene::parcels::buy::LandBuyArgs),
    /// `ParcelSetOtherCleanTime` (Q647). One post, no answer. The general id
    /// check already covered the agent and the session.
    ParcelSetOtherCleanTime { local_id: i32, seconds: i32 },
    /// `ParcelDwellRequest` (Q654). The parcel's local id — the one field
    /// `HandleParcelDwellRequest` (`LLClientView.cs` 11006-11009) reads; the
    /// packet's `ParcelID` is filled in on the sim and ignored. One post;
    /// the frame answers the seated viewer with the `ParcelDwellReply` or
    /// nothing. The general id check already covered the agent and the
    /// session, and the pin's handler makes no second check.
    ParcelDwellRequest { local_id: i32 },
    /// `ParcelDivide` (Q649). The selection's four bounds as whole metres, the
    /// way `HandleParcelDivide` (`LLClientView.cs` 10883-10890) rounds them.
    /// One post, no answer: the pin sends nothing back on a refusal.
    ParcelDivide {
        west: i32,
        south: i32,
        east: i32,
        north: i32,
    },
    /// `ParcelInfoRequest` (Q701b). The requested parcel id, the one field
    /// `HandleParcelInfoRequest` reads (`LLClientView.cs` 10828-10836); the
    /// general id check already covered the agent and the session, and the
    /// answer is the `ParcelInfoReply` on the agent's feed. One post, no
    /// answer.
    ParcelInfoRequest(Uuid),
    /// `ParcelReturnObjects` (Q657): the parcel's local id and the packet's
    /// return type, the owner list and the task id list in packet order.
    /// `HandleParcelReturnObjects` (`LLClientView.cs` 10975-10990) reads all
    /// four and checks no AgentData id itself; the general `NeedValidateIDs`
    /// check already dropped a mismatched packet. Each list rides at most 255
    /// ids, the wire format's own u8 count, so the post copies a bounded
    /// list. One post, no answer.
    ParcelReturnObjects {
        local_id: i32,
        return_type: u32,
        owner_ids: Vec<Uuid>,
        task_ids: Vec<Uuid>,
    },
    /// `ParcelAccessListRequest` (Q651). The frame queues the two
    /// `ParcelAccessListReply` packets to this viewer, then answers. The pin's
    /// handler passes the packet's agent, session, flags and sequence to
    /// `SendAccessList`, which reads none of them (LandObject.cs 1075-1077);
    /// the general id check already covered the two ids.
    ParcelAccessRequest { local_id: i32 },
    /// `ParcelAccessListUpdate` (Q651). One post, no answer: the pin's update
    /// path sends no packet. Each entry is the block's `(ID, Time)`; the
    /// block's own flags never reach a stored entry (LandObject.cs
    /// 1157-1162). The general id check already covered the agent and the
    /// session, and the update's own gates run at the frame.
    ParcelAccessUpdate {
        flags: u32,
        transaction_id: Uuid,
        local_id: i32,
        entries: Vec<(Uuid, i32)>,
    },
    /// A viewer's `ModifyLand` packet's blocks (Q624), in packet order. The
    /// circuit applied `HandlerModifyLand`'s rules already: an empty
    /// `ParcelData` list returns (the pin, `LLClientView.cs` 9290-9291), and
    /// each block's brush size is the extended list's when it reaches that
    /// block, else the old viewer's fallback `1 << min(brush_size, 2)`
    /// (9298-9300). The pin's event also carries the block's `LocalID`; the
    /// point branch never reads it — its only reference is the commented-out
    /// debug line at `TerrainModule.cs` 1377 — and the flood branch that does
    /// read it is Q728, which extends this post then. One post, no answer: the pin's
    /// handler writes the heightmap, and the terrain check's patches answer
    /// through the land bucket.
    ModifyTerrain(Vec<ferroan_scene::BrushInput>),
    /// `ParcelSelectObjects` (Q705). The parcel's local id, the return type and
    /// the owner list, as `HandleParcelSelectObjects` (`LLClientView.cs`
    /// 10935-10949) reads them. One post, no answer. The general id check
    /// already covered the agent and the session.
    ParcelSelectObjects {
        local_id: i32,
        request_type: u32,
        return_ids: Vec<Uuid>,
    },
    /// `ObjectDeselect`. One post, no answer. A still prim sends no terse update.
    ObjectDeselect(Vec<u32>),
    /// `MultipleObjectUpdate`. One post, no answer. The general id check already covered the agent and the session.
    MultipleObjectUpdate(Vec<ObjectEdit>),
    /// Texture, shape, extra parameters, click action or material. One post, no answer.
    PrimAppearance(Vec<AppearanceUpdate>),
    /// `ObjectFlagUpdate`. One object. An empty extra-physics block is the flag path.
    PrimFlags(FlagUpdate),
    /// `ObjectPermissions`. One post carries every block. A mismatched agent or session is dropped.
    PrimPermissions(Vec<PermissionUpdate>),
    /// `ObjectLink`. The first block is the parent and the rest the children,
    /// as `HandleObjectLink` reads them; a packet with fewer than two blocks
    /// posts nothing, its empty link being a no-op at the scene. One post, no
    /// answer.
    ObjectLink { parent: u32, children: Vec<u32> },
    /// `ObjectDelink`. Every requested id; the frame decides which is the
    /// root. One post, no answer.
    ObjectDelink(Vec<u32>),
    /// `ObjectDuplicate`. One post carries every block. `group_id` is the
    /// packet's raw group; the frame folds it through the membership cache as
    /// `IsGroupMember` does in the client. One post, no answer.
    ObjectDuplicate {
        group_id: Uuid,
        offset: [f32; 3],
        flags: u32,
        local_ids: Vec<u32>,
    },
    /// `EconomyDataRequest`. The frame queues the money module's
    /// `EconomyData` when the region registered it, and nothing when it did
    /// not. One post, no answer.
    EconomyDataRequest,
    /// `MoneyBalanceRequest`: the circuit's client session and the ids the
    /// packet claims. The frame answers with the module's reply or its
    /// mismatch alert. One post, no answer.
    MoneyBalance {
        client_session: Uuid,
        request_agent: Uuid,
        request_session: Uuid,
        transaction_id: Uuid,
    },
    /// `RequestPayPrice`: the packet's `ObjectData.ObjectID`, the part's
    /// full id. The frame answers with the root part's pay price, or
    /// nothing. One post, no answer.
    RequestPayPrice { object_id: Uuid },
    /// `AgentRequestSit` (Q198a): the viewer asks to sit on the part `target`
    /// at `offset`. The frame runs the sit pipeline and answers with the
    /// `AvatarSitResponse` on the viewer's feed. One post, no answer.
    SitRequest { target: Uuid, offset: [f32; 3] },
    /// `AgentSit` (Q198a): the viewer confirms the sit. `SendSitResponse`
    /// already seated the avatar inline, so this is the child and
    /// already-seated guards and nothing else. One post, no answer.
    AgentSit,
    /// `RequestMultipleObjects`. The frame queues a full update per known id.
    Objects(Vec<u32>),
    /// `AgentDataUpdateRequest`. The frame answers with the agent's active
    /// group for packet 387; a frame without the groups module answers
    /// [`SceneReply::Missing`] and the circuit sends nothing.
    AgentDataUpdateRequest,
    /// `EstateOwnerMessage` with the method `setregioninfo`, the nine
    /// arguments converted at the circuit (LLClientView.cs 11030–11038). One
    /// post, no answer. The region gates it, writes the settings, stores the
    /// row and fans the packet out; a refused post waits on nothing.
    SetRegionInfo(crate::estate_owner_message::SetRegionInfoMessage),
    /// `EstateOwnerMessage` with the method `texturedetail` (Q621), one post
    /// per packet carrying every parameter block the pin's `foreach`
    /// (LLClientView.cs 11059–11070) converted, in order. The region gates the
    /// post, reads the requesting viewer's terrain-PBR flag and writes each
    /// block; an empty post is never made, because the pin's walk fires no
    /// event for no blocks.
    SetTerrainTextures(Vec<crate::estate_owner_message::TerrainTextureMessage>),
    /// `EstateOwnerMessage` with the method `textureheights` (Q621), the same
    /// shape for 11077–11089.
    SetTerrainHeights(Vec<crate::estate_owner_message::TerrainHeightsMessage>),
    /// `EstateOwnerMessage` with the method `setregionterrain` (Q622), the
    /// nine arguments of `SetRegionTerrainSettings`
    /// (`EstateManagementModule.cs` 720–723) converted at the circuit
    /// (LLClientView.cs 11106–11114). One post, no answer, and a packet whose
    /// length is not nine posts nothing (11098–11101). The region gates it,
    /// clamps and writes the three water and limit fields, runs `SetWaterLevel`
    /// when physics is on and the height changed (747–748) and fans `RegionInfo`
    /// out to every client (753); the handshake is not sent on this path.
    SetRegionTerrain(crate::estate_owner_message::RegionTerrainMessage),
    /// `EstateOwnerMessage` with the method `refreshmapvisibility`
    /// (LLClientView.cs 11290–11316), which reads no field of the packet
    /// beyond the method name. One post, no answer. The region gates it on
    /// the estate command, then the frame runs the world map module check,
    /// the shared two-minute cooldown and the regeneration, answering with
    /// the case's alert to this client; a refused post waits on nothing.
    RefreshMapVisibility,
    /// `EstateOwnerMessage` with the method `estatechangecovenantid` (Q724),
    /// one post per packet carrying every parameter block the pin's `foreach`
    /// (LLClientView.cs 11140–11144) converted to a covenant id, in order. The
    /// region gates the post on the estate command, stamps the pin's
    /// `Util.UnixTimeSinceEpoch()` once for the packet, writes the settings and
    /// stores the row; viewers in the region are not pushed. An empty post is
    /// never made, because the pin's walk fires no event for no blocks; a
    /// refused post waits on nothing.
    ChangeEstateCovenant(Vec<Uuid>),
    /// `EstateCovenantRequest` (203, Q724): the viewer asks for the estate's
    /// covenant. `HandleEstateCovenantRequest`
    /// (EstateManagementModule.cs 1922–1924) reads no field of the packet and
    /// checks no permission — any client may request the reply — so the
    /// circuit posts the request as received and the region answers with the
    /// `EstateCovenantReply` on this client's feed. One post, no answer; a
    /// refused post waits on nothing.
    EstateCovenantRequest,
    /// A viewer's `RequestRegionInfo` (141), the Region tab's read (Q714).
    /// `HandleRequestRegionInfo` (`LLClientView.cs` 11352-11356) casts the
    /// packet to read its `AgentData` and then invokes `OnRegionInfoRequest`
    /// with the client and nothing else, so no field of the packet reaches the
    /// region: the reply is built from the region's own live model. The
    /// template gives this message an `AgentData` block with both ids, so
    /// `NeedValidateIDs` is true and `valid_packet_ids` above already dropped
    /// a packet whose agent or session is not this circuit's. One post, no
    /// answer: the frame's `RegionInfo` packet is the reply and goes to this
    /// viewer alone.
    RequestRegionInfo,
    /// `EstateOwnerMessage` with the method `setregiondebug`, the three words
    /// converted at the circuit (LLClientView.cs 11207–11209) (Q741). The
    /// region gates it, stores the three `RegionSettings` disable flags, moves
    /// `Scene.ScriptsEnabled` and reaches the frame's estate debug request.
    /// Unlike [`SceneCall::SetRegionInfo`], which queues and answers at once,
    /// this one is awaited on the circuit's task: the frame owns the three
    /// flags, so the work *is* the answer. Nothing goes back to the viewer.
    SetRegionDebug(crate::estate_owner_message::RegionDebugMessage),
    /// `EstateOwnerMessage` with the method `texturecommit` (Q623,
    /// LLClientView.cs 11092–11094), which reads no field of the packet beyond
    /// the method name and carries no estate gate, unlike `texturedetail` and
    /// `textureheights`. One post, no answer. The pin fires
    /// `OnCommitEstateTerrainTextureRequest` into an empty handler
    /// (EstateManagementModule.cs 715–718, subscribed at 2339): the commit
    /// changes no setting and resends no handshake, and the region's arm is
    /// that empty handler.
    CommitEstateTerrainTexture,
    /// `EstateOwnerMessage` with the method `estateaccessdelta`, the invoice,
    /// access type and target user converted at the circuit (LLClientView.cs
    /// 11148–11152, Q617). One post, no answer. The region runs the gates,
    /// the owner drop and the manager list, and answers the requesting client
    /// with the alert or the `setaccess` reply the pin sends; a refused post
    /// waits on nothing.
    EstateAccessDelta(crate::estate_owner_message::EstateAccessDeltaMessage),
    /// `EstateOwnerMessage` with the method `terrain` whose first parameter
    /// block is `bake` (Q739, LLClientView.cs 11235–11262): the viewer's
    /// terrain tool asks for the bake. The case carries no field beyond the
    /// name and the one parameter — `InterfaceBakeTerrain(null)` drops what
    /// it is not given (TerrainModule.cs 1553) — and the gate is the
    /// region's, the packet's `CanIssueEstateCommand(agentId, false)` at
    /// 11236 ahead of the handler's owner gate (1551). One post, no answer:
    /// the pin's delegate returns nothing to the viewer. The case's other
    /// two parameters are Q737's and Q738's and post nothing until they
    /// land.
    BakeTerrain,
    /// A viewer's `SoundTrigger`. `HandleSoundTrigger`
    /// (`LLClientView.cs` 9516–9525) reads the packet's `SoundID`, `Gain`,
    /// `Position` and `Handle`, and substitutes the circuit's own agent id for
    /// the owner, object and parent, so those three are not carried here. One
    /// post, no answer. A full inbound queue drops it.
    SoundTrigger {
        sound_id: Uuid,
        gain: f32,
        position: [f32; 3],
        handle: u64,
    },
    /// `EstateOwnerMessage` with the method `getinfo` (Q715,
    /// LLClientView.cs 11024–11029): the viewer opened the region's estate
    /// floater and asks for its detail. `invoice` is the packet's
    /// `MethodData.Invoice`, which the reply carries back unchanged. One post,
    /// no answer: the region gates it on `CanIssueEstateCommand` and the frame
    /// queues the `estateupdateinfo` packet and the four `setaccess` lists onto
    /// this viewer's own feed, so a refused post waits on nothing.
    EstateInfoRequest { invoice: Uuid },
    /// The stored pose. A missing record is [`SceneReply::Missing`].
    Read,
}

/// One `RezObject` from the agent's inventory, as `HandlerRezObject`
/// (`LLClientView.cs` 9197–9208) passes it to `Scene.RezObject`. The group
/// is the packet's; the frame zeroes it unless the agent is a member.
/// `RemoveItem` and the masks in `RezData` and `InventoryData` are not read by
/// the pin's rez.
#[derive(Clone, Debug, PartialEq)]
pub struct InventoryRez {
    pub item_id: Uuid,
    pub group: Uuid,
    pub ray_start: [f32; 3],
    pub ray_end: [f32; 3],
    pub ray_target: Uuid,
    pub ray_end_is_intersection: bool,
    pub rez_selected: bool,
}

/// One `ObjectAdd`. The frame places it and checks the parcel.
#[derive(Clone, Debug)]
pub struct AddedPrim {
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

/// One `MultipleObjectUpdate` block. The frame decodes `kind` and `data`.
#[derive(Clone, Debug)]
pub struct ObjectEdit {
    pub local_id: u32,
    pub kind: u8,
    pub data: Vec<u8>,
}

/// The eighteen `ObjectShape` fields. The frame copies them onto the part.
#[derive(Clone, Copy, Debug)]
pub struct ShapeUpdate {
    pub path_begin: u16,
    pub path_end: u16,
    pub path_scale_x: u8,
    pub path_scale_y: u8,
    pub path_shear_x: u8,
    pub path_shear_y: u8,
    pub path_skew: i8,
    pub profile_begin: u16,
    pub profile_end: u16,
    pub path_curve: u8,
    pub profile_curve: u8,
    pub profile_hollow: u16,
    pub path_radius_offset: i8,
    pub path_revolutions: u8,
    pub path_taper_x: i8,
    pub path_taper_y: i8,
    pub path_twist: i8,
    pub path_twist_begin: i8,
}

/// One appearance block. The frame applies the edit check and the part update.
#[derive(Clone, Debug)]
pub enum AppearanceUpdate {
    Texture {
        local_id: u32,
        bytes: Vec<u8>,
    },
    Shape {
        local_id: u32,
        fields: ShapeUpdate,
    },
    Extra {
        local_id: u32,
        kind: u16,
        in_use: bool,
        data: Vec<u8>,
    },
    Click {
        local_id: u32,
        action: u8,
    },
    Material {
        local_id: u32,
        material: u8,
    },
}

/// One `ObjectFlagUpdate`. `casts_shadows` is not used.
#[derive(Clone, Debug)]
pub struct FlagUpdate {
    pub local_id: u32,
    pub use_physics: bool,
    pub temporary: bool,
    pub phantom: bool,
    /// Absent when the packet has no extra-physics block. That is `PhysShapeType.invalid`.
    pub extra: Option<ExtraPhysicsUpdate>,
}

/// The first `ExtraPhysics` block.
#[derive(Clone, Copy, Debug)]
pub struct ExtraPhysicsUpdate {
    pub shape_type: u8,
    pub density: f32,
    pub friction: f32,
    pub restitution: f32,
    pub gravity_multiplier: f32,
}

/// One `ObjectPermissions` block. The frame decides god and whether the edit is allowed.
#[derive(Clone, Copy, Debug)]
pub struct PermissionUpdate {
    pub local_id: u32,
    pub field: u8,
    pub set: u8,
    pub mask: u32,
}

/// Bounds from `ParcelPropertiesRequest`. `MathF.Round` happens on the frame.
#[derive(Clone, Copy, Debug)]
pub struct ParcelQuery {
    pub west: f32,
    pub south: f32,
    pub east: f32,
    pub north: f32,
    pub sequence_id: i32,
    pub snap_selection: bool,
}

/// The departing avatar for a source hop.
#[derive(Clone, Debug, PartialEq)]
pub struct SceneDeparture {
    pub flying: bool,
    pub pose: HopPose,
}

/// The agent's active group as `GroupsModule.SendDataUpdate` copies it for
/// packet 387. The packet carries no session id; an absent membership leaves
/// every field at its default.
#[derive(Clone, Debug, PartialEq)]
pub struct SceneAgentData {
    pub first_name: String,
    pub last_name: String,
    pub group_title: String,
    pub group_name: String,
    pub active_group_id: Uuid,
    pub group_powers: u64,
}

/// The frame's answer. A landing or a hop completion comes back as [`SceneReply::Pose`].
#[derive(Clone, Debug)]
pub enum SceneReply {
    Pose(LoginPose),
    Places(HashMap<Uuid, [f32; 3]>),
    Moved(SceneMove),
    Departure(SceneDeparture),
    /// The frame has no record for this agent. Not a refusal.
    Missing,
    /// A post with no answer was queued. No packet uses it.
    Applied,
    /// The agent's active group, ready for packet 387.
    AgentDataUpdate(SceneAgentData),
}

/// The frame did not take a post: a full inbound queue or a stopped frame.
/// A missing record is [`SceneReply::Missing`], never this.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SceneRefused;

pub type SceneResult = Result<SceneReply, SceneRefused>;

/// A scene post that has already been made. The circuit awaits the answer
/// on its own task, so a tokio worker never blocks on the frame thread (D6,
/// D39). A post with no answer, or one the frame refused, is `Ready`.
pub enum SceneAnswer {
    Ready(SceneResult),
    Waiting(std::pin::Pin<Box<dyn std::future::Future<Output = SceneResult> + Send>>),
}

impl SceneAnswer {
    pub fn wait(future: impl std::future::Future<Output = SceneResult> + Send + 'static) -> Self {
        Self::Waiting(Box::pin(future))
    }

    /// The frame did not take the post (a full queue or a stopped frame).
    pub fn refused(&self) -> bool {
        matches!(self, Self::Ready(Err(SceneRefused)))
    }

    pub async fn reply(self) -> SceneResult {
        match self {
            Self::Ready(result) => result,
            Self::Waiting(future) => future.await,
        }
    }
}

impl From<SceneResult> for SceneAnswer {
    fn from(result: SceneResult) -> Self {
        Self::Ready(result)
    }
}

impl std::fmt::Debug for SceneAnswer {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Ready(result) => formatter.debug_tuple("Ready").field(result).finish(),
            Self::Waiting(_) => formatter.write_str("Waiting"),
        }
    }
}

/// Post one call to the frame. The post is made before this returns.
pub type LoginScene = Arc<dyn Fn(Uuid, SceneCall) -> SceneAnswer + Send + Sync>;

/// One circuit's 386 bridges. `tx` carries a finished answer to the serve
/// loop's channel arm; `inflight` counts the bridges running now against
/// [`MAX_GROUP_UPDATES`]. The serve loop creates it with the login scene; a
/// circuit the region has not armed has no bridges and no channel.
#[derive(Clone)]
struct GroupUpdates {
    tx: mpsc::Sender<SceneAgentData>,
    inflight: Arc<AtomicUsize>,
}

/// Why the region stopped a live circuit. Ordinary logout is not one of these:
/// `LogoutHandler` closes with `sendStop` false and does not send either packet.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CircuitStop {
    /// `CloseAgent(id, true)`: reliable `DisableSimulator` to the current peer.
    Disable,
    /// `Scene.Close`: reliable `KickUser`, then `DisableSimulator`.
    Shutdown,
    /// `CloseAgent(id, false, token)`: `Close(false, false)` sends no packet.
    Quiet,
}

type PendingUseCircuit = Mutex<Option<(SocketAddr, Vec<u8>)>>;

/// UDP totals for the region metrics listener. Resends are also packets out.
#[derive(Debug, Default)]
pub struct UdpCounters {
    pub packets_in: AtomicU64,
    pub bytes_in: AtomicU64,
    pub packets_out: AtomicU64,
    pub bytes_out: AtomicU64,
    pub resends: AtomicU64,
    pub unacked: AtomicU64,
}

struct CountingSocket {
    inner: UdpSocket,
    udp: Mutex<Option<Arc<UdpCounters>>>,
    log: Mutex<Option<Arc<DatagramLog>>>,
}

impl CountingSocket {
    async fn bind(address: SocketAddr) -> io::Result<Self> {
        Ok(Self {
            inner: UdpSocket::bind(address).await?,
            udp: Mutex::new(None),
            log: Mutex::new(None),
        })
    }

    fn local_addr(&self) -> io::Result<SocketAddr> {
        self.inner.local_addr()
    }

    fn set_counters(&self, udp: Arc<UdpCounters>) {
        *self.udp.lock().unwrap_or_else(|poison| poison.into_inner()) = Some(udp);
    }

    fn counters(&self) -> Option<Arc<UdpCounters>> {
        self.udp
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
            .clone()
    }

    fn set_log(&self, log: Arc<DatagramLog>) {
        *self.log.lock().unwrap_or_else(|poison| poison.into_inner()) = Some(log);
    }

    fn capture(&self) -> Option<Arc<DatagramLog>> {
        self.log
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
            .clone()
    }
}

// This private boundary permits deterministic peer-error tests without
// depending on OS-specific ICMP timing. It adds no alternative transport.
trait DatagramIo: Sync {
    fn recv_from(
        &self,
        buf: &mut [u8],
    ) -> impl Future<Output = io::Result<(usize, SocketAddr)>> + Send;
    fn send_to(&self, buf: &[u8], to: SocketAddr)
    -> impl Future<Output = io::Result<usize>> + Send;
    /// A datagram already queued for this circuit. Empty unless the shared
    /// listener held a login burst before this serve started reading.
    fn try_recv_from(&self, _buf: &mut [u8]) -> io::Result<Option<(usize, SocketAddr)>> {
        Ok(None)
    }
}
impl DatagramIo for UdpSocket {
    async fn recv_from(&self, buf: &mut [u8]) -> io::Result<(usize, SocketAddr)> {
        UdpSocket::recv_from(self, buf).await
    }
    async fn send_to(&self, buf: &[u8], to: SocketAddr) -> io::Result<usize> {
        UdpSocket::send_to(self, buf, to).await
    }
}
impl DatagramIo for CountingSocket {
    async fn recv_from(&self, buf: &mut [u8]) -> io::Result<(usize, SocketAddr)> {
        let counters = self.counters();
        let log = self.capture();
        let result = self.inner.recv_from(buf).await;
        if let Ok((size, _)) = &result {
            if let Some(udp) = &counters {
                udp.packets_in.fetch_add(1, Ordering::Relaxed);
                udp.bytes_in
                    .fetch_add(u64::try_from(*size).unwrap_or(u64::MAX), Ordering::Relaxed);
            }
            if let Some(log) = &log {
                log.write(1, &buf[..*size]);
            }
        }
        result
    }
    async fn send_to(&self, buf: &[u8], to: SocketAddr) -> io::Result<usize> {
        let counters = self.counters();
        let log = self.capture();
        let result = self.inner.send_to(buf, to).await;
        if let Ok(size) = &result {
            if let Some(udp) = &counters {
                udp.packets_out.fetch_add(1, Ordering::Relaxed);
                udp.bytes_out
                    .fetch_add(u64::try_from(*size).unwrap_or(u64::MAX), Ordering::Relaxed);
            }
            if let Some(log) = &log {
                log.write(2, &buf[..*size]);
            }
        }
        result
    }
}
#[derive(Clone, Copy, Debug, PartialEq)]
enum Coding {
    Plain,
    Zero,
    Preencoded,
}

#[derive(Clone)]
struct Payload {
    bytes: Vec<u8>,
    coding: Coding,
    /// False for the packets C# sends unreliable: a task packet,
    /// `CoarseLocationUpdate` and `SimStats`. The wind `LayerData` is
    /// reliable: the pin constructs it with a header that carries
    /// `Reliable = true` and never clears that bit.
    reliable: bool,
}
/// Distinct `ObjectImage` local ids remembered on one circuit.
/// C# `objImageSeqs` is unbounded. This matches `region.objects`.
const MAX_IMAGE_SEQUENCES: usize = 100_000;

/// `objImageSeqs` in `HandleObjectImage`. A packet sequence that is not
/// greater than the last one for that local id is ignored. The map clears
/// when 30 seconds have passed since the last image packet. A new local id
/// past [`MAX_IMAGE_SEQUENCES`] is refused.
#[derive(Clone)]
struct ImageSequences {
    last: HashMap<u32, u32>,
    reset_ms: u32,
    origin: Instant,
}

impl Default for ImageSequences {
    fn default() -> Self {
        Self {
            last: HashMap::new(),
            reset_ms: 0,
            origin: Instant::now(),
        }
    }
}

impl ImageSequences {
    fn now_ms(&self) -> u32 {
        u32::try_from(self.origin.elapsed().as_millis()).unwrap_or(u32::MAX)
    }

    fn accept(&mut self, now_ms: u32, local_id: u32, sequence: u32) -> bool {
        // `lastobjImageSeqsMS` moves on every image packet. The map clears
        // only after 30 seconds with none, not 30 seconds after the first.
        if self.reset_ms == 0 || now_ms.wrapping_sub(self.reset_ms) > 30_000 {
            self.last.clear();
        }
        self.reset_ms = if now_ms == 0 { 1 } else { now_ms };
        if self
            .last
            .get(&local_id)
            .is_some_and(|previous| sequence <= *previous)
        {
            return false;
        }
        if !self.last.contains_key(&local_id) && self.last.len() >= MAX_IMAGE_SEQUENCES {
            ferroan_diag::refuse(
                ferroan_diag::UDP_IMAGE_SEQUENCES,
                Kind::Hard,
                MAX_IMAGE_SEQUENCES as u64,
                self.last.len() as u64 + 1,
                "object-image",
            );
            return false;
        }
        self.last.insert(local_id, sequence);
        true
    }
}

struct State {
    sequence: SequenceCounter,
    peer: Option<SocketAddr>,
    unacked: ReliableWindow<Payload>,
    recent: RecentSequences,
    pending_acks: VecDeque<u32>,
    ack_at: Instant,
    bytes_since_ack: usize,
    handshake: HandshakeConfig,
    arrival: ArrivalConfig,
    arrived: bool,
    root_arrival: Option<oneshot::Sender<RootArrival>>,
    connection_opened: Option<oneshot::Sender<()>>,
    arrival_completion: Option<oneshot::Receiver<()>>,
    timing: CircuitTiming,
    rto: Duration,
    resend_at: Instant,
    ping_at: Instant,
    ping_sequence: u8,
    last_ping: Option<Instant>,
    ping_ms: u32,
    last_received: Instant,
    /// Last numeric-minimum unacked sequence. C# does not clear this when the
    /// window becomes empty, so a later ping still reports it.
    last_oldest: u32,
    paused: bool,
    udp: Option<Arc<UdpCounters>>,
    /// This circuit's last addition to the shared unacked gauge.
    published_unacked: u64,
    /// Land packets waiting for the land bucket and a free reliable slot:
    /// `ParcelOverlay`, arrival `LayerData` and `MapBlockReply`. A 256 metre
    /// map is 256 packets, and `AgentMovementComplete` already occupies one,
    /// so the burst does not fit in `udp.unacked`.
    pending_land: VecDeque<Payload>,
    /// Overlay chunks for an eligible land pass. Cloned onto `pending_land`.
    staged_overlay: Vec<Payload>,
    /// Terrain patches for an eligible land pass, after the overlay.
    staged_land: Vec<Payload>,
    /// The wind `LayerData` waiting for the wind bucket and a free reliable
    /// slot, then sent reliable and zero-coded like the pin's.
    ///
    /// One slot, holding the newest: a newer update replaces the packet still
    /// waiting. The pin queues every update on the Wind throttle instead
    /// (`LLClientView.cs` 1948), so keeping only the newest is a Ferroan
    /// choice — wind is a state broadcast, a superseded update carries nothing
    /// the viewer still needs, and a packet that has already left is retried
    /// from the reliable window until the viewer acknowledges it
    /// (docs/found/Q570.md).
    pending_wind: Option<Payload>,
    /// Avatar terse updates and `TeleportLocal`. `f6cc9597ad` puts the teleport
    /// on this queue, behind terse updates already built, so a moving avatar
    /// cannot snap back to the pre-teleport position.
    pending_task: VecDeque<Payload>,
    /// Unsent TeleportLocal replies in the Task FIFO.
    pending_teleports: usize,
    /// Accepted logins acquire their chat queue only once the viewer connects.
    pending_chat: Option<(RegionChat, String)>,
    chat: Option<ChatSeat>,
    /// The region's server-teleport hub (Q482c). The serve seats the agent on
    /// it once the viewer connects, the way [`Self::pending_chat`] seats chat.
    pending_hub: Option<ServerTeleportHub>,
    /// The agent's server-teleport seat, held for the serve. Its guard removes
    /// the registration when the serve ends, as a chat seat's does.
    teleport_seat: Option<ServerTeleportSeat>,
    /// The region's home read for `ServerTeleport::Home` (Q482c). Absent in
    /// tests and on a circuit the region has not armed.
    home_source: Option<Arc<dyn HomeSource>>,
    /// Home reads running now for this circuit, against [`MAX_HOME_READS`].
    /// The loop takes the slot before it spawns the read; the read's task
    /// frees it when the task ends, on every path.
    home_reads: Arc<AtomicUsize>,
    /// Set before the source hop is spawned. Cleared when that task settles.
    in_transit: bool,
    /// A far hop asked this circuit to stop without a viewer kick.
    leave: bool,
    /// Agent the in-flight hop belongs to. Failure packets use this id.
    hop_agent: Uuid,
    source_hop: Option<SourceHop>,
    hop_tx: Option<mpsc::Sender<HopCommand>>,
    /// Taken by the serve loop. Unit tests leave it here and `maintain` drains it.
    hop_rx: Option<mpsc::Receiver<HopCommand>>,
    /// Child update shared with the simulation service. Absent when this
    /// circuit cannot accept a return.
    return_slot: Option<crate::return_hop::ReturnSlot>,
    /// Login pose owner. Absent in tests and on a circuit the region has not armed.
    login_scene: Option<LoginScene>,
    /// The circuit's 386 bridges: the channel a finished answer returns on
    /// and the in-flight count. Created with the login scene in the serve
    /// loop; absent in unit tests that do not drive the bridge.
    group: Option<GroupUpdates>,
    /// The latest `SetAlwaysRun` the frame has not taken yet, for this agent.
    /// Sent again before the next `AgentUpdate` and on each maintenance pass.
    always_run: Option<(Uuid, bool)>,
    /// The latest `AgentUpdate` the frame has not taken yet. It waits behind
    /// a refused `SetAlwaysRun`, so it is never applied with the old value.
    pending_update: Option<(Uuid, AgentMotionUpdate)>,
    /// The latest `AgentSetAppearance` the frame has not taken yet. A viewer
    /// sends it once per bake and does not resend, so a refused post would
    /// lose the look until the next outfit change; only the newest is worth
    /// keeping, as with [`Self::always_run`] and [`Self::pending_update`].
    pending_set_appearance: Option<(Uuid, ferroan_scene::set_appearance::SetAppearanceInput)>,
    /// Refused `AgentAnimation` posts, oldest first. A start and the stop
    /// after it both stay: only the latest motion post is worth keeping.
    pending_animations: VecDeque<(Uuid, Vec<(Uuid, bool)>)>,
    /// A child `CompleteAgentMovement` is waiting for `UpdateAgent`.
    return_wait: bool,
    /// This demotion already started a promotion. Cleared once the agent is root.
    return_started: bool,
    /// Scene parent plus this circuit's category buckets.
    throttle: ThrottleShare,
    throttle_clock: ThrottleClock,
    /// Entity updates the region queues for this viewer.
    feed: Option<EntityFeed>,
    /// `m_nextOnQueueEmpty`: the feed is asked again from this instant.
    queue_empty_at: Instant,
    /// A `RegionHandshakeReply` the frame has not taken yet, with its flags.
    handshake_reply: Option<(Uuid, u32)>,
    /// `UUIDNameRequest` answers. Absent when the region has no name lookup.
    names: Option<CircuitNames>,
    /// `MapBlockRequest` answers. Absent when the region has no world map.
    map_blocks: Option<CircuitWorldMap>,
    /// `HandlerDeRezObject`'s multi-packet collection, keyed by TransactionID.
    derez: HashMap<Uuid, DeRezCollect>,
    /// `HandleObjectImage`'s per-local-id sequence, cleared after 30 seconds.
    image_seq: ImageSequences,
    /// Wearables and wearable cache for this viewer. Seated on `UseCircuitCode`.
    /// A far hop clears it. Closing the circuit clears it.
    bake: Option<crate::viewer_bakes::BakeSnapshot>,
    /// Agent and session named by the wearables reply.
    viewer_agent: Uuid,
    viewer_session: Uuid,
    /// One `Client_OnRequestWearables` fire per request, oldest first.
    wearables_due: VecDeque<Instant>,
}
impl State {
    #[cfg(test)]
    fn new(handshake: HandshakeConfig, arrival: ArrivalConfig) -> Self {
        Self::with_timing(handshake, arrival, CircuitTiming::default())
    }
    #[cfg(test)]
    fn with_timing(
        handshake: HandshakeConfig,
        arrival: ArrivalConfig,
        timing: CircuitTiming,
    ) -> Self {
        Self::with_scene(handshake, arrival, timing, SceneThrottle::stock())
            .expect("test land layers encode")
    }

    fn with_scene(
        handshake: HandshakeConfig,
        mut arrival: ArrivalConfig,
        timing: CircuitTiming,
        scene: Arc<SceneThrottle>,
    ) -> Result<Self, CircuitError> {
        let now = Instant::now();
        let throttle_clock = ThrottleClock::start();
        let client_max = scene.client_max();
        let throttle = ThrottleShare::open(scene, client_max, throttle_clock.now_secs());
        // Held until CompleteMovement or SendInitialData. UseCircuitCode must
        // not drain terrain ahead of the overlay.
        let mut staged_land = Vec::with_capacity(arrival.land.len());
        for layer in std::mem::take(&mut arrival.land) {
            let mut message = LayerData::default();
            message.layer_id.type_ = layer.kind;
            message.layer_data.data = layer.data;
            staged_land.push(encode_payload(&message)?);
        }
        let mut staged_overlay = Vec::with_capacity(arrival.overlay.len());
        for chunk in std::mem::take(&mut arrival.overlay) {
            let mut message = ParcelOverlay::default();
            message.parcel_data.sequence_id = chunk.sequence_id;
            message.parcel_data.data = chunk.data;
            staged_overlay.push(encode_payload(&message)?);
        }
        let source_hop = arrival.source_hop.clone();
        let return_slot = arrival.return_slot.clone();
        let feed = arrival.updates.take();
        let (hop_tx, hop_rx) = if source_hop.is_some() {
            let (tx, rx) = mpsc::channel(8);
            (Some(tx), Some(rx))
        } else {
            (None, None)
        };
        Ok(Self {
            sequence: SequenceCounter::default(),
            peer: None,
            unacked: ReliableWindow::default(),
            recent: RecentSequences::default(),
            pending_acks: VecDeque::new(),
            ack_at: now + ACK_INTERVAL,
            bytes_since_ack: 0,
            handshake,
            arrival,
            arrived: false,
            root_arrival: None,
            connection_opened: None,
            arrival_completion: None,
            timing,
            rto: timing.default_rto,
            resend_at: now + RESEND_INTERVAL,
            ping_at: now + PING_INTERVAL,
            ping_sequence: 0,
            last_ping: None,
            ping_ms: 20,
            last_received: now,
            last_oldest: 0,
            paused: false,
            udp: None,
            published_unacked: 0,
            pending_land: VecDeque::new(),
            pending_wind: None,
            staged_overlay,
            staged_land,
            pending_task: VecDeque::new(),
            pending_teleports: 0,
            pending_chat: None,
            chat: None,
            pending_hub: None,
            teleport_seat: None,
            home_source: None,
            home_reads: Arc::new(AtomicUsize::new(0)),
            in_transit: false,
            leave: false,
            hop_agent: Uuid::nil(),
            source_hop,
            hop_tx,
            hop_rx,
            return_slot,
            login_scene: None,
            group: None,
            always_run: None,
            pending_update: None,
            pending_set_appearance: None,
            pending_animations: VecDeque::new(),
            return_wait: false,
            return_started: false,
            throttle,
            throttle_clock,
            feed,
            queue_empty_at: now,
            handshake_reply: None,
            names: None,
            map_blocks: None,
            derez: HashMap::new(),
            image_seq: ImageSequences::default(),
            bake: None,
            viewer_agent: Uuid::nil(),
            viewer_session: Uuid::nil(),
            wearables_due: VecDeque::new(),
        })
    }

    #[cfg(test)]
    fn advance_throttle(&mut self, by: Duration) {
        self.throttle_clock.advance(by);
    }

    /// Publish this circuit's window length onto the shared gauge.
    /// The gauge is the sum of these contributions. Drop clears this one.
    fn publish_unacked(&mut self) {
        self.set_unacked_gauge(u64::try_from(self.unacked.len()).unwrap_or(u64::MAX));
    }

    fn set_unacked_gauge(&mut self, waiting: u64) {
        let previous = self.published_unacked;
        if let Some(udp) = &self.udp {
            if waiting > previous {
                udp.unacked.fetch_add(waiting - previous, Ordering::Relaxed);
            } else if waiting < previous {
                udp.unacked.fetch_sub(previous - waiting, Ordering::Relaxed);
            }
        }
        self.published_unacked = waiting;
    }
    fn time_until_work(&self) -> Duration {
        let now = Instant::now();
        let mut wait = self.resend_at.saturating_duration_since(now);
        if let Some(due) = self.wearables_due.front() {
            wait = wait.min(due.saturating_duration_since(now));
        }
        if self.peer.is_some() {
            wait = wait.min(self.ping_at.saturating_duration_since(now));
            if !self.pending_acks.is_empty() {
                wait = wait.min(self.ack_at.saturating_duration_since(now));
            }
            if self.unacked.len() <= ACK_STALL {
                let throttle_now = self.throttle_clock.now_secs();
                if !self.pending_land.is_empty() {
                    wait = wait.min(self.throttle.wait(LAND, throttle_now));
                }
                if self.pending_wind.is_some() {
                    wait = wait.min(self.throttle.wait(WIND, throttle_now));
                }
                if !self.pending_task.is_empty() {
                    wait = wait.min(self.throttle.wait(TASK, throttle_now));
                }
                if self.pending_task.len() < QUEUE_EMPTY_BELOW
                    && self
                        .feed
                        .as_ref()
                        .is_some_and(|feed| feed.updates.has_updates())
                {
                    wait = wait.min(self.queue_empty_at.saturating_duration_since(now));
                }
            }
        }
        wait
    }
    async fn maintain(&mut self, sock: &impl DatagramIo) -> Result<(), CircuitError> {
        self.flush_motion();
        self.drain_hop(sock).await?;
        self.drain_map_blocks().await?;
        if self.leave {
            return Err(CircuitError::Departed);
        }
        let now = Instant::now();
        if now >= self.resend_at {
            self.resend_at = now + RESEND_INTERVAL;
            let timeout = if self.paused {
                self.timing.paused_ack_timeout
            } else {
                self.timing.ack_timeout
            };
            // AckTimeout starts when the viewer is mapped, which is when C#
            // constructs LLUDPClient inside HandleUseCircuitCode. LoginConnectWait
            // owns an unopened ViaLogin circuit. serve_one has no peer until then
            // either, so it does not inherit a timeout from the moment serving began.
            if let Some(peer) = self.peer
                && now.duration_since(self.last_received) > timeout
            {
                self.send_disable(sock, peer).await?;
                return Err(CircuitError::Timeout);
            }
            if let Some(peer) = self.peer {
                if !self.unacked.is_empty() {
                    self.last_oldest = self.unacked.oldest_or(self.last_oldest);
                }
                let batch = self.unacked.poll_uncommitted(now.into_std(), self.rto);
                let mut resent = 0_u64;
                let mut held = false;
                for seq in batch.due {
                    let Some(payload) = self.unacked.payload(seq) else {
                        continue;
                    };
                    let size = packet::raw_len(&payload.bytes, payload.coding == Coding::Zero);
                    if !self
                        .throttle
                        .try_spend(RESEND, size, self.throttle_clock.now_secs())
                    {
                        held = true;
                        break;
                    }
                    let bytes = wire(payload, seq, true, true);
                    self.unacked.commit_resend(seq, now.into_std());
                    let _ = sock.send_to(&bytes, peer).await;
                    resent = resent.saturating_add(1);
                }
                if held {
                    let ready = self.throttle.wait(RESEND, self.throttle_clock.now_secs());
                    let sooner = now + ready;
                    if sooner < self.resend_at {
                        self.resend_at = sooner;
                    }
                }
                if let Some(udp) = &self.udp {
                    udp.resends.fetch_add(resent, Ordering::Relaxed);
                }
                self.publish_unacked();
            }
        }
        let Some(peer) = self.peer else {
            return Ok(());
        };
        if Instant::now() >= self.ack_at {
            self.flush_acks(sock, peer).await?;
        }
        if now >= self.ping_at {
            self.ping_at = now + PING_INTERVAL;
            self.send_ping(sock, peer).await?;
        }
        self.take_initial_land();
        self.take_terrain_patches();
        self.drain_land(sock, peer).await?;
        self.take_wind();
        self.drain_wind(sock, peer).await?;
        self.take_avatar_packets()?;
        self.release_wearables(now)?;
        self.drain_task(sock, peer).await?;
        if self.take_entity_updates()? {
            self.drain_task(sock, peer).await?;
        }
        Ok(())
    }

    /// Other avatars' full updates, appearances and kills, which C# writes
    /// straight onto the task outbox, behind what is already there. Only
    /// while the waiting task packets and the unacknowledged ones leave room
    /// in the reliable window: a viewer that stops acknowledging leaves them
    /// in the feed, whose bound (`region.avatar-packets`) then applies.
    fn take_avatar_packets(&mut self) -> Result<(), CircuitError> {
        let Some(feed) = self.feed.as_ref() else {
            return Ok(());
        };
        let room = MAX_UNACKED.saturating_sub(self.pending_task.len() + self.unacked.len());
        if room == 0 {
            return Ok(());
        }
        for packet in feed.updates.take_avatar_packets(room) {
            let payload = match &packet {
                AvatarPacket::CameraConstraint(packet) => encode_payload(packet)?,
                AvatarPacket::Full(update) => encode_payload(update)?,
                AvatarPacket::Appearance(appearance) => encode_payload(appearance)?,
                AvatarPacket::Kill(kill) => encode_payload(kill)?,
                AvatarPacket::Animation(animation) => encode_payload(animation)?,
                // `CoarseLocationUpdateHeader` leaves the reliable flag off.
                AvatarPacket::Coarse(coarse) => Payload {
                    reliable: false,
                    ..encode_payload(coarse)?
                },
                // `SendAlertMessage` is reliable and not zero-coded.
                AvatarPacket::Alert(alert) => encode_payload(alert)?,
                // `SendAgentAlertMessage` is reliable and not zero-coded
                // (`LLClientView.cs` 3232–3243), on the task category like
                // the chat seat's alert (`SendAgentAlertMessage` queues on
                // the task category).
                AvatarPacket::AgentAlert(alert) => encode_payload(alert)?,
                // `SendSimStats` writes the buffer with `SendUDPPacket`, so
                // the reliable flag stays off.
                AvatarPacket::SimStats(stats) => Payload {
                    reliable: false,
                    ..encode_payload(stats.as_ref())?
                },
                // `UpdateCreateInventoryItemPacket`'s constructor sets both
                // the reliable flag and zero coding, as the template says.
                AvatarPacket::CreateUpdate(packet) => encode_payload(packet.as_ref())?,
                // The walk's packets set `Header.Zerocoded` themselves
                // (`LLClientView.cs` 2706 and 2748) and go out through
                // `OutPacket` on the `Asset` category, reliable and
                // zero-coded as the template marks 281. Ferroan's circuit
                // carries them on the task outbox, the Q213 deviation.
                AvatarPacket::BulkUpdate(packet) => encode_payload(packet.as_ref())?,
                // `SendEconomyData` sets the reliable flag and the packet is
                // zero-coded (`LLClientView.cs` 3062–3088), as the template
                // says.
                AvatarPacket::EconomyData(packet) => encode_payload(packet)?,
                // `SendMoneyBalance` writes a reliable zero-coded reply
                // (2320–2338), as the template says.
                AvatarPacket::MoneyBalanceReply(packet) => encode_payload(packet)?,
                // `SendInstantMessage` builds the packet by hand, so the
                // template's zero coding does not apply (Q625).
                AvatarPacket::InstantMessage(packet) => im_payload(packet.as_ref())?,
                // `SendPayPrice` writes the reply on the task category
                // (2339–2371). The packet class defaults the reliable flag
                // on and the template leaves it unencoded, so the default
                // `encode_payload` gives — reliable, plain coding — is the
                // wire's, as the capture records.
                AvatarPacket::PayPriceReply(packet) => encode_payload(packet)?,
                // `SendRegionInfoToEstateMenu` ends with
                // `OutPacket(rinfopack, ThrottleOutPacketType.Task)`
                // (`LLClientView.cs` 6676), which is the task outbox and
                // reliable, and the template marks 142 `Zerocoded`, so
                // `encode_payload`'s two rules both apply as written.
                // `AgentData.SessionID` is `SessionId` (6640), the
                // circuit's own session, which the frame does not hold;
                // `viewer_session` is seated at `UseCircuitCode` from
                // `CircuitExpect.session_id`, and the frame only queues this
                // packet for a viewer whose circuit is open.
                AvatarPacket::RegionInfo(packet) => {
                    // The arm binds a shared reference, so this clones the
                    // message and not the box: `**packet` is the `RegionInfo`
                    // and `encode_payload` takes `&M`.
                    let mut stamped = (**packet).clone();
                    stamped.agent_data.session_id = self.viewer_session;
                    encode_payload(&stamped)?
                }
                // `SendEstateCovenantInformation` (Q724) writes the packet
                // with `OutPacket` on the `Task` category
                // (`LLClientView.cs` 6688), like `RegionInfo` above, but the
                // template marks 204 `Unencoded` and the packet class leaves
                // `Header.Zerocoded` off, so `encode_payload`'s coding rule
                // gives plain and its reliable rule gives the reliable flag
                // the packet class sets. The packet carries no `AgentData`, so
                // there is no session to stamp.
                AvatarPacket::EstateCovenantReply(packet) => encode_payload(packet.as_ref())?,
                // `SendEstateList` (Q617) ends with
                // `OutPacket(packet, ThrottleOutPacketType.Task)`
                // (`LLClientView.cs` 6562–6563), which is the task outbox and
                // reliable, and the template marks 260 `Zerocoded`, so
                // `encode_payload`'s two rules both apply as written.
                // `AgentData.SessionID` is `SessionId` (6519), the circuit's
                // own session, which the frame does not hold; the frame built
                // the packet for the viewer whose circuit is open.
                AvatarPacket::EstateAccessList(packet) => {
                    let mut stamped = (**packet).clone();
                    stamped.agent_data.session_id = self.viewer_session;
                    encode_payload(&stamped)?
                }
                // `SendRegionHandshake` (Q621) writes the same packet the
                // login send does, from `RegionHandshakeHeader`
                // (`LLClientView.cs` 921–927: reliable and zero-coded, id 148)
                // and `m_udpServer.SendUDPPacket` at 1049, so
                // `encode_payload`'s two rules give the wire's bytes. The
                // packet carries no `AgentData`, so there is no session to
                // stamp. The pin's throttle category is `Unknown`, which this
                // circuit does not model; the task outbox carries it as it
                // carries `CreateUpdate` and `BulkUpdate` (Q213, Q683).
                AvatarPacket::RegionHandshake(packet) => encode_payload(packet.as_ref())?,
                // `ClientSendDetailedEstateData` (Q715): the estate floater's
                // reply, one packet at a time, reliable and zero-coded as the
                // template marks 260 and as both builders' `OutPacket` on the
                // task category writes it (`LLClientView.cs` 6563 and 6724).
                // `SendEstateList` sets `AgentData.SessionID = SessionId`
                // (6519) and `SendDetailedEstateData` sets no agent id and no
                // session (6698-6701), so the two are told apart by the method
                // name the pin's own builders write, and only the `setaccess`
                // packets take this circuit's session. The frame holds no
                // viewer's session, as it holds none for `RegionInfo`.
                AvatarPacket::EstateOwnerMessage(packet) => {
                    let mut stamped = (**packet).clone();
                    if stamped.method_data.method.as_slice()
                        == ferroan_scene::estate_floater::METHOD_SET_ACCESS
                    {
                        stamped.agent_data.session_id = self.viewer_session;
                    }
                    encode_payload(&stamped)?
                }
                // `SendParcelMediaUpdate` (Q661) writes the packet with
                // `OutPacket` on the `Task` category
                // (`LLClientView.cs` 13096), and the template marks 420
                // `Unencoded` (`message_template.msg` 8991). The pin's own
                // packet class sets `Header.Reliable` and leaves `Zerocoded`
                // clear, so `encode_payload`'s two rules give the wire's bytes
                // as they do for `EstateCovenantReply` above; the captured
                // datagram in `fixtures/parcel-media` carries the `0x40`
                // reliable flag and no zero coding. Neither packet carries an
                // `AgentData`, so there is no session to stamp.
                AvatarPacket::ParcelMediaUpdate(packet) => encode_payload(packet.as_ref())?,
                // `SendParcelMediaCommand` (Q661) is the same shape: the `Task`
                // category (13078), 419 marked `Unencoded` (8978), the packet
                // class reliable and not zero-coded.
                AvatarPacket::ParcelMediaCommandMessage(packet) => encode_payload(packet.as_ref())?,
                // `SendHealth` writes the `HealthMessage` through `OutPacket`,
                // which is reliable, and the template declares it zerocoded.
                AvatarPacket::Health(health) => {
                    encode_payload(&ferroan_protocol::msgs::HealthMessage {
                        health_data: ferroan_protocol::msgs::health_message::HealthData {
                            health: *health,
                        },
                    })?
                }
                // `SendSitResponse` writes the reply on the task throttle
                // (3498-3512); the template declares it trusted and zero-coded.
                AvatarPacket::SitResponse(packet) => encode_payload(packet)?,
                // `SendBlueBoxMessage`'s packet is hand-built, and its header
                // sets the reliable flag only — "not doing spec zeroencode on
                // this" (`LLClientView.cs` 1160–1165) — so the template's
                // zerocoding is overridden to plain.
                AvatarPacket::BlueBox(message) => Payload {
                    coding: Coding::Plain,
                    ..encode_payload(message)?
                },
                // `SendInventoryUpdate` writes the `InventoryDescendents`
                // packet reliable through `OutPacket` (2432–2495), and the
                // template declares it zerocoded, so the default
                // `encode_payload` gives is the wire's.
                AvatarPacket::Descendents(packet) => encode_payload(packet.as_ref())?,

                // `SendParcelOverlay` (Q647): the same reliable, zero-coded
                // encoding the arrival path stages with, per 1024-cell chunk.
                AvatarPacket::ParcelOverlay { sequence_id, data } => {
                    let mut message = ParcelOverlay::default();
                    message.parcel_data.sequence_id = *sequence_id;
                    message.parcel_data.data = data.to_vec();
                    encode_payload(&message)?
                }
                // `SendParcelDwellReply` (Q654): the frame's answer to the
                // viewer's `ParcelDwellRequest`. The template leaves 219
                // `Trusted Unencoded`, so `encode_payload`'s reliable, plain
                // coding is the wire's, as the capture records.
                AvatarPacket::ParcelDwellReply(packet) => encode_payload(packet)?,
                // `SendParcelInfo` writes the reply through `OutPacket` on
                // the land category (`LLClientView.cs` 3868), which is
                // reliable, and the template marks packet 55 `Zerocoded`, so
                // `encode_payload`'s two default rules both apply as written.
                // The category deviation is `ParcelOverlay`'s: the avatar
                // outbox carries it.
                AvatarPacket::ParcelInfoReply(packet) => encode_payload(packet.as_ref())?,
                // `SendTriggeredSound` is `OutPacket` on the task category, and
                // the generated `SoundTriggerPacket` sets `Header.Reliable`
                // while leaving `Zerocoded` clear, so `encode_payload`'s
                // defaults are the pin's.
                AvatarPacket::TriggeredSound(sound) => encode_payload(sound)?,
                // `SendLandAccessListData` (Q651): `LLClientView.cs` 6916-6917
                // zero-codes the packet and writes it on the task category;
                // the packet class defaults the reliable flag (probed from
                // UtopiaSkye.OpenMetaverse 1.2.9), which is the default
                // `encode_payload` gives, and the template marks 216 zerocoded.
                // This is the one avatar packet whose size depends on stored
                // state. The pin does not drop an oversized reply: the packet
                // class sets `HasVariableBlocks` (libopenmetaverse
                // `_Packets_.cs` 38612), so `OutPacket`'s `SendPacket` splits
                // one whose length plus 20 passes the 1400 MTU
                // (`LLUDPServer.cs` 691-692, 694, 701) into datagrams of at
                // most `Packet.MTU` 1200 (`_Packets_.cs` 693, 38687) — a
                // 56-block bucket or larger leaves the pin as several. This
                // crate does not split messages (`docs/PROTOCOL.md`), so a
                // bucket past `udp.datagram` refuses here with the readout and
                // the circuit stays up, the shape `answer_cached_texture` runs
                // and the divergence `docs/found/Q651.md` records. TB123 and
                // D93 are the full and compressed update parts, not this
                // packet, and `SendPacketData`'s zero-encode catch clears the
                // flag and sends the raw body rather than dropping
                // (`LLUDPServer.cs` 786-793, the clear at 792).
                AvatarPacket::AccessListReply(packet) => match encode_payload(packet) {
                    Err(CircuitError::TooLarge) => continue,
                    Ok(payload) => payload,
                    Err(error) => return Err(error),
                },
                // `SendAttachedSoundGainChange` (`LLClientView.cs` 3341–3348)
                // is `OutPacket` on the same task category and sets no header
                // field either, so the generated packet's defaults are the
                // wire's and `encode_payload` needs no override.
                AvatarPacket::AttachedSoundGainChange(change) => encode_payload(change)?,

                // `SendForceClientSelectObjects` (Q705): one chunk of the forced
                // local ids, `LLClientView.cs` 6920-6962. The pin sets
                // `Header.Zerocoded` on every chunk (6959) and never clears the
                // reliable bit the constructed header carries, which
                // `SendPacketData` reads out of the flag byte to install
                // `ResendUnacked` (820-821); `encode_payload`'s default
                // `reliable: true` is that bit. It keeps the zero coding only
                // when it is not longer (`LLUDPServer.cs` 774-783), so the
                // circuit zero-codes as the terse update does (1520-1521) and
                // `build_raw` clears the flag when coding does not help.
                AvatarPacket::ForceObjectSelect {
                    reset_list,
                    local_ids,
                } => {
                    let mut message = ForceObjectSelect::default();
                    message.header.reset_list = *reset_list;
                    message.data = local_ids
                        .iter()
                        .map(|local_id| force_object_select::Data {
                            local_id: *local_id,
                        })
                        .collect();
                    let mut payload = encode_payload(&message)?;
                    payload.coding = Coding::Zero;
                    payload
                }
            };
            // The pin writes the dwell reply on the land category
            // (`OutPacket(pd, ThrottleOutPacketType.Land)`,
            // `LLClientView.cs` 4437-4450), so it joins the land bucket the
            // arrival's land packets use; the other avatar packets ride the
            // task outbox. `drain_land` gates the bucket on its own throttle
            // and reliable window, as the pin's Land category does.
            if matches!(packet, AvatarPacket::ParcelDwellReply(_)) {
                self.pending_land.push_back(payload);
            } else {
                self.pending_task.push_back(payload);
            }
        }
        Ok(())
    }

    /// `BeginFireQueueEmpty` for the task category: when its outbox holds
    /// fewer than five packets and the feed has updates, at most every 20 ms,
    /// take what the task bucket drips in 30 ms and queue full, then compressed,
    /// then probes, then terse, then object animations, then plain material
    /// packets. True when packets were queued.
    fn take_entity_updates(&mut self) -> Result<bool, CircuitError> {
        let Some(feed) = self.feed.as_ref() else {
            return Ok(false);
        };
        let now = Instant::now();
        if self.unacked.len() > ACK_STALL
            || self.pending_task.len() >= QUEUE_EMPTY_BELOW
            || now < self.queue_empty_at
            || !feed.updates.has_updates()
        {
            return Ok(false);
        }
        self.queue_empty_at = now + QUEUE_EMPTY_INTERVAL;
        let budget = self.throttle.bytes_can_send(TASK, QUEUE_EMPTY_MS);
        let region_handle = self.arrival.region_handle;
        let room = MAX_UNACKED.saturating_sub(self.unacked.len() + self.pending_task.len());
        let crate::TaskPackets {
            full,
            compressed,
            probes,
            terse: blocks,
            materials,
            animations,
            kills,
        } = crate::TaskBatch::drain(feed.updates.as_ref(), region_handle, budget, room);
        let mut queued = !full.is_empty() || !compressed.is_empty() || !probes.is_empty();
        for bytes in full {
            self.pending_task.push_back(Payload {
                bytes,
                coding: Coding::Preencoded,
                reliable: true,
            });
        }
        for bytes in compressed {
            // CompressedObjectHeader sets the zero-code flag on an unencoded template.
            self.pending_task.push_back(Payload {
                bytes,
                coding: Coding::Preencoded,
                reliable: true,
            });
        }
        for bytes in probes {
            // ObjectUpdateCachedHeader is reliable and not zero-coded.
            self.pending_task.push_back(Payload {
                bytes,
                coding: Coding::Plain,
                reliable: true,
            });
        }
        let time_dilation = feed.updates.time_dilation();
        for packet in terse_packets(region_handle, &blocks, time_dilation) {
            // `terseUpdateHeader` zero-codes a message the template leaves plain.
            let mut payload = encode_payload(&packet)?;
            payload.coding = Coding::Zero;
            self.pending_task.push_back(payload);
            queued = true;
        }
        for bytes in animations {
            // `ObjectAnimationHeader` is reliable and not zero-coded.
            self.pending_task.push_back(Payload {
                bytes,
                coding: Coding::Plain,
                reliable: true,
            });
            queued = true;
        }
        for bytes in materials {
            // `GenericStreamingMessageHeader` is reliable and not zero-coded.
            self.pending_task.push_back(Payload {
                bytes,
                coding: Coding::Plain,
                reliable: true,
            });
            queued = true;
        }
        // `SendKillObject` runs at the end of `ProcessEntityUpdates`, before properties.
        for packet in kill_packets(&kills) {
            self.pending_task.push_back(encode_payload(&packet)?);
            queued = true;
        }
        // `HandleQueueEmpty` gives properties the same fresh task budget.
        let property_budget = self.throttle.bytes_can_send(TASK, QUEUE_EMPTY_MS);
        let properties = feed.updates.take_properties(property_budget);
        for bytes in properties.objects {
            self.pending_task.push_back(Payload {
                bytes,
                coding: Coding::Preencoded,
                reliable: true,
            });
            queued = true;
        }
        for bytes in properties.families {
            self.pending_task.push_back(Payload {
                bytes,
                coding: Coding::Zero,
                reliable: true,
            });
            queued = true;
        }
        Ok(queued)
    }

    /// `SendInitialData` asked for another pass. ViaLogin ignores it: the
    /// frame also withholds the request when the teleport flags are not zero.
    fn take_initial_land(&mut self) {
        let requested = self
            .feed
            .as_ref()
            .is_some_and(|feed| feed.updates.take_land_pass());
        if requested && land_at_initial(self.arrival.teleport_flags) {
            self.enqueue_staged_land();
        }
    }

    /// One terrain-and-overlay pass. Pin8 calls `SendLayerData` first, on a
    /// pool thread, then `SendLandParcelOverlay` on this thread. The capture's
    /// socket shows the overlay ahead of the first land terrain datagram, so
    /// the FIFO is overlay chunks, then the staged patches.
    fn enqueue_staged_land(&mut self) {
        self.pending_land
            .extend(self.staged_overlay.iter().cloned());
        self.pending_land.extend(self.staged_land.iter().cloned());
    }

    async fn drain_land(
        &mut self,
        sock: &impl DatagramIo,
        peer: SocketAddr,
    ) -> Result<(), CircuitError> {
        while !self.pending_land.is_empty() && self.unacked.len() <= ACK_STALL {
            let Some(payload) = self.pending_land.pop_front() else {
                break;
            };
            if !self.spend(LAND, &payload) {
                self.pending_land.push_front(payload);
                break;
            }
            self.send_payload(sock, peer, payload, true).await?;
        }
        Ok(())
    }

    /// The frame's terrain patches for this viewer, onto the land bucket.
    /// The pin's legacy `SendToClients` (`TerrainModule.cs` 1126-1165) sends
    /// one plain `SendLayerData` per changed patch to every client — the
    /// spiral's land path says "zero code is not as spec" (1783) and stays
    /// plain, like the arrival's own land packets — and each payload is
    /// reliable, so they join `pending_land` and ride out on the land
    /// bucket's ACK gate. The transfer waits on that same gate. `drain_land`
    /// sends while `unacked` is at or below `ACK_STALL`, and past it nothing
    /// leaves, so a viewer that stops acknowledging would otherwise leave
    /// patches piling onto `pending_land` with nothing draining it. They wait
    /// in the feed instead, where `region.terrain-patches` bounds them, the
    /// shape `take_avatar_packets` gives the avatar queue and
    /// `region.avatar-packets`. An encode failure already reported
    /// (`UDP_DATAGRAM`); a one-patch `LayerData` stays far under the bound.
    ///
    /// One pass moves at most the room the reliable window leaves, the cap
    /// `take_avatar_packets` computes for the avatar outbox: `pending_land` is
    /// a queue of its own and `drain_land` sends on the ack gate and the LAND
    /// budget, so a viewer whose acknowledgements or whose budget run slower
    /// than the frame's production would otherwise grow it past the feed's
    /// bound. What does not move stays in the feed, where
    /// `region.terrain-patches` bounds it and reports.
    fn take_terrain_patches(&mut self) {
        // The land bucket's ACK gate, the comparison `drain_land` sends on:
        // past the stall nothing leaves, so moving patches now would only grow
        // a queue nothing drains. They stay in the feed, bounded there.
        if self.unacked.len() > ACK_STALL {
            return;
        }
        // The room left under the reliable window over what the land bucket
        // already holds — the arrival's own land packets and the overlay chunks
        // ride ahead of these — the same subtraction `take_avatar_packets`
        // makes for the task outbox.
        let room = MAX_UNACKED.saturating_sub(self.pending_land.len() + self.unacked.len());
        if room == 0 {
            return;
        }
        let layers = self
            .feed
            .as_ref()
            .map(|feed| feed.updates.take_terrain_patches(room))
            .unwrap_or_default();
        for layer in layers {
            let mut message = LayerData::default();
            message.layer_id.type_ = layer.kind;
            message.layer_data.data = layer.data;
            if let Ok(payload) = encode_payload(&message) {
                self.pending_land.push_back(payload);
            }
        }
    }

    /// The frame's wind `LayerData` for this viewer, onto the wind slot.
    /// `SendWindData` writes the cached packet on every wind update; the
    /// packet is reliable and zero-coded like the pin's, and a slot that
    /// waits on the wind bucket is replaced by the next update: wind is a
    /// state broadcast and the viewer keeps the newest. An encode failure
    /// already reported (`UDP_DATAGRAM`); a 16×16 wind packet stays far under
    /// the datagram bound.
    fn take_wind(&mut self) {
        let Some(feed) = self.feed.as_ref() else {
            return;
        };
        let Some(packet) = feed.updates.take_wind() else {
            return;
        };
        let mut message = LayerData::default();
        message.layer_id.type_ = packet.kind;
        message.layer_data.data = packet.data;
        if let Ok(mut payload) = encode_payload(&message) {
            // `SendWindData` sets `Header.Zerocoded = true` (LLClientView.cs
            // 1937) although the template leaves LayerData unencoded — the
            // spiral land path says "zero code is not as spec" (1783) and
            // stays plain. `build_raw` keeps the flag only when zero-encoding
            // is no larger, exactly as `SendPacketData` decides.
            //
            // The packet is reliable. `CreateLayerDataPacketStandardSize`
            // constructs it with `new LayerDataPacket { ... }`
            // (TerrainCompressor.cs 69) and that generated header carries
            // `Reliable = true` with `Zerocoded = false` (measured on
            // UtopiaSkye.OpenMetaverse 1.2.9, libopenmetaverse a3596616);
            // `SendWindData` sets only the zero-code bit and never clears the
            // reliable one, so `LLUDPServer.SendPacketData` reads
            // `MSG_RELIABLE` out of the flag byte and installs
            // `ResendUnacked` (LLUDPServer.cs 820–821). The wind oracle
            // records the constructed header, and the circuit test asserts
            // both flags on the datagram that leaves.
            payload.coding = Coding::Zero;
            payload.reliable = true;
            self.pending_wind = Some(payload);
        }
    }

    async fn drain_wind(
        &mut self,
        sock: &impl DatagramIo,
        peer: SocketAddr,
    ) -> Result<(), CircuitError> {
        // Reliable, like the land path: the wind bucket gates the packet until
        // it is waiting, and the retry window then decides when it may leave,
        // stalling at `ACK_STALL` rather than answering `TooManyUnacked` from
        // `send_payload` for a viewer that has stopped acknowledging.
        while self.pending_wind.is_some() && self.unacked.len() <= ACK_STALL {
            let Some(payload) = self.pending_wind.take() else {
                break;
            };
            if !self.spend(WIND, &payload) {
                self.pending_wind = Some(payload);
                break;
            }
            // The payload carries the flag `take_wind` set from the pin's
            // header, so a wrong value there leaves the wire wrong and the
            // test red, as `drain_task` reads it too.
            let reliable = payload.reliable;
            self.send_payload(sock, peer, payload, reliable).await?;
        }
        Ok(())
    }

    async fn drain_task(
        &mut self,
        sock: &impl DatagramIo,
        peer: SocketAddr,
    ) -> Result<(), CircuitError> {
        while !self.pending_task.is_empty() && self.unacked.len() <= ACK_STALL {
            let Some(payload) = self.pending_task.pop_front() else {
                break;
            };
            if !self.spend(TASK, &payload) {
                self.pending_task.push_front(payload);
                break;
            }
            if self.pending_teleports > 0
                && ferroan_protocol::MsgId::decode(&payload.bytes)
                    .is_ok_and(|(id, _)| id == TeleportLocal::ID)
            {
                self.pending_teleports -= 1;
            }
            let reliable = payload.reliable;
            self.send_payload(sock, peer, payload, reliable).await?;
        }
        Ok(())
    }

    /// True when this category can carry `payload` right now. The size is the
    /// reliable datagram that would leave, including the header.
    fn spend(&mut self, category: usize, payload: &Payload) -> bool {
        let size = packet::raw_len(&payload.bytes, payload.coding == Coding::Zero);
        self.throttle
            .try_spend(category, size, self.throttle_clock.now_secs())
    }

    fn enqueue_task<M: Msg>(&mut self, message: &M) -> Result<(), CircuitError> {
        self.pending_task.push_back(encode_payload(message)?);
        if M::ID == TeleportLocal::ID {
            self.pending_teleports += 1;
        }
        Ok(())
    }

    /// `UseCircuitCode` seats the constructor wearables unless arrival supplied
    /// a snapshot, and never replaces one already seated.
    fn seat_bake(&mut self, expect: &CircuitExpect) {
        self.viewer_agent = expect.agent_id;
        self.viewer_session = expect.session_id;
        if self.bake.is_none() {
            self.bake = Some(
                self.arrival
                    .bake
                    .clone()
                    .unwrap_or_else(crate::viewer_bakes::BakeSnapshot::constructor),
            );
        }
    }

    /// `HandlerAgentSetAppearance` (`LLClientView.cs` 9332): read the size, the
    /// visual-parameter bytes and the texture entry, and post them to the frame
    /// as `Client_OnSetAppearance`. `SerialNum` is not read (C# ignores it) and
    /// `WearableData` is not read here (it feeds `UpdateBakedTextureCache`,
    /// which is not ported — D171; see `docs/found/Q52.md`). The packet is bounded by
    /// the datagram and zero-expansion limits, and the texture entry again by
    /// `texture.bytes` when the frame applies it.
    ///
    /// A full inbound queue keeps the latest post instead of dropping it, as it
    /// keeps [`Self::always_run`] and [`Self::pending_update`] (D39: a refused
    /// no-answer post waits on its circuit, the latest only). C# never drops it:
    /// `HandlerAgentSetAppearance` invokes `OnSetAppearance` from the packet
    /// handler, and a viewer sends `AgentSetAppearance` once per bake and does
    /// not resend, so a drop would leave the grey or Ruth avatar this row exists
    /// to fix until the next outfit change.
    fn forward_set_appearance(&mut self, expect: &CircuitExpect, appearance: &AgentSetAppearance) {
        if self.login_scene.is_none() {
            return;
        }
        let size = appearance.agent_data.size;
        self.pending_set_appearance = Some((
            expect.agent_id,
            ferroan_scene::set_appearance::SetAppearanceInput {
                size: [size.x, size.y, size.z],
                visual_params: appearance
                    .visual_param
                    .iter()
                    .map(|param| param.param_value)
                    .collect(),
                texture_entry: appearance.object_data.texture_entry.clone(),
            },
        ));
        self.flush_motion();
    }

    /// `Client_OnRequestWearables` starts one delayed reply. Past eight waiting
    /// fires the newest request is dropped.
    fn note_wearables(&mut self, expect: &CircuitExpect) {
        self.viewer_agent = expect.agent_id;
        self.viewer_session = expect.session_id;
        if self.wearables_due.len() >= MAX_PENDING_WEARABLES {
            ferroan_diag::drop_bound(
                UDP_WEARABLES_PENDING,
                Kind::Hard,
                MAX_PENDING_WEARABLES as u64,
                self.wearables_due.len() as u64 + 1,
                "wearables",
            );
            return;
        }
        self.wearables_due
            .push_back(Instant::now() + WEARABLES_DELAY);
    }

    /// Send the seated wearables once the four second delay has passed.
    /// A missing snapshot, including a far hop, sends nothing.
    fn release_wearables(&mut self, now: Instant) -> Result<(), CircuitError> {
        while self.wearables_due.front().is_some_and(|due| *due <= now) {
            self.wearables_due.pop_front();
            let Some(snapshot) = self.bake.clone() else {
                continue;
            };
            // The login list is still unbounded across slots. A reply past
            // `udp.datagram` is refused and the circuit stays up.
            if let Err(error) = self.enqueue_task(&wearables_update(
                self.viewer_agent,
                self.viewer_session,
                &snapshot,
            )) && !matches!(error, CircuitError::TooLarge)
            {
                return Err(error);
            }
        }
        Ok(())
    }

    /// `HandleAgentTextureCached` forces zerocode. `SendPacketData` keeps the
    /// coded form only when it is not larger, so a larger body stays plain.
    fn enqueue_forced_zerocode<M: Msg>(&mut self, message: &M) -> Result<(), CircuitError> {
        let mut writer = Writer::new();
        M::ID.encode(&mut writer.buf);
        message.encode_body(&mut writer);
        if writer.buf.len() + packet::HEADER_SIZE > MAX_DATAGRAM {
            ferroan_diag::refuse(
                UDP_DATAGRAM,
                Kind::Hard,
                MAX_DATAGRAM as u64,
                (writer.buf.len() + packet::HEADER_SIZE) as u64,
                "udp",
            );
            return Err(CircuitError::TooLarge);
        }
        let mut probe = Vec::new();
        packet::build_raw(&writer.buf, true, 0, true, false, &[], &mut probe);
        let coding = if probe
            .first()
            .is_some_and(|flags| flags & ferroan_protocol::PacketFlags::ZEROCODED != 0)
        {
            Coding::Zero
        } else {
            Coding::Plain
        };
        self.pending_task.push_back(Payload {
            bytes: writer.buf,
            coding,
            reliable: true,
        });
        Ok(())
    }

    fn answer_cached_texture(
        &mut self,
        expect: &CircuitExpect,
        packet: &IncomingPacket,
    ) -> Result<(), CircuitError> {
        let Some(snapshot) = self.bake.clone() else {
            return Ok(());
        };
        let Ok(request) = packet.decode::<AgentCachedTexture>() else {
            return Ok(());
        };
        let queries: Vec<(Uuid, u8)> = request
            .wearable_data
            .iter()
            .map(|block| (block.id, block.texture_index))
            .collect();
        let message = cached_texture_response(
            expect.agent_id,
            expect.session_id,
            request.agent_data.serial_num,
            snapshot.cache.as_deref(),
            &queries,
        );
        // `OutPacket` splits a variable-block reply that does not fit one
        // datagram. A reply past `udp.datagram` is refused and the circuit stays up.
        match self.enqueue_forced_zerocode(&message) {
            Err(CircuitError::TooLarge) => Ok(()),
            other => other,
        }
    }

    /// `GroupsModule.OnAgentDataUpdateRequest`: with the groups module loaded,
    /// answer the viewer with the agent's active group through
    /// `SendAgentGroupDataUpdate`. The shipped configuration leaves the module
    /// unregistered and the frame answers [`SceneReply::Missing`], so the
    /// circuit sends nothing. A request for another agent is ignored; the
    /// packet ids were already checked, so this is the same-agent guard of
    /// `GroupsModule.cs` 310–321 kept for the frame's own filter.
    ///
    /// The bridge runs on a spawned task, never on this circuit's loop: the
    /// frame's answer waits on a remote `GETMEMBERSHIP` POST and an account
    /// POST with 30 s timeouts each. C# queues the handler the same way —
    /// `LLClientView.cs` 8568 registers it async and `ProcessPacketMethod`
    /// 795–806 runs it on the client's `m_asyncPacketProcess` job queue — so
    /// the packet loop keeps answering pings, resends, ACKs and `AgentUpdate`s
    /// while the lookups run. A finished answer returns on the bounded channel
    /// the serve loop reads, and [`Self::send_agent_data_update`] queues the
    /// 387. Past `client.group-updates` bridges in flight the request is
    /// dropped with a readout and that 386 gets no 387; an answer past a full
    /// channel is dropped with the same readout. C#'s job queue holds 5000
    /// jobs per client and drops past that (`JobEngine.cs` 66, 182–215); one
    /// Ferroan bridge holds two HTTP calls, so the per-circuit cap is much
    /// tighter.
    fn request_agent_data_update(
        &mut self,
        expect: &CircuitExpect,
        request: &AgentDataUpdateRequest,
    ) -> Result<(), CircuitError> {
        if !same_agent(
            request.agent_data.agent_id,
            request.agent_data.session_id,
            expect,
        ) {
            return Ok(());
        }
        let Some(scene) = self.login_scene.clone() else {
            return Ok(());
        };
        let Some(group) = self.group.clone() else {
            return Ok(());
        };
        let waiting = group.inflight.fetch_add(1, Ordering::AcqRel);
        if waiting >= MAX_GROUP_UPDATES {
            group.inflight.fetch_sub(1, Ordering::AcqRel);
            ferroan_diag::drop_bound(
                ferroan_diag::CLIENT_GROUP_UPDATES,
                Kind::Hard,
                MAX_GROUP_UPDATES as u64,
                waiting as u64 + 1,
                "groups",
            );
            return Ok(());
        }
        let agent = expect.agent_id;
        tokio::spawn(async move {
            // A closed circuit is not answered for; its serve loop has gone.
            if !group.tx.is_closed()
                && let Ok(SceneReply::AgentDataUpdate(data)) =
                    scene(agent, SceneCall::AgentDataUpdateRequest)
                        .reply()
                        .await
            {
                match group.tx.try_send(data) {
                    Ok(()) => {}
                    // The serve loop has stopped draining the channel.
                    Err(mpsc::error::TrySendError::Full(_)) => {
                        ferroan_diag::drop_bound(
                            ferroan_diag::CLIENT_GROUP_UPDATES,
                            Kind::Hard,
                            MAX_GROUP_UPDATES as u64,
                            MAX_GROUP_UPDATES as u64 + 1,
                            "groups",
                        );
                    }
                    Err(mpsc::error::TrySendError::Closed(_)) => {}
                }
            }
            group.inflight.fetch_sub(1, Ordering::AcqRel);
        });
        Ok(())
    }

    /// Build the 387 for a finished bridge answer and queue it on the task
    /// category; the serve loop's channel arm calls this.
    /// `LLClientView.SendAgentDataUpdate` 3162–3180 ends
    /// `OutPacket(sendAgentDataUpdate, ThrottleOutPacketType.Task)`. A reply
    /// past `udp.datagram` is refused and the circuit stays up; 387 is far
    /// below the cap.
    fn send_agent_data_update(
        &mut self,
        expect: &CircuitExpect,
        data: SceneAgentData,
    ) -> Result<(), CircuitError> {
        let mut reply = AgentDataUpdate::default();
        reply.agent_data.agent_id = expect.agent_id;
        // `LLClientView.SendAgentDataUpdate` sends the names through
        // `StringToBytes256`; the 255 byte cap keeps the reply inside one
        // datagram.
        reply.agent_data.first_name = string_to_bytes(&data.first_name, 255);
        reply.agent_data.last_name = string_to_bytes(&data.last_name, 255);
        reply.agent_data.group_title = string_to_bytes(&data.group_title, 255);
        reply.agent_data.group_name = string_to_bytes(&data.group_name, 255);
        reply.agent_data.active_group_id = data.active_group_id;
        reply.agent_data.group_powers = data.group_powers;
        if let Err(error) = self.enqueue_task(&reply)
            && !matches!(error, CircuitError::TooLarge)
        {
            return Err(error);
        }
        Ok(())
    }

    /// `SendNameReply` queues on the task category. Past
    /// `region.name-replies` waiting task packets the reply is dropped.
    fn enqueue_name(&mut self, id: Uuid, name: &UserName) -> Result<(), CircuitError> {
        if self.pending_task.len() >= MAX_NAME_REPLIES {
            ferroan_diag::drop_bound(
                ferroan_diag::REGION_NAME_REPLIES,
                Kind::Hard,
                MAX_NAME_REPLIES as u64,
                self.pending_task.len() as u64 + 1,
                "names",
            );
            return Ok(());
        }
        self.enqueue_task(&crate::names::name_reply(id, name))
    }

    /// `HandleMapBlockRequest` (`LLClientView.cs` 10693-10698) into
    /// `RequestMapBlocks` (`WorldMapModule.cs` 911-984). The queue belongs to
    /// the region's world map, so a second circuit for one agent shares it, and
    /// nothing is sent here: the worker answers on its own pass.
    fn request_map_blocks(&mut self, request: &MapBlockRequest) {
        let Some(map_blocks) = self.map_blocks.as_mut() else {
            return;
        };
        let data = MapBlockRequestData {
            min_x: request.position_data.min_x,
            max_x: request.position_data.max_x,
            min_y: request.position_data.min_y,
            max_y: request.position_data.max_y,
            flags: request.agent_data.flags,
        };
        map_blocks.request(data);
    }

    /// `HandleMapNameRequest` (`LLClientView.cs` 10700-10707) into
    /// `OnMapNameRequestHandler` (`MapSearchModule.cs` 96-163). The queue and
    /// the grid call belong to the region's world map, so nothing is sent
    /// here: the name worker answers on its own pass. The name field's raw
    /// bytes ride the request; the region-name substitution for an empty
    /// field is the world map's, which holds the region's name.
    fn request_map_name(&mut self, request: &MapNameRequest) {
        let Some(map_blocks) = self.map_blocks.as_mut() else {
            return;
        };
        map_blocks.request_name(&request.name_data.name, request.agent_data.flags);
    }

    /// `LLClientView.HandleUUIDNameRequest`: ignored while the avatar is on
    /// its way to another region, otherwise one lookup per block.
    fn request_names(&mut self, packet: &IncomingPacket) -> Result<(), CircuitError> {
        let Some(names) = self.names.clone() else {
            return Ok(());
        };
        if self.in_transit {
            return Ok(());
        }
        let Ok(request) = packet.decode::<UUIDNameRequest>() else {
            return Ok(());
        };
        for block in &request.uuid_name_block {
            if let Requested::Answered(name) = names.request(block.id) {
                self.enqueue_name(block.id, &name)?;
            }
        }
        Ok(())
    }
    async fn send_ping(
        &mut self,
        sock: &impl DatagramIo,
        peer: SocketAddr,
    ) -> Result<(), CircuitError> {
        if !self.unacked.is_empty() {
            self.last_oldest = self.unacked.oldest_or(self.last_oldest);
        }
        let ping = StartPingCheck {
            ping_id: start_ping_check::PingID {
                ping_id: self.ping_sequence,
                oldest_unacked: self.unacked.oldest_or(self.last_oldest),
            },
        };
        self.ping_sequence = self.ping_sequence.wrapping_add(1);
        self.send_message(sock, peer, &ping, false).await?;
        self.last_ping = Some(Instant::now());
        Ok(())
    }
    async fn send_message<M: Msg>(
        &mut self,
        sock: &impl DatagramIo,
        to: SocketAddr,
        message: &M,
        reliable: bool,
    ) -> Result<(), CircuitError> {
        self.send_payload(sock, to, encode_payload(message)?, reliable)
            .await
    }

    fn check_reliable_room(&self) -> Result<(), CircuitError> {
        if self.unacked.len() >= MAX_UNACKED {
            let count = self.unacked.len() as u64;
            ferroan_diag::observe(UDP_UNACKED, MAX_UNACKED as u64, count, "udp");
            ferroan_diag::refuse(UDP_UNACKED, Kind::Soft, MAX_UNACKED as u64, count, "udp");
            return Err(CircuitError::TooManyUnacked(self.unacked.len()));
        }
        Ok(())
    }

    async fn send_payload(
        &mut self,
        sock: &impl DatagramIo,
        to: SocketAddr,
        payload: Payload,
        reliable: bool,
    ) -> Result<(), CircuitError> {
        if reliable {
            self.check_reliable_room()?;
        }
        let seq = self.sequence.take();
        let bytes = wire(&payload, seq, reliable, false);
        // Like OpenSimUDPBase, retain the listener after a peer send error.
        // Reliable packets still enter the retry window when sending fails.
        let _ = sock.send_to(&bytes, to).await;
        if reliable {
            self.unacked
                .insert_until_ack(seq, payload, Instant::now().into_std())
                .map_err(|error| CircuitError::TooManyUnacked(error.count))?;
            self.publish_unacked();
        }
        Ok(())
    }
    async fn immediate_ack(sock: &impl DatagramIo, to: SocketAddr, sequence: u32) {
        let ack = PacketAck {
            omitted_trailing_blocks: 0,
            packets: vec![packet_ack::Packets { id: sequence }],
        };
        let mut bytes = Vec::new();
        // SendAckImmediate bypasses CurrentSequence: the default header is zero.
        packet::build_packet(&ack, 0, false, false, &[], &mut bytes);
        let _ = sock.send_to(&bytes, to).await;
    }
    async fn send_disable(
        &mut self,
        sock: &impl DatagramIo,
        to: SocketAddr,
    ) -> Result<(), CircuitError> {
        self.send_message(sock, to, &DisableSimulator::default(), true)
            .await
    }
    async fn send_kick(
        &mut self,
        sock: &impl DatagramIo,
        to: SocketAddr,
        expect: &CircuitExpect,
    ) -> Result<(), CircuitError> {
        // Scene.Kick sets TargetIP and TargetPort to 0. The historical capture's
        // loopback address is not what the pin writes.
        let mut kick = KickUser::default();
        kick.user_info.agent_id = expect.agent_id;
        kick.user_info.session_id = expect.session_id;
        kick.user_info.reason = ferroan_protocol::str_field("The simulator is going down.");
        self.send_message(sock, to, &kick, true).await
    }
    async fn finish_close(
        &mut self,
        sock: &impl DatagramIo,
        expect: &CircuitExpect,
        kind: CircuitStop,
    ) -> Result<(), CircuitError> {
        self.wearables_due.clear();
        self.bake = None;
        if let Some(peer) = self.peer {
            match kind {
                CircuitStop::Shutdown => {
                    self.send_kick(sock, peer, expect).await?;
                    self.send_disable(sock, peer).await?;
                }
                CircuitStop::Disable => {
                    self.send_disable(sock, peer).await?;
                }
                CircuitStop::Quiet => {}
            }
        }
        Err(CircuitError::Closed)
    }
    async fn flush_acks(
        &mut self,
        sock: &impl DatagramIo,
        to: SocketAddr,
    ) -> Result<(), CircuitError> {
        while !self.pending_acks.is_empty() {
            let n = self.pending_acks.len().min(ACKS_PER_PACKET);
            let ack = PacketAck {
                omitted_trailing_blocks: 0,
                packets: self
                    .pending_acks
                    .drain(..n)
                    .map(|id| packet_ack::Packets { id })
                    .collect(),
            };
            self.send_message(sock, to, &ack, false).await?;
        }
        self.ack_at = Instant::now() + ACK_INTERVAL;
        Ok(())
    }
    async fn handle(
        &mut self,
        sock: &impl DatagramIo,
        from: SocketAddr,
        expect: &CircuitExpect,
        packet: &IncomingPacket,
        wire_len: usize,
    ) -> Result<bool, CircuitError> {
        if self.peer.is_some_and(|peer| peer != from) {
            // SendAckImmediate answers UseCircuitCode before HandleUseCircuitCode
            // decides whether this endpoint may replace the mapped client.
            // The serve loop also keeps the datagram for the next serve: an ACK
            // alone would stop a reliable viewer from resending it.
            if packet.id == UseCircuitCode::ID {
                Self::immediate_ack(sock, from, packet.sequence).await;
            }
            return Ok(false);
        }
        if self.peer.is_none() {
            if packet.id != UseCircuitCode::ID {
                return Ok(false);
            }
            Self::immediate_ack(sock, from, packet.sequence).await;
            let Ok(code) = packet.decode::<UseCircuitCode>() else {
                return Ok(false);
            };
            if code.circuit_code.code != expect.circuit_code
                || !same_agent(code.circuit_code.id, code.circuit_code.session_id, expect)
            {
                return Ok(false);
            }
            self.peer = Some(from);
            self.seat_bake(expect);
            if let Some((hub, name)) = self.pending_chat.take() {
                self.chat = Some(hub.seat(expect.agent_id, name));
            }
            // A server-initiated teleport needs the opened peer to send on,
            // so the seat takes here too, the way the chat seat does. A
            // command the frame queued before this instant finds no seat and
            // the hub's deliver answers false; C#'s equivalent window — a
            // presence with no `ControllingClient` — answers silently as well
            // (`EntityTransferModule.TeleportHome` 1702-1709).
            if let Some(hub) = self.pending_hub.take() {
                self.teleport_seat = Some(hub.seat(expect.agent_id));
            }
            self.last_received = Instant::now();
            if let Some(connected) = self.connection_opened.take() {
                let _ = connected.send(());
            }
            if packet.reliable() {
                self.recent.note(packet.sequence);
            }
            let handshake = self
                .handshake
                .build(self.handshake.estate_owner == expect.agent_id, false);
            self.send_message(sock, from, &handshake, true).await?;
            return Ok(false);
        }
        // C# refreshes the mapped endpoint's inactivity clock before ID
        // validation, then validates agent/session IDs before applying ACKs.
        self.last_received = Instant::now();
        if !self.return_wait
            && self
                .return_slot
                .as_ref()
                .is_some_and(|slot| !slot.is_child())
        {
            self.return_started = false;
        }
        // Height callbacks remain planned. Arrival's circuit-code gate is
        // applied in the movement callback after normal ACK handling.
        if !valid_packet_ids(packet, expect) {
            return Ok(false);
        }
        self.unacked.acknowledge(packet.acks.iter().copied());
        if packet.id == PacketAck::ID
            && let Ok(ack) = packet.decode::<PacketAck>()
        {
            self.unacked
                .acknowledge(ack.packets.iter().map(|block| block.id));
        }
        self.publish_unacked();
        if packet.id == PacketAck::ID {
            return Ok(false);
        }
        if packet.reliable() {
            if self.pending_acks.len() == MAX_PENDING_ACKS {
                self.pending_acks.pop_front();
            }
            self.pending_acks.push_back(packet.sequence);
            self.bytes_since_ack = self.bytes_since_ack.saturating_add(wire_len);
            if self.bytes_since_ack > packet::MTU * 2 {
                self.bytes_since_ack -= packet::MTU * 2;
                self.flush_acks(sock, from).await?;
            }
            if !self.recent.note(packet.sequence) {
                return Ok(false);
            }
        }
        if packet.id == CompleteAgentMovement::ID {
            // LLClientView invokes CompleteMovement only for this circuit.
            // A root suppresses a second arrival. A child uses that packet to
            // become root, including on the circuit the source hop parked.
            if let Ok(movement) = packet.decode::<CompleteAgentMovement>()
                && movement.agent_data.circuit_code == expect.circuit_code
            {
                // The pin's event fires for every matching packet, before the
                // root-or-child dispatch below and with no dedup
                // (`LLClientView.cs` 9456–9463), so the region's arrival
                // listener sees a view child's packet and a second root packet
                // exactly as it sees the first root's. A full or closed channel
                // drops the event and the UDP loop moves on: a dropped firing
                // costs nothing, because the region's wiring holds its fetch
                // back while the forward delivers nothing
                // (`ferroan-region`'s `hg_arrival.rs`), so no firing consumes
                // the stored set, and once the fetch runs again the rows a
                // dropped firing would have answered stay for a later arrival
                // (`OfflineIMService.cs` 104–105, 116–117), and the first
                // firing cannot be dropped because the channel starts empty.
                // Only a full channel is the bound the
                // `docs/limits/region.movement-listener.md` entry names, and
                // only its drop carries the `region.movement-listener`
                // readout: the channel's configured depth as the bound and one
                // past it as the value, because `Sender::capacity` is the
                // remaining capacity and reads 0 at the instant the full send
                // failed. A closed channel's listener is gone rather than
                // full, its drop is not a bound hit, and nothing is reported.
                if let Some(listener) = self.arrival.movement.as_ref()
                    && let Err(mpsc::error::TrySendError::Full(_)) =
                        listener.try_send(MovementComplete)
                {
                    let configured = listener.max_capacity() as u64;
                    ferroan_diag::drop_bound(
                        REGION_MOVEMENT_LISTENER,
                        Kind::Hard,
                        configured,
                        configured + 1,
                        "movement",
                    );
                }
                let view = self.return_slot.as_ref().is_some_and(|slot| slot.is_view());
                let child = self
                    .return_slot
                    .as_ref()
                    .is_some_and(|slot| slot.is_child());
                if view {
                    // A Default-flag child stays a child. No AgentMovementComplete
                    // and no root report. CompleteMovement returns before MakeRootAgent
                    // when the view child never receives AgentData.
                    self.arrived = true;
                } else if child && !self.return_started {
                    let parked = self.arrived;
                    self.return_started = true;
                    self.arrived = true;
                    if parked {
                        // The viewer does not send UseCircuitCode again. It
                        // still requires a fresh handshake for this arrival.
                        let handshake = self
                            .handshake
                            .build(self.handshake.estate_owner == expect.agent_id, false);
                        self.send_message(sock, from, &handshake, true).await?;
                    }
                    self.return_wait = true;
                } else if !self.arrived {
                    // MakeRootAgent marks the child->root transition and triggers
                    // its detectors before CompleteMovement sends the arrival.
                    // Reserve the transition before starting service reporting so
                    // duplicates cannot produce a second notification or packet.
                    self.arrived = true;
                    if let Some(notify) = self.root_arrival.take() {
                        let (completed, completion) = oneshot::channel();
                        let _ = notify.send(RootArrival {
                            completed,
                            position: self.arrival.position,
                        });
                        self.arrival_completion = Some(completion);
                    } else {
                        self.send_arrival(sock, from, expect).await?;
                    }
                }
            }
        } else if packet.id == AgentPause::ID {
            self.paused = true;
        } else if packet.id == AgentResume::ID {
            self.paused = false;
            self.send_ping(sock, from).await?;
        } else if packet.id == CompletePingCheck::ID {
            if packet.decode::<CompletePingCheck>().is_ok()
                && let Some(sent) = self.last_ping
            {
                // Pinned C# uses the most recent ping timestamp without matching
                // PingID, ACK RTT samples, Karn filtering or exponential backoff.
                let elapsed_ms = Instant::now().duration_since(sent).as_secs_f64() * 1000.0;
                self.ping_ms = (0.8 * f64::from(self.ping_ms) + 0.2 * elapsed_ms) as u32;
                let sample = Duration::from_millis(u64::from(self.ping_ms) * 5);
                self.rto = if sample > self.timing.max_rto {
                    self.timing.max_rto
                } else {
                    sample.max(Duration::from_millis(250))
                };
            }
        } else if packet.id == StartPingCheck::ID {
            if let Ok(ping) = packet.decode::<StartPingCheck>() {
                let mut reply = CompletePingCheck::default();
                reply.ping_id.ping_id = ping.ping_id.ping_id;
                self.send_message(sock, from, &reply, false).await?;
            }
        } else if packet.id == ChatFromViewer::ID {
            // Private channels have no viewer recipients and need no frame lookup.
            if let Some(seat) = &self.chat
                && let Ok(incoming) = packet.decode::<ChatFromViewer>()
                && matches!(incoming.chat_data.channel, 0 | DEBUG_CHANNEL)
            {
                let text = ferroan_protocol::field_str(&incoming.chat_data.message);
                let audience = seat.hub.audience();
                let places = self
                    .chat_places(audience.seated_ids(), expect.agent_id)
                    .await;
                audience.publish(
                    expect.agent_id,
                    incoming.chat_data.type_,
                    incoming.chat_data.channel,
                    &text,
                    &places,
                );
            }
        } else if packet.id == TeleportLocationRequest::ID {
            if let Ok(request) = packet.decode::<TeleportLocationRequest>() {
                self.local_teleport(sock, from, expect, &request).await?;
            }
        } else if packet.id == ParcelPropertiesUpdate::ID {
            // HandleParcelPropertiesUpdate drops a session or agent mismatch
            // (LLClientView.cs 10905-10907); NeedValidateIDs already did, and
            // the arm checks again as the pin does. The four `Variable`
            // strings are bounded before the frame copies them
            // (`parcel.update-text`, docs/LIMITS.md).
            if let Ok(request) = packet.decode::<ParcelPropertiesUpdate>()
                && same_agent(
                    request.agent_data.agent_id,
                    request.agent_data.session_id,
                    expect,
                )
                && update_text_within_bounds(&request.parcel_data.name, "Name")
                && update_text_within_bounds(&request.parcel_data.desc, "Desc")
                && update_text_within_bounds(&request.parcel_data.music_url, "MusicURL")
                && update_text_within_bounds(&request.parcel_data.media_url, "MediaURL")
            {
                self.post_scene(
                    expect.agent_id,
                    SceneCall::ParcelPropertiesUpdate {
                        local_id: request.parcel_data.local_id,
                        args: parcel_update_args(&request.parcel_data),
                    },
                );
            }
        } else if packet.id == ParcelDivide::ID {
            // HandleParcelDivide (LLClientView.cs 10883-10890) casts each bound
            // with `(int)MathF.Round(...)`, midpoint to even and saturating,
            // and reads no AgentData id of its own: `NeedValidateIDs` already
            // dropped a packet whose agent or session mismatched the circuit.
            // The packet is `Unencoded` in the template, so `decode` reads its
            // body as it arrived.
            if let Ok(request) = packet.decode::<ParcelDivide>() {
                let data = &request.parcel_data;
                self.post_scene(
                    expect.agent_id,
                    SceneCall::ParcelDivide {
                        west: divide_bound(data.west),
                        south: divide_bound(data.south),
                        east: divide_bound(data.east),
                        north: divide_bound(data.north),
                    },
                );
            }
        } else if packet.id == ParcelBuy::ID {
            // HandleParcelBuyRequest (LLClientView.cs 8958-8966) reads the
            // Data and ParcelData blocks and passes the circuit's own agent
            // id; the general id check already covered the packet's
            // AgentData, and the handler hardcodes `authenticated` false
            // (8965). The blocks carry no text, so the S32 price and area
            // are the only values, and i32 bounds them.
            if let Ok(request) = packet.decode::<ParcelBuy>() {
                self.post_scene(
                    expect.agent_id,
                    SceneCall::ParcelBuy(ferroan_scene::parcels::buy::LandBuyArgs {
                        agent_id: expect.agent_id,
                        group_id: request.data.group_id,
                        final_: request.data.final_,
                        group_owned: request.data.is_group_owned,
                        remove_contribution: request.data.remove_contribution,
                        parcel_local_id: request.data.local_id,
                        parcel_area: request.parcel_data.area,
                        parcel_price: request.parcel_data.price,
                        ..Default::default()
                    }),
                );
            }
        } else if packet.id == ParcelSetOtherCleanTime::ID {
            // HandleParcelSetOtherCleanTime reads no AgentData id;
            // NeedValidateIDs already did.
            if let Ok(request) = packet.decode::<ParcelSetOtherCleanTime>() {
                self.post_scene(
                    expect.agent_id,
                    SceneCall::ParcelSetOtherCleanTime {
                        local_id: request.parcel_data.local_id,
                        seconds: request.parcel_data.other_clean_time,
                    },
                );
            }
        } else if packet.id == ParcelDwellRequest::ID {
            // `HandleParcelDwellRequest` (LLClientView.cs 11006-11009) reads
            // only `Data.LocalID`; the packet's `ParcelID` is "filled in on
            // sim" and ignored. The handler-table flag is the template's
            // NeedValidateIDs ids, which `valid_packet_ids` above already
            // ran; the pin's handler adds no second check, so this arm adds
            // none either.
            if let Ok(request) = packet.decode::<ParcelDwellRequest>() {
                self.post_scene(
                    expect.agent_id,
                    SceneCall::ParcelDwellRequest {
                        local_id: request.data.local_id,
                    },
                );
            }
        } else if packet.id == ParcelInfoRequest::ID {
            // HandleParcelInfoRequest reads only `Data.ParcelID`
            // (`LLClientView.cs` 10828-10836); NeedValidateIDs already
            // covered the agent and the session. The handler's answer is the
            // `ParcelInfoReply` on the agent's feed, not a return here.
            if let Ok(request) = packet.decode::<ParcelInfoRequest>() {
                self.post_scene(
                    expect.agent_id,
                    SceneCall::ParcelInfoRequest(request.data.parcel_id),
                );
            }
        } else if packet.id == ParcelReturnObjects::ID {
            // HandleParcelReturnObjects (LLClientView.cs 10975-10990) reads
            // the packet's own ids and checks no AgentData id; the general
            // NeedValidateIDs check already dropped a mismatched packet, as
            // the pin's ValidIDs does. The two Variable lists ride the
            // format's u8 counts, so each post copies at most 255 ids.
            if let Ok(request) = packet.decode::<ParcelReturnObjects>() {
                self.post_scene(
                    expect.agent_id,
                    SceneCall::ParcelReturnObjects {
                        local_id: request.parcel_data.local_id,
                        return_type: request.parcel_data.return_type,
                        owner_ids: request
                            .owner_i_ds
                            .iter()
                            .map(|block| block.owner_id)
                            .collect(),
                        task_ids: request
                            .task_i_ds
                            .iter()
                            .map(|block| block.task_id)
                            .collect(),
                    },
                );
            }
        } else if packet.id == ModifyLand::ID {
            // HandleModifyLand (`LLClientView.cs` 9283-9307): an empty
            // `ParcelData` list returns, and otherwise the pin fires
            // `OnModifyTerrain` once per block with the block's brush size —
            // the extended list's when it reaches that block, else the old
            // viewer's fallback `1 << min((int)BrushSize, 2)` (LLToolBrushLand
            // sends 0, 1, 2 for 1, 2 and 4 m). The general `NeedValidateIDs`
            // check already dropped a mismatched packet, as the pin's
            // ValidIDs does. Both Variable lists ride the format's u8 counts,
            // so a post copies at most 255 blocks.
            if let Ok(request) = packet.decode::<ModifyLand>()
                && !request.parcel_data.is_empty()
            {
                let blocks = request
                    .parcel_data
                    .iter()
                    .enumerate()
                    .map(|(index, block)| {
                        let brush_size = request.modify_block_extended.get(index).map_or(
                            f32::from(1u8 << request.modify_block.brush_size.min(2)),
                            |extended| extended.brush_size,
                        );
                        ferroan_scene::BrushInput {
                            action: request.modify_block.action,
                            height: request.modify_block.height,
                            strength: request.modify_block.seconds,
                            brush_size,
                            north: block.north,
                            west: block.west,
                            south: block.south,
                            east: block.east,
                        }
                    })
                    .collect();
                self.post_scene(expect.agent_id, SceneCall::ModifyTerrain(blocks));
            }
        } else if packet.id == ParcelSelectObjects::ID {
            // HandleParcelSelectObjects (LLClientView.cs 10935-10949) reads the
            // parcel's local id, the return type and the owner list, and passes
            // the circuit's own client as the requester; NeedValidateIDs already
            // dropped an agent or session mismatch. The return type is the
            // packet's u32, which the pin widens with Convert.ToInt32 (10948); a
            // value past i32::MAX throws there and selects nothing, and every
            // type the frame compares is small, so the u32 is carried as read.
            if let Ok(request) = packet.decode::<ParcelSelectObjects>() {
                let return_ids = request
                    .return_i_ds
                    .iter()
                    .map(|block| block.return_id)
                    .collect();
                self.post_scene(
                    expect.agent_id,
                    SceneCall::ParcelSelectObjects {
                        local_id: request.parcel_data.local_id,
                        request_type: request.parcel_data.return_type,
                        return_ids,
                    },
                );
            }
        } else if packet.id == ParcelPropertiesRequest::ID {
            if let Ok(request) = packet.decode::<ParcelPropertiesRequest>() {
                self.forward_parcel_request(expect, &request).await?;
            }
        } else if packet.id == ParcelAccessListRequest::ID {
            // HandleParcelAccessListRequest (LLClientView.cs 10838-10844)
            // passes the packet's ids to the module, whose SendAccessList
            // reads none of them; the general check already covered the two.
            if let Ok(request) = packet.decode::<ParcelAccessListRequest>() {
                self.forward_access_request(expect, &request).await?;
            }
        } else if packet.id == ParcelAccessListUpdate::ID {
            // HandleParcelAccessListUpdate (10846-10872) builds each entry
            // from the block's ID, Time and Flags and passes the packet's
            // AgentData, Flags, TransactionID and LocalID to the module. The
            // block's own flags never reach a stored entry (LandObject.cs
            // 1157-1162), so only the ID and the Time travel. The arm checks
            // the ids again, as the pin's handler passes them on, and the
            // general check runs first.
            if let Ok(request) = packet.decode::<ParcelAccessListUpdate>()
                && same_agent(
                    request.agent_data.agent_id,
                    request.agent_data.session_id,
                    expect,
                )
            {
                self.post_scene(
                    expect.agent_id,
                    SceneCall::ParcelAccessUpdate {
                        flags: request.data.flags,
                        transaction_id: request.data.transaction_id,
                        local_id: request.data.local_id,
                        entries: request
                            .list
                            .iter()
                            .map(|block| (block.id, block.time))
                            .collect(),
                    },
                );
            }
        } else if packet.id == RegionHandshakeReply::ID {
            if let Ok(reply) = packet.decode::<RegionHandshakeReply>() {
                self.forward_handshake_reply(expect, reply.region_info.flags);
            }
        } else if packet.id == RequestMultipleObjects::ID {
            if let Ok(request) = packet.decode::<RequestMultipleObjects>() {
                self.forward_object_request(expect, &request).await?;
            }
        } else if packet.id == MapBlockRequest::ID {
            if let Ok(request) = packet.decode::<MapBlockRequest>() {
                self.request_map_blocks(&request);
            }
        } else if packet.id == MapNameRequest::ID {
            if let Ok(request) = packet.decode::<MapNameRequest>() {
                self.request_map_name(&request);
            }
        } else if packet.id == UUIDNameRequest::ID {
            self.request_names(packet)?;
        } else if packet.id == AgentThrottle::ID {
            if let Ok(throttle) = packet.decode::<AgentThrottle>() {
                self.throttle
                    .set_throttles(&throttle.throttle.throttles, 1.0);
            }
        } else if packet.id == AgentUpdate::ID {
            if let Ok(update) = packet.decode::<AgentUpdate>() {
                self.forward_agent_update(expect, packet.sequence, &update);
            }
        } else if packet.id == AgentAnimation::ID {
            if let Ok(animation) = packet.decode::<AgentAnimation>() {
                self.forward_agent_animation(expect, &animation);
            }
        } else if packet.id == SetAlwaysRun::ID {
            if let Ok(update) = packet.decode::<SetAlwaysRun>() {
                self.forward_always_run(expect, update.agent_data.always_run);
            }
        } else if packet.id == AgentRequestSit::ID {
            // `LLClientView.HandleAgentRequestSit` (9477-9491) reads the target
            // and the offset; the agent id is the circuit's own.
            if let Ok(request) = packet.decode::<AgentRequestSit>() {
                self.post_scene(
                    expect.agent_id,
                    SceneCall::SitRequest {
                        target: request.target_object.target_id,
                        offset: request.target_object.offset.to_array(),
                    },
                );
            }
        } else if packet.id == AgentSit::ID {
            // `LLClientView.HandleAgentSit` (9493-9506) reads only the agent id,
            // which the authenticated context already holds, so the unencoded
            // body needs no decode.
            self.post_scene(expect.agent_id, SceneCall::AgentSit);
        } else if packet.id == RequestObjectPropertiesFamily::ID {
            if let Ok(request) = packet.decode::<RequestObjectPropertiesFamily>() {
                self.post_scene(
                    expect.agent_id,
                    SceneCall::PropertiesFamily {
                        object_id: request.object_data.object_id,
                        request_flags: request.object_data.request_flags,
                    },
                );
            }
        } else if packet.id == ObjectSelect::ID {
            if let Ok(request) = packet.decode::<ObjectSelect>() {
                let ids = request
                    .object_data
                    .iter()
                    .map(|block| block.object_local_id)
                    .collect();
                self.post_scene(expect.agent_id, SceneCall::ObjectSelect(ids));
            }
        } else if packet.id == DeRezObject::ID {
            if let Ok(request) = packet.decode::<DeRezObject>() {
                // The other destinations (SaveToExisting 0, GodTakeCopy 5 and
                // Return 9) have no Ferroan path yet and stay unhandled.
                let action = request.agent_block.destination;
                if action == DEREZ_DELETE || action == DEREZ_TAKE || action == DEREZ_TAKE_COPY {
                    let ids = request
                        .object_data
                        .iter()
                        .map(|block| block.object_local_id)
                        .collect();
                    // The completing packet carries the action and the folder,
                    // as `HandlerDeRezObject` invokes with its own fields.
                    if let Some(ids) = collect_derez(
                        &mut self.derez,
                        request.agent_block.transaction_id,
                        request.agent_block.packet_count,
                        request.agent_block.packet_number,
                        ids,
                    ) {
                        let call = if action == DEREZ_DELETE {
                            SceneCall::DeRezDelete {
                                destination_id: request.agent_block.destination_id,
                                local_ids: ids,
                            }
                        } else {
                            SceneCall::DeRezTake {
                                take_copy: action == DEREZ_TAKE_COPY,
                                destination_id: request.agent_block.destination_id,
                                local_ids: ids,
                            }
                        };
                        self.post_scene(expect.agent_id, call);
                    }
                }
            }
        } else if packet.id == ObjectAdd::ID {
            if let Ok(request) = packet.decode::<ObjectAdd>()
                && same_agent(
                    request.agent_data.agent_id,
                    request.agent_data.session_id,
                    expect,
                )
            {
                self.post_scene(expect.agent_id, SceneCall::ObjectAdd(rez_request(&request)));
            }
        } else if packet.id == RezObject::ID {
            // `HandlerRezObject` reads no AgentData id; NeedValidateIDs already
            // did. A non-zero `FromTaskID` rezzes from a prim's inventory,
            // which has no Ferroan path yet and stays unhandled.
            if let Ok(request) = packet.decode::<RezObject>()
                && request.rez_data.from_task_id.is_nil()
            {
                let rez = &request.rez_data;
                self.post_scene(
                    expect.agent_id,
                    SceneCall::RezObject(InventoryRez {
                        item_id: request.inventory_data.item_id,
                        group: request.agent_data.group_id,
                        ray_start: rez.ray_start.to_array(),
                        ray_end: rez.ray_end.to_array(),
                        ray_target: rez.ray_target_id,
                        ray_end_is_intersection: rez.ray_end_is_intersection,
                        rez_selected: rez.rez_selected,
                    }),
                );
            }
        } else if packet.id == ImprovedInstantMessage::ID {
            // `HandlerImprovedInstantMessage` (LLClientView.cs 9126-9149)
            // reads the message off the packet and hands it to whatever the
            // sender's client subscribed; `InventoryTransferModule.OnNewClient`
            // subscribes one (125-129). Both AgentData ids are this circuit's
            // own: `valid_packet_ids` above ran the template's `NeedValidateIDs`
            // check, which is what `LLClientView.ValidIDs` does, so the sender
            // is `expect.agent_id` and the packet's own agent id is the same
            // value. Only the InventoryOffered dialog has a Ferroan path; the
            // module's other dialogs are later rows and post nothing, as the
            // pin's `switch` falls through for them.
            if let Ok(request) = packet.decode::<ImprovedInstantMessage>()
                && request.message_block.dialog
                    == ferroan_scene::inventory_transfer::DIALOG_INVENTORY_OFFERED
            {
                let block = &request.message_block;
                self.post_scene(
                    expect.agent_id,
                    SceneCall::InventoryOffer(ferroan_scene::inventory_transfer::OfferPacket {
                        recipient: block.to_agent_id,
                        // `Util.FieldToString` for the name (9132): the last
                        // byte goes, then the cut at the first NUL, CR or LF,
                        // and a field with any byte outside printable ASCII,
                        // tab, CR, LF or NUL becomes a hex dump of the whole
                        // field (`Util.cs` 1680-1740). The recipient's packet
                        // carries what that returns, written back at 1206.
                        from_name: ferroan_protocol::field_to_string(&block.from_agent_name),
                        // `Utils.BytesToString` for the message, which keeps an
                        // embedded NUL and drops one trailing one.
                        message: message_str(&block.message),
                        position: block.position.to_array(),
                        from_group: block.from_group,
                        bucket: block.binary_bucket.clone(),
                    }),
                );
            }
        } else if packet.id == ObjectName::ID {
            // HandleObjectName does not check AgentData. NeedValidateIDs already did.
            if let Ok(request) = packet.decode::<ObjectName>() {
                let edits = request
                    .object_data
                    .iter()
                    .map(|block| (block.local_id, field_str(&block.name)))
                    .collect();
                self.post_scene(expect.agent_id, SceneCall::ObjectName(edits));
            }
        } else if packet.id == ObjectDescription::ID {
            // HandleObjectDescription does not check AgentData. NeedValidateIDs already did.
            if let Ok(request) = packet.decode::<ObjectDescription>() {
                let edits = request
                    .object_data
                    .iter()
                    .map(|block| (block.local_id, field_str(&block.description)))
                    .collect();
                self.post_scene(expect.agent_id, SceneCall::ObjectDescription(edits));
            }
        } else if packet.id == ObjectSaleInfo::ID {
            // HandleObjectSaleInfo (LLClientView.cs 11443–11457) invokes the
            // module once per block with the client's own agent and session,
            // never the packet's; NeedValidateIDs already dropped a mismatched
            // packet before the handler ran.
            if let Ok(request) = packet.decode::<ObjectSaleInfo>() {
                let blocks = request
                    .object_data
                    .iter()
                    .map(|block| (block.local_id, block.sale_type, block.sale_price))
                    .collect();
                self.post_scene(expect.agent_id, SceneCall::ObjectSaleInfo(blocks));
            }
        } else if packet.id == ObjectBuy::ID {
            // HandleObjectBuy (LLClientView.cs 11460–11477) invokes the
            // module's OnObjectBuy once per block with the packet's own
            // AgentData ids; NeedValidateIDs already dropped a packet whose
            // agent or session mismatched the circuit. The money module
            // ignores the group and hands the category to BuyObject, so the
            // post carries the category.
            if let Ok(request) = packet.decode::<ObjectBuy>() {
                let blocks = request
                    .object_data
                    .iter()
                    .map(|block| (block.object_local_id, block.sale_type, block.sale_price))
                    .collect();
                self.post_scene(
                    expect.agent_id,
                    SceneCall::ObjectBuy {
                        category: request.agent_data.category_id,
                        blocks,
                    },
                );
            }
        } else if packet.id == ObjectDeselect::ID {
            // HandleObjectDeselect does not check AgentData. NeedValidateIDs already did.
            if let Ok(request) = packet.decode::<ObjectDeselect>() {
                let ids = request
                    .object_data
                    .iter()
                    .map(|block| block.object_local_id)
                    .collect();
                self.post_scene(expect.agent_id, SceneCall::ObjectDeselect(ids));
            }
        } else if packet.id == MultipleObjectUpdate::ID {
            // HandleMultipleObjUpdate does not check AgentData. NeedValidateIDs already did.
            if let Ok(request) = packet.decode::<MultipleObjectUpdate>() {
                let edits = request
                    .object_data
                    .iter()
                    .map(|block| ObjectEdit {
                        local_id: block.object_local_id,
                        kind: block.type_,
                        data: block.data.clone(),
                    })
                    .collect();
                self.post_scene(expect.agent_id, SceneCall::MultipleObjectUpdate(edits));
            }
        } else if packet.id == ObjectImage::ID {
            // HandleObjectImage ignores MediaURL. A sequence that is not newer
            // for that local id is dropped. The map resets after 30 seconds.
            if let Ok(request) = packet.decode::<ObjectImage>() {
                let now = self.image_seq.now_ms();
                let mut edits = Vec::new();
                for block in &request.object_data {
                    if self
                        .image_seq
                        .accept(now, block.object_local_id, packet.sequence)
                    {
                        edits.push(AppearanceUpdate::Texture {
                            local_id: block.object_local_id,
                            bytes: block.texture_entry.clone(),
                        });
                    }
                }
                if !edits.is_empty() {
                    self.post_scene(expect.agent_id, SceneCall::PrimAppearance(edits));
                }
            }
        } else if packet.id == ObjectShape::ID {
            if let Ok(request) = packet.decode::<ObjectShape>() {
                let edits = request
                    .object_data
                    .iter()
                    .map(|block| AppearanceUpdate::Shape {
                        local_id: block.object_local_id,
                        fields: ShapeUpdate {
                            path_begin: block.path_begin,
                            path_end: block.path_end,
                            path_scale_x: block.path_scale_x,
                            path_scale_y: block.path_scale_y,
                            path_shear_x: block.path_shear_x,
                            path_shear_y: block.path_shear_y,
                            path_skew: block.path_skew,
                            profile_begin: block.profile_begin,
                            profile_end: block.profile_end,
                            path_curve: block.path_curve,
                            profile_curve: block.profile_curve,
                            profile_hollow: block.profile_hollow,
                            path_radius_offset: block.path_radius_offset,
                            path_revolutions: block.path_revolutions,
                            path_taper_x: block.path_taper_x,
                            path_taper_y: block.path_taper_y,
                            path_twist: block.path_twist,
                            path_twist_begin: block.path_twist_begin,
                        },
                    })
                    .collect();
                self.post_scene(expect.agent_id, SceneCall::PrimAppearance(edits));
            }
        } else if packet.id == ObjectExtraParams::ID {
            if let Ok(request) = packet.decode::<ObjectExtraParams>() {
                let edits = request
                    .object_data
                    .iter()
                    .map(|block| AppearanceUpdate::Extra {
                        local_id: block.object_local_id,
                        kind: block.param_type,
                        in_use: block.param_in_use,
                        data: block.param_data.clone(),
                    })
                    .collect();
                self.post_scene(expect.agent_id, SceneCall::PrimAppearance(edits));
            }
        } else if packet.id == ObjectClickAction::ID {
            if let Ok(request) = packet.decode::<ObjectClickAction>() {
                let edits = request
                    .object_data
                    .iter()
                    .map(|block| AppearanceUpdate::Click {
                        local_id: block.object_local_id,
                        action: block.click_action,
                    })
                    .collect();
                self.post_scene(expect.agent_id, SceneCall::PrimAppearance(edits));
            }
        } else if packet.id == ObjectMaterial::ID {
            if let Ok(request) = packet.decode::<ObjectMaterial>() {
                let edits = request
                    .object_data
                    .iter()
                    .map(|block| AppearanceUpdate::Material {
                        local_id: block.object_local_id,
                        material: block.material,
                    })
                    .collect();
                self.post_scene(expect.agent_id, SceneCall::PrimAppearance(edits));
            }
        } else if packet.id == ObjectFlagUpdate::ID {
            // HandleObjectFlagUpdate does not check the session again. casts_shadows is unused.
            if let Ok(request) = packet.decode::<ObjectFlagUpdate>() {
                let extra = request
                    .extra_physics
                    .first()
                    .map(|block| ExtraPhysicsUpdate {
                        shape_type: block.physics_shape_type,
                        density: block.density,
                        friction: block.friction,
                        restitution: block.restitution,
                        gravity_multiplier: block.gravity_multiplier,
                    });
                self.post_scene(
                    expect.agent_id,
                    SceneCall::PrimFlags(FlagUpdate {
                        local_id: request.agent_data.object_local_id,
                        use_physics: request.agent_data.use_physics,
                        temporary: request.agent_data.is_temporary,
                        phantom: request.agent_data.is_phantom,
                        extra,
                    }),
                );
            }
        } else if packet.id == ObjectPermissions::ID {
            // HandleObjectPermissionsUpdate drops a mismatched agent or session.
            // HeaderData.Override is unused. An empty object list posts nothing.
            if let Ok(request) = packet.decode::<ObjectPermissions>()
                && same_agent(
                    request.agent_data.agent_id,
                    request.agent_data.session_id,
                    expect,
                )
                && !request.object_data.is_empty()
            {
                let edits = request
                    .object_data
                    .iter()
                    .map(|block| PermissionUpdate {
                        local_id: block.object_local_id,
                        field: block.field,
                        set: block.set,
                        mask: block.mask,
                    })
                    .collect();
                self.post_scene(expect.agent_id, SceneCall::PrimPermissions(edits));
            }
        } else if packet.id == ObjectLink::ID {
            // HandleObjectLink does not check AgentData. NeedValidateIDs
            // already did.
            if let Ok(request) = packet.decode::<ObjectLink>()
                && request.object_data.len() > 1
            {
                let mut blocks = request
                    .object_data
                    .iter()
                    .map(|block| block.object_local_id);
                // `blocks.next` cannot fail past the length guard above.
                let parent = blocks.next().unwrap_or(0);
                let children = blocks.collect();
                self.post_scene(expect.agent_id, SceneCall::ObjectLink { parent, children });
            }
        } else if packet.id == ObjectDelink::ID {
            // HandleObjectDelink passes every id, the first not necessarily
            // the root. It does not check AgentData. NeedValidateIDs already
            // did.
            if let Ok(request) = packet.decode::<ObjectDelink>() {
                let ids = request
                    .object_data
                    .iter()
                    .map(|block| block.object_local_id)
                    .collect();
                self.post_scene(expect.agent_id, SceneCall::ObjectDelink(ids));
            }
        } else if packet.id == ObjectDuplicate::ID {
            // HandleObjectDuplicate folds the packet's group through the
            // client's membership cache; the frame repeats the fold from its
            // login membership map. It does not check AgentData.
            // NeedValidateIDs already did.
            if let Ok(request) = packet.decode::<ObjectDuplicate>() {
                let offset = request.shared_data.offset;
                let local_ids = request
                    .object_data
                    .iter()
                    .map(|block| block.object_local_id)
                    .collect();
                self.post_scene(
                    expect.agent_id,
                    SceneCall::ObjectDuplicate {
                        group_id: request.agent_data.group_id,
                        offset: [offset.x, offset.y, offset.z],
                        flags: request.shared_data.duplicate_flags,
                        local_ids,
                    },
                );
            }
        } else if packet.id == SoundTrigger::ID {
            // HandleSoundTrigger (`LLClientView.cs` 9516–9525) reads the
            // sound, the gain, the position and the handle, and substitutes
            // the circuit's own agent id for the owner, object and parent, so
            // those three never reach the frame. The template marks this
            // message NotTrusted and `NeedValidateIDs` is false, so no id
            // check ran above and none runs here, as in the pin.
            if let Ok(trigger) = packet.decode::<SoundTrigger>() {
                let position = trigger.sound_data.position;
                self.post_scene(
                    expect.agent_id,
                    SceneCall::SoundTrigger {
                        sound_id: trigger.sound_data.sound_id,
                        gain: trigger.sound_data.gain,
                        position: [position.x, position.y, position.z],
                        handle: trigger.sound_data.handle,
                    },
                );
            }
        } else if packet.id == AgentWearablesRequest::ID {
            if packet.decode::<AgentWearablesRequest>().is_ok() {
                self.note_wearables(expect);
            }
        } else if packet.id == AgentCachedTexture::ID {
            self.answer_cached_texture(expect, packet)?;
        } else if packet.id == AgentSetAppearance::ID {
            if let Ok(appearance) = packet.decode::<AgentSetAppearance>() {
                self.forward_set_appearance(expect, &appearance);
            }
        } else if packet.id == EconomyDataRequest::ID {
            // `HandleEconomyDataRequest` (LLClientView.cs 11432–11435) reads
            // no field: the event carries the client alone. An unregistered
            // money module left no subscriber, and the frame answers nothing.
            self.post_scene(expect.agent_id, SceneCall::EconomyDataRequest);
        } else if packet.id == MoneyBalanceRequest::ID {
            if let Ok(request) = packet.decode::<MoneyBalanceRequest>() {
                // `LLUDPServer` dropped a packet whose ids disagree with the
                // circuit's before the event (1327–1330,
                // `NeedValidateIDs`); `valid_packet_ids` above did the same.
                // The module still compares the ids it is given
                // (SampleMoneyModule.cs 329).
                self.post_scene(
                    expect.agent_id,
                    SceneCall::MoneyBalance {
                        client_session: expect.session_id,
                        request_agent: request.agent_data.agent_id,
                        request_session: request.agent_data.session_id,
                        transaction_id: request.money_data.transaction_id,
                    },
                );
            }
        } else if packet.id == RequestPayPrice::ID {
            // `HandleRequestPayPrice` (LLClientView.cs 11437–11441) reads
            // only `ObjectData.ObjectID` and fires the event with it. The
            // packet carries no agent ids and sets no `NeedValidateIDs`
            // (libopenmetaverse `_Packets_.cs` 28597–28608), so
            // `valid_packet_ids` above does not touch it either.
            if let Ok(request) = packet.decode::<RequestPayPrice>() {
                self.post_scene(
                    expect.agent_id,
                    SceneCall::RequestPayPrice {
                        object_id: request.object_data.object_id,
                    },
                );
            }
        } else if packet.id == AgentDataUpdateRequest::ID {
            // `GroupsModule.OnAgentDataUpdateRequest` answers with the active
            // group only when the module loaded; the shipped configuration
            // leaves it unregistered and the packet goes unanswered. The
            // bridge runs on a spawned task, as C#'s async registration does.
            if let Ok(request) = packet.decode::<AgentDataUpdateRequest>() {
                self.request_agent_data_update(expect, &request)?;
            }
        } else if packet.id == EstateOwnerMessage::ID {
            // `HandleEstateOwnerMessage` (LLClientView.cs 11017–11341) reads
            // the method name and switches on it. `setregioninfo` gates on
            // `CanIssueEstateCommand` and converts the nine parameter blocks
            // into the `SetEstateFlagsRequest` arguments; for
            // `estateaccessdelta` (11148–11152, Q617) it gates on the same
            // call and converts the access type and the target user, and for
            // `refreshmapvisibility` (11290–11316, Q740) it reads nothing
            // beyond the name. The decoding runs here, as the pin runs it
            // inside the client stack; the gates run on the region side,
            // where the staff state lives, and a gate failure is silent — no
            // alert, no write — exactly as a post the region refuses. The
            // packet's ids already matched this circuit: `valid_packet_ids`
            // ran first, as the pin's `NeedValidateIDs` check
            // (LLUDPServer.cs 1327–1331) runs it before the handler. A
            // method the pin does not act on, fewer parameter blocks than
            // the case reads, or a conversion that throws posts nothing: the
            // pin's job queue logs the exception and continues (JobEngine.cs
            // 246–250) and the connection lives, and the switch's `default`
            // (11329–11341) logs an unknown method and answers nothing.
            // Ferroan reproduces the answer and not the log: the crate
            // carries no logging facade, and a method the switch does not
            // act on posts nothing here with nothing written. The divergence
            // `docs/found/Q715.md` records, and it has no wire effect on a
            // viewer either way.
            // `setregionterrain` (11095–11125) is Q622 and wants exactly nine
            // blocks; `texturecommit` (11092–11094, Q623) posts
            // the parameterless commit call below, and the access cases and the
            // estate delta's other bits (allow, groups, bans) are later rows.
            // `setregiondebug` (11202–11214, Q741) is the same
            // shape with three parameter blocks and the same gate, and posts
            // nothing on fewer than three.
            //
            // `getinfo` (Q715) is the pin's next case in the same switch
            // (11024–11029): it reads only `MethodData.Invoice`, gates on
            // `CanIssueEstateCommand` and raises `OnDetailedEstateDataRequest`.
            // The cases are told apart by the method name and each returns,
            // so a message carries one and never another; the
            // `setregioninfo` conversion is tried first because it is the
            // narrower test, and a message that is none posts nothing.
            if let Ok(message) = packet.decode::<EstateOwnerMessage>() {
                // The method names are mutually exclusive, so each conversion
                // runs only when the previous one did not match.
                if let Some(write) = crate::estate_owner_message::set_region_info(&message) {
                    self.post_scene(expect.agent_id, SceneCall::SetRegionInfo(write));
                }
                // Q621: the two terrain methods walk every parameter block and
                // fire one event per block (11056–11073 and 11074–11091), so
                // one packet posts one call carrying the converted prefix. A
                // packet with no block that converts posts nothing, as the
                // pin's walk fires no event.
                if let Some(textures) = crate::estate_owner_message::terrain_textures(&message)
                    && !textures.is_empty()
                {
                    self.post_scene(expect.agent_id, SceneCall::SetTerrainTextures(textures));
                }
                if let Some(heights) = crate::estate_owner_message::terrain_heights(&message)
                    && !heights.is_empty()
                {
                    self.post_scene(expect.agent_id, SceneCall::SetTerrainHeights(heights));
                }
                // Q622: `setregionterrain` (11095–11125) reads exactly nine
                // parameter blocks and fires one event with all nine converted
                // arguments, so one packet posts one call or nothing at all —
                // there is no per-block walk and no converted prefix here.
                if let Some(terrain) = crate::estate_owner_message::set_region_terrain(&message) {
                    self.post_scene(expect.agent_id, SceneCall::SetRegionTerrain(terrain));
                }
                // Q623: `texturecommit` (11092–11094) reads nothing beyond the
                // name and carries no estate gate, so any client's commit posts
                // the parameterless call. The pin fires
                // `OnCommitEstateTerrainTextureRequest` into an empty handler
                // (EstateManagementModule.cs 715–718), which the region's arm
                // mirrors: no setting changes and no handshake is resent.
                if crate::estate_owner_message::commit_estate_terrain_texture(&message) {
                    self.post_scene(expect.agent_id, SceneCall::CommitEstateTerrainTexture);
                }
                if let Some(delta) = crate::estate_owner_message::estate_access_delta(&message) {
                    self.post_scene(expect.agent_id, SceneCall::EstateAccessDelta(delta));
                }
                // Q739: `terrain`/`bake` (11235-11262) reads the method name
                // and the first parameter block only, and the gate at 11236
                // is the region's, as the other gated cases' are. The pin's
                // handler carries no parameter of the packet onward
                // (`InterfaceBakeTerrain(null)`, TerrainModule.cs 1553), so
                // the post carries nothing. `download filename` and
                // `upload filename` under the same case are Q737's and
                // Q738's and post nothing here until they land.
                if crate::estate_owner_message::bake_terrain(&message) {
                    self.post_scene(expect.agent_id, SceneCall::BakeTerrain);
                }
                if crate::estate_owner_message::refresh_map_visibility(&message) {
                    self.post_scene(expect.agent_id, SceneCall::RefreshMapVisibility);
                } else if let Some(debug) = crate::estate_owner_message::set_region_debug(&message)
                {
                    // The frame owns the three flags, so this waits for it, as
                    // the parcel and object forwards above do. `post_scene`
                    // would drop the answer's future before it ran.
                    self.forward_region_debug(expect, debug).await?;
                } else if let Some(invoice) =
                    crate::estate_owner_message::estate_info_invoice(&message)
                {
                    self.post_scene(expect.agent_id, SceneCall::EstateInfoRequest { invoice });
                }
                // Q724: `estatechangecovenantid` (11137–11146) walks every
                // parameter block and fires one event per block, so one packet
                // posts one call carrying the converted prefix. A packet with no
                // block that converts posts nothing, as the pin's walk fires no
                // event. The gate (11138) is the region's, as the other three's
                // are.
                if let Some(ids) = crate::estate_owner_message::estate_covenant_change(&message)
                    && !ids.is_empty()
                {
                    self.post_scene(expect.agent_id, SceneCall::ChangeEstateCovenant(ids));
                }
            }
        } else if packet.id == EstateCovenantRequest::ID {
            // `HandleEstateCovenantRequest`
            // (LLClientView.cs 11358–11362) casts the packet and reads nothing
            // of it: the (203) request carries the circuit's own ids, which
            // `valid_packet_ids` already matched, and the reply is the region's
            // to build (Q724). No gate runs here or anywhere before the frame:
            // the pin's case checks no permission, so any client that reaches
            // this branch posts the request.
            self.post_scene(expect.agent_id, SceneCall::EstateCovenantRequest);
        } else if packet.id == RequestRegionInfo::ID {
            // `HandleRequestRegionInfo` (`LLClientView.cs` 11352-11356) casts
            // the packet to reach `AgentData` and then invokes
            // `OnRegionInfoRequest` with the client alone: the block is read
            // and discarded, and no field of it reaches the region. The decode
            // here is that cast — a body that does not decode posts nothing,
            // as a packet the pin could not deserialize never reaches its
            // handler. The ids were already checked: the template gives this
            // message both of them, so `valid_packet_ids` above dropped a
            // mismatched packet before this arm, and the handler reads no
            // permission of its own (8527 registers it for every UDP client).
            if packet.decode::<RequestRegionInfo>().is_ok() {
                self.post_scene(expect.agent_id, SceneCall::RequestRegionInfo);
            }
        } else if packet.id == UseCircuitCode::ID {
            if let Ok(code) = packet.decode::<UseCircuitCode>()
                && code.circuit_code.code == expect.circuit_code
                && same_agent(code.circuit_code.id, code.circuit_code.session_id, expect)
            {
                self.seat_bake(expect);
            }
        } else if packet.id == LogoutRequest::ID {
            let mut reply = LogoutReply::default();
            reply.agent_data.agent_id = expect.agent_id;
            reply.agent_data.session_id = expect.session_id;
            reply.inventory_data.push(logout_reply::InventoryData {
                item_id: Uuid::nil(),
            });
            self.send_message(sock, from, &reply, true).await?;
            // LogoutHandler sends a reliable reply then CloseWithoutChecks
            // closes without waiting for an acknowledgement.
            return Ok(true);
        }
        Ok(false)
    }
    async fn send_arrival(
        &mut self,
        sock: &impl DatagramIo,
        to: SocketAddr,
        expect: &CircuitExpect,
    ) -> Result<(), CircuitError> {
        let timestamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs() as u32;
        let mut reply = self.arrival.build(expect, timestamp);
        let avatar = self.arrival.avatar.clone();
        let region_handle = self.arrival.region_handle;
        let position = self.login_position(expect.agent_id).await?;
        let look_at = self.arrival.look_at;
        reply.data.position = position.into();
        self.send_message(sock, to, &reply, true).await?;
        // `MoveAgentIntoRegion` has gone out. `sendClientInitialLandInfo`
        // queues the parcel element next (`ScenePresence.cs` 2441, then 2475).
        // A refused post does not stop the rest of this arrival.
        if let Some(scene) = self.login_scene.clone() {
            let _ = scene(expect.agent_id, SceneCall::InitialLand).reply().await;
        }
        // CompleteMovement queues the avatar full update, then appearance, on
        // the task category (`SendEntityFullUpdateImmediate`, `SendAppearance`).
        // Land stays queued until its bucket and the reliable window have room.
        if let Some(avatar) = avatar {
            let time_dilation = self
                .feed
                .as_ref()
                .map(|feed| feed.updates.time_dilation())
                .unwrap_or(1.0);
            let update = avatar.object_update(region_handle, position, look_at, time_dilation);
            self.enqueue_task(&update)?;
            let appearance = avatar.appearance();
            self.enqueue_task(&appearance)?;
        }
        // CompleteMovement queues terrain and the overlay unless a crossing
        // update remains. Positive teleport flags already cleared that state.
        if land_at_complete(self.arrival.teleport_flags, self.arrival.crossing_flags) {
            self.enqueue_staged_land();
        }
        Ok(())
    }

    /// Use the pose the frame already stored. The first arrival posts the login
    /// pose and holds the actor. This sample releases it. A tick before the
    /// sample would move the position this packet and GridUser still report.
    /// A hop completion holds the actor the same way until this sample. A
    /// later arrival, after a teleport or a hop, resets the command and the
    /// physics velocity to rest and keeps the stored position.
    async fn login_position(&self, agent: Uuid) -> Result<[f32; 3], CircuitError> {
        let Some(scene) = self.login_scene.clone() else {
            return Ok(self.arrival.position);
        };
        let pose = LoginPose {
            position: self.arrival.position,
            rotation: LOGIN_ROTATION,
            velocity: [0.0, 0.0, 0.0],
            control_flags: 0,
            draw_distance: LOGIN_DRAW_DISTANCE,
        };
        let look_at = self.arrival.look_at;
        match scene(agent, SceneCall::Arrive(pose, look_at)).reply().await {
            Ok(SceneReply::Pose(stored)) => Ok(stored.position),
            _ => Err(CircuitError::SceneInbound),
        }
    }

    /// Forward one same-region teleport. The frame owns the landing. No scene,
    /// or a full inbound queue, fails the teleport before its packets.
    async fn teleport_scene(
        &self,
        agent: Uuid,
        region: &crate::teleport::TeleportRegion,
        position: [f32; 3],
        look_at: [f32; 3],
        flags: u32,
    ) -> Result<SceneMove, CircuitError> {
        let Some(scene) = self.login_scene.clone() else {
            return Err(CircuitError::SceneInbound);
        };
        let answer = scene(
            agent,
            SceneCall::Teleport(TeleportRequest {
                position,
                look_at,
                half_height: region.half_height,
                default_landing: region.default_landing,
                size_x: region.size_x,
                size_y: region.size_y,
                flags,
            }),
        );
        match answer.reply().await {
            Ok(SceneReply::Moved(moved)) => Ok(moved),
            _ => Err(CircuitError::SceneInbound),
        }
    }

    /// Forward a hop completion. No scene is not an error. A full queue is
    /// ignored by the caller: the return packets still go out.
    async fn complete_scene(
        &self,
        agent: Uuid,
        pose: crate::return_hop::ReturnPose,
    ) -> Result<[f32; 3], CircuitError> {
        let Some(scene) = self.login_scene.clone() else {
            return Ok(pose.position);
        };
        match scene(agent, SceneCall::Complete(pose)).reply().await {
            Ok(SceneReply::Pose(stored)) => Ok(stored.position),
            _ => Err(CircuitError::SceneInbound),
        }
    }

    /// `AgentUpdate` onto the frame, without waiting. A missing scene leaves
    /// the circuit up. A refused post waits here, the latest only.
    fn forward_agent_update(
        &mut self,
        expect: &CircuitExpect,
        sequence: u32,
        message: &AgentUpdate,
    ) {
        if self.login_scene.is_none() {
            return;
        }
        let child = self
            .return_slot
            .as_ref()
            .is_some_and(|slot| slot.is_child());
        let update = AgentMotionUpdate {
            received: std::time::Instant::now(),
            sequence,
            child,
            in_transit: self.in_transit,
            body_rotation: message.agent_data.body_rotation.to_array(),
            head_rotation: message.agent_data.head_rotation.to_array(),
            state: message.agent_data.state,
            camera_center: message.agent_data.camera_center.to_array(),
            camera_at: message.agent_data.camera_at_axis.to_array(),
            camera_left: message.agent_data.camera_left_axis.to_array(),
            camera_up: message.agent_data.camera_up_axis.to_array(),
            far: message.agent_data.far,
            control_flags: message.agent_data.control_flags,
            flags: message.agent_data.flags,
        };
        self.pending_update = Some((expect.agent_id, update));
        self.flush_motion();
    }

    /// `HandleAgentAnimation` onto the frame, without waiting. The frame
    /// refuses a child. The ids were checked with the packet. A full inbound
    /// queue keeps the post; C# runs this handler on `packetInbox` and does
    /// not drop it (`LLClientView.cs` `HandleAgentAnimation`).
    fn forward_agent_animation(&mut self, expect: &CircuitExpect, message: &AgentAnimation) {
        if self.login_scene.is_none() {
            return;
        }
        let changes = message
            .animation_list
            .iter()
            .map(|block| (block.anim_id, block.start_anim))
            .collect();
        self.enqueue_animation(expect.agent_id, changes);
        self.flush_animations();
    }

    /// Keep one refused animation post. The next one past
    /// [`INBOUND_RETRY_CAP`] is dropped and reports `region.inbound-retry`.
    fn enqueue_animation(&mut self, agent: Uuid, changes: Vec<(Uuid, bool)>) {
        if self.pending_animations.len() >= INBOUND_RETRY_CAP {
            ferroan_diag::refuse(
                REGION_INBOUND_RETRY,
                Kind::Hard,
                INBOUND_RETRY_CAP as u64,
                (self.pending_animations.len() + 1) as u64,
                "inbound-retry",
            );
            return;
        }
        self.pending_animations.push_back((agent, changes));
    }

    /// Post the oldest waiting `AgentAnimation`, then the next, and stop at
    /// the first the frame still refuses. A newer post never passes an older
    /// one.
    fn flush_animations(&mut self) {
        let Some(scene) = self.login_scene.clone() else {
            return;
        };
        while let Some((agent, changes)) = self.pending_animations.front().cloned() {
            if scene(agent, SceneCall::AgentAnimation(changes)).refused() {
                return;
            }
            self.pending_animations.pop_front();
        }
    }

    /// `SetAlwaysRun` onto the frame, without waiting. Only the latest value
    /// matters, so a refused post replaces any older one still waiting.
    fn forward_always_run(&mut self, expect: &CircuitExpect, always_run: bool) {
        if self.login_scene.is_none() {
            return;
        }
        self.always_run = Some((expect.agent_id, always_run));
        self.flush_motion();
    }

    /// A property, select, or delete post. A full inbound queue drops it.
    fn post_scene(&mut self, agent: Uuid, call: SceneCall) {
        if let Some(scene) = self.login_scene.clone() {
            let _ = scene(agent, call);
        }
    }

    /// `RegionHandshakeReply` onto the frame, without waiting.
    fn forward_handshake_reply(&mut self, expect: &CircuitExpect, flags: u32) {
        if self.login_scene.is_none() {
            return;
        }
        self.handshake_reply = Some((expect.agent_id, flags));
        self.flush_motion();
    }

    /// Post waiting `AgentAnimation` posts oldest first, then the waiting
    /// `RegionHandshakeReply`, the waiting `AgentSetAppearance`, the waiting
    /// `SetAlwaysRun`, and the waiting `AgentUpdate`. The update stays while
    /// the always-run is still refused, so it never applies with the old speed.
    /// An animation post does not wait behind that always-run: a stop has to
    /// land. Neither does the appearance: it goes before the always-run, whose
    /// refusal returns early here, and it has no ordering relation to it.
    fn flush_motion(&mut self) {
        self.flush_animations();
        let Some(scene) = self.login_scene.clone() else {
            return;
        };
        if let Some((agent, flags)) = self.handshake_reply
            && !scene(agent, SceneCall::HandshakeReply(flags)).refused()
        {
            self.handshake_reply = None;
        }
        // `SetAppearanceInput` is not `Copy`, unlike the two posts above, and a
        // refused post has to keep the latest, so the attempt posts a clone and
        // the field is cleared only once the frame took it. The clone is bounded
        // by the datagram the packet arrived in.
        if let Some((agent, input)) = self.pending_set_appearance.clone()
            && !scene(agent, SceneCall::SetAppearance(input)).refused()
        {
            self.pending_set_appearance = None;
        }
        if let Some((agent, always_run)) = self.always_run {
            if scene(agent, SceneCall::AlwaysRun(always_run)).refused() {
                return;
            }
            self.always_run = None;
        }
        if let Some((agent, update)) = self.pending_update
            && !scene(agent, SceneCall::AgentUpdate(update)).refused()
        {
            self.pending_update = None;
        }
    }

    /// The (260) `setregiondebug` request (Q741). The frame stores the three
    /// `RegionSettings` disable flags, moves `Scene.ScriptsEnabled` and takes
    /// the commands module's physics key
    /// (`EstateManagementModule.cs` 1637-1656). The pin's delegate returns
    /// void, so nothing goes back to the viewer and the answer is dropped; a
    /// refused post is the pin's dropped job, and the connection lives. No
    /// scene, or a stopped frame, changes nothing.
    async fn forward_region_debug(
        &mut self,
        expect: &CircuitExpect,
        debug: crate::estate_owner_message::RegionDebugMessage,
    ) -> Result<(), CircuitError> {
        let Some(scene) = self.login_scene.clone() else {
            return Ok(());
        };
        let _ = scene(expect.agent_id, SceneCall::SetRegionDebug(debug))
            .reply()
            .await;
        Ok(())
    }

    /// `ParcelPropertiesRequest`. The frame queues every element before this
    /// returns. No scene, or a stopped frame, sends nothing: the packet has
    /// no failure reply.
    async fn forward_parcel_request(
        &self,
        expect: &CircuitExpect,
        request: &ParcelPropertiesRequest,
    ) -> Result<(), CircuitError> {
        let Some(scene) = self.login_scene.clone() else {
            return Ok(());
        };
        let data = &request.parcel_data;
        let _ = scene(
            expect.agent_id,
            SceneCall::ParcelRequest(ParcelQuery {
                west: data.west,
                south: data.south,
                east: data.east,
                north: data.north,
                sequence_id: data.sequence_id,
                snap_selection: data.snap_selection,
            }),
        )
        .reply()
        .await;
        Ok(())
    }

    /// `ParcelAccessListRequest` (Q651). The frame queues the two
    /// `ParcelAccessListReply` packets to this viewer before this returns. No
    /// scene, or a stopped frame, sends nothing: the packet has no failure
    /// reply, and neither has the pin's (`land?.SendAccessList`,
    /// LandManagementModule.cs 680).
    async fn forward_access_request(
        &self,
        expect: &CircuitExpect,
        request: &ParcelAccessListRequest,
    ) -> Result<(), CircuitError> {
        let Some(scene) = self.login_scene.clone() else {
            return Ok(());
        };
        let _ = scene(
            expect.agent_id,
            SceneCall::ParcelAccessRequest {
                local_id: request.data.local_id,
            },
        )
        .reply()
        .await;
        Ok(())
    }

    /// `RequestMultipleObjects`. The frame queues each known part before this
    /// returns. `CacheMissType` is ignored. A different agent or session, no
    /// scene, or a stopped frame sends nothing.
    async fn forward_object_request(
        &self,
        expect: &CircuitExpect,
        request: &RequestMultipleObjects,
    ) -> Result<(), CircuitError> {
        if !same_agent(
            request.agent_data.agent_id,
            request.agent_data.session_id,
            expect,
        ) {
            return Ok(());
        }
        let Some(scene) = self.login_scene.clone() else {
            return Ok(());
        };
        let ids = request
            .object_data
            .iter()
            .take(255)
            .map(|block| block.id)
            .collect();
        let _ = scene(expect.agent_id, SceneCall::Objects(ids))
            .reply()
            .await;
        Ok(())
    }

    /// Forward the seated ids. The frame answers with the poses it has.
    async fn chat_places(&self, ids: Vec<Uuid>, speaker: Uuid) -> HashMap<Uuid, [f32; 3]> {
        let Some(scene) = self.login_scene.clone() else {
            return HashMap::new();
        };
        match scene(speaker, SceneCall::Places(ids)).reply().await {
            Ok(SceneReply::Places(places)) => places,
            _ => HashMap::new(),
        }
    }

    /// `TeleportLocationRequest` for this region. `TeleportStart` and
    /// `TeleportFailed` skip the task queue. `TeleportLocal` is appended
    /// behind avatar terse updates already queued (`f6cc9597ad`).
    /// A second request while a source hop is running is refused here, before
    /// the same-region check, and the hop itself runs on another task.
    ///
    /// The viewer's request and the region's server-initiated teleport (Q482c)
    /// ride one core: `EntityTransferModule.Teleport` runs the same checks and
    /// sends for the script's `RequestTeleportLocation` as for the viewer's
    /// packet, and the flags differ only where the caller's differ — the LSL
    /// and OSSL bodies read at Pin10 all pass `ViaLocation`, which this
    /// handler asks for too.
    async fn local_teleport(
        &mut self,
        sock: &impl DatagramIo,
        to: SocketAddr,
        expect: &CircuitExpect,
        request: &TeleportLocationRequest,
    ) -> Result<(), CircuitError> {
        self.teleport_to(
            sock,
            to,
            expect,
            request.info.region_handle,
            request.info.position.to_array(),
            request.info.look_at.to_array(),
            VIA_LOCATION,
        )
        .await
    }

    /// One command from the agent's server-teleport seat (Q482c): the spec the
    /// frame queued, or the home resolution the seat's task pushed back.
    /// `Home` is the one command with an async leg of its own — the pin's
    /// `TeleportHome` reads `GridUserInfo` before it calls `Teleport`
    /// (`EntityTransferModule.cs` 1722-1753) — and that read runs off this
    /// loop, as the source hop's transfer does, with the answer pushed back
    /// onto the same queue.
    async fn server_teleport_command(
        &mut self,
        sock: &impl DatagramIo,
        to: SocketAddr,
        expect: &CircuitExpect,
        command: ServerTeleportCommand,
    ) -> Result<(), CircuitError> {
        match command {
            ServerTeleportCommand::Request(ferroan_scene::ServerTeleport::WithinRegion {
                position,
                look_at,
                flags,
            }) => {
                // The pin's caller passes this region's own handle
                // (`World.RegionInfo.RegionHandle`, `LSLSystemAPI.cs` 4611-4612),
                // and the module's `CompareRegionHandles` decides the rest.
                // The circuit answers the handle from its arrival, so the
                // frame never names one.
                let handle = self.arrival.region_handle;
                self.teleport_to(sock, to, expect, handle, position, look_at, flags)
                    .await
            }
            ServerTeleportCommand::Request(ferroan_scene::ServerTeleport::Region {
                handle,
                position,
                look_at,
                flags,
            }) => {
                self.teleport_to(sock, to, expect, handle, position, look_at, flags)
                    .await
            }
            ServerTeleportCommand::Request(ferroan_scene::ServerTeleport::Home) => {
                self.teleport_home(sock, to, expect).await
            }
            ServerTeleportCommand::Resolved(outcome) => {
                self.teleport_home_resolved(sock, to, expect, outcome).await
            }
        }
    }

    /// `EntityTransferModule.TeleportHome` ahead of its `Teleport` call
    /// (1679-1757): the child and in-transit refusals are the circuit's, and
    /// the `GridUserInfo` and `GetRegionByUUID` reads run on a spawned task
    /// whose answer returns on this seat. The pin runs them synchronously on
    /// the script thread; Ferroan's script thread must not block on HTTP, and
    /// the loop must not stall on it either, so the read leaves the loop and
    /// comes back — one task per command, its concurrent count bounded by
    /// [`MAX_HOME_READS`] and each task ended by its answer, the shape
    /// `begin_hop`'s transfer task has.
    async fn teleport_home(
        &mut self,
        sock: &impl DatagramIo,
        to: SocketAddr,
        expect: &CircuitExpect,
    ) -> Result<(), CircuitError> {
        // `TeleportHome` answers a child agent `false` with no packet for the
        // agent's own client (1702-1709); the notsame alert belongs to another
        // client's call, which this door is not.
        if self
            .return_slot
            .as_ref()
            .is_some_and(|slot| slot.is_child())
        {
            return Ok(());
        }
        if self.in_transit {
            // TeleportHome's own sentence (1716), not the
            // `RequestTeleportLocation` one the module answers later.
            let failed = teleport::failed_packet(expect.agent_id, teleport::HOME_IN_TRANSIT);
            return self.send_message(sock, to, &failed, true).await;
        }
        let (Some(home), Some(tx)) = (
            self.home_source.clone(),
            self.teleport_seat.as_ref().map(ServerTeleportSeat::sender),
        ) else {
            // The region installs the seat and the source together; without
            // either the call has nowhere to resolve. C#'s connector throwing
            // kills the script and sends no packet (1722); this drops the same
            // way, and the frame's caller already carries its answer.
            return Ok(());
        };
        // A command drained into a read has left the queue, so the queue's
        // bound does not bound the reads: the in-flight count is its own,
        // the `client.group-updates` shape. The slot goes up here, before the
        // spawn, and the task frees it when it ends. A command past the cap
        // is dropped with a readout and no packet, as the pin's connector
        // exception drops its command (1722).
        let home_reads = self.home_reads.clone();
        let waiting = home_reads.fetch_add(1, Ordering::AcqRel);
        if waiting >= MAX_HOME_READS {
            home_reads.fetch_sub(1, Ordering::AcqRel);
            ferroan_diag::drop_bound(
                ferroan_diag::CLIENT_SERVER_TELEPORT_HOME_READS,
                Kind::Hard,
                MAX_HOME_READS as u64,
                waiting as u64 + 1,
                "server teleport",
            );
            return Ok(());
        }
        let agent = expect.agent_id;
        tokio::spawn(async move {
            // The slot frees when the task ends on any path: the answer sent,
            // the seat closed under it, or the serve that ended while the read
            // ran.
            struct Slot(Arc<AtomicUsize>);
            impl Drop for Slot {
                fn drop(&mut self) {
                    self.0.fetch_sub(1, Ordering::AcqRel);
                }
            }
            let _slot = Slot(home_reads);
            let outcome = home.home(agent).await;
            match tx.try_send(ServerTeleportCommand::Resolved(outcome)) {
                Ok(()) => {}
                // The queue is full of commands or answers the loop has not
                // drained: the limit, and the readout for it.
                Err(mpsc::error::TrySendError::Full(_)) => {
                    ferroan_diag::drop_bound(
                        ferroan_diag::CLIENT_SERVER_TELEPORT_QUEUE,
                        Kind::Hard,
                        crate::server_teleport::SERVER_TELEPORT_QUEUE as u64,
                        crate::server_teleport::SERVER_TELEPORT_QUEUE as u64 + 1,
                        "server teleport",
                    );
                }
                // The seat ended while the read ran: the serve is over, and
                // with it the agent's place here. C#'s answer would land on a
                // scene that dropped the presence; this drops the same way,
                // and silently — the ended seat is the lifecycle, not the
                // queue's limit, and `deliver`'s Closed arm answers it the
                // same way.
                Err(mpsc::error::TrySendError::Closed(_)) => {}
            }
        });
        Ok(())
    }

    /// The home resolution's answer: the pin's three refusals carry its own
    /// `SendTeleportFailed` sentences (1728, 1738, 1749 — "Home set not" is
    /// the pin's own missing-object wording, kept and recorded in
    /// `docs/TRANQUILLITY_BUGS.md`), and a failed read sends nothing, as
    /// C#'s exception does. What remains is `Teleport(sp, regionInfo
    /// .RegionHandle, uinfo.HomePosition, uinfo.HomeLookAt, SetLastToTarget |
    /// ViaHome)` (1753-1754), which is the core with those flags — its own
    /// child and in-transit checks included, since the read may have taken
    /// long enough for a viewer request to start a hop meanwhile.
    async fn teleport_home_resolved(
        &mut self,
        sock: &impl DatagramIo,
        to: SocketAddr,
        expect: &CircuitExpect,
        outcome: HomeOutcome,
    ) -> Result<(), CircuitError> {
        let (handle, position, look_at) = match outcome {
            HomeOutcome::Found(info) => (info.handle, info.position, info.look_at),
            HomeOutcome::NoUser => {
                return self
                    .send_teleport_failed(sock, to, expect, teleport::HOME_NO_USER)
                    .await;
            }
            HomeOutcome::NoHomeSet => {
                return self
                    .send_teleport_failed(sock, to, expect, teleport::HOME_NO_HOME_SET)
                    .await;
            }
            HomeOutcome::NoRegion => {
                return self
                    .send_teleport_failed(sock, to, expect, teleport::HOME_NO_REGION)
                    .await;
            }
            HomeOutcome::Failed => return Ok(()),
        };
        self.teleport_to(
            sock,
            to,
            expect,
            handle,
            position,
            look_at,
            teleport::SET_LAST_TO_TARGET | teleport::VIA_HOME,
        )
        .await
    }

    /// One `TeleportFailed` for the viewer this circuit serves.
    async fn send_teleport_failed(
        &mut self,
        sock: &impl DatagramIo,
        to: SocketAddr,
        expect: &CircuitExpect,
        reason: &str,
    ) -> Result<(), CircuitError> {
        let failed = teleport::failed_packet(expect.agent_id, reason);
        self.send_message(sock, to, &failed, true).await
    }

    /// The checks and sends both teleport doors share: the viewer's
    /// `TeleportLocationRequest` and the region's server-initiated spec.
    /// `EntityTransferModule.Teleport` (612-695) runs them for every caller —
    /// the child and in-transit refusals, the frozen region, the same-region
    /// landing or the far hop — and `Teleport`'s `Godlike` fold applies here
    /// too, off the region's cached godlike flag as it does for the viewer's
    /// request.
    #[allow(clippy::too_many_arguments)]
    async fn teleport_to(
        &mut self,
        sock: &impl DatagramIo,
        to: SocketAddr,
        expect: &CircuitExpect,
        handle: u64,
        position: [f32; 3],
        look_at: [f32; 3],
        flags: u32,
    ) -> Result<(), CircuitError> {
        let Some(region) = self.arrival.teleport.clone() else {
            let failed = teleport::failed_packet(expect.agent_id, FAIL_PROCESS);
            return self.send_message(sock, to, &failed, true).await;
        };
        if self.in_transit {
            let failed = teleport::failed_packet(expect.agent_id, FAIL_INCOMPLETE);
            return self.send_message(sock, to, &failed, true).await;
        }
        if self
            .return_slot
            .as_ref()
            .is_some_and(|slot| slot.is_child())
        {
            let failed = teleport::failed_packet(expect.agent_id, teleport::FAIL_CHILD);
            return self.send_message(sock, to, &failed, true).await;
        }
        // The circuit only decides whether this request stays here, and then
        // forwards it. The frame owns the landing and the IsFlying flag. The
        // source hop does not write the local pose: the destination
        // coordinates stay on the request.
        let Some(offset) = teleport::region_offset(handle, position, &region) else {
            if self.source_hop.is_some() {
                self.begin_hop_for(expect, handle, position, look_at, flags, to, &region);
            } else {
                let failed = teleport::failed_packet(expect.agent_id, FAIL_PROCESS);
                self.send_message(sock, to, &failed, true).await?;
            }
            return Ok(());
        };
        if !region.allow_movement {
            let failed = teleport::failed_packet(expect.agent_id, teleport::FAIL_FROZEN);
            self.send_message(sock, to, &failed, true).await?;
            return Ok(());
        }
        // TeleportStart needs a real send slot before we move the presence.
        self.check_reliable_room()?;
        if self.pending_teleports >= MAX_PENDING_TELEPORTS {
            ferroan_diag::refuse(
                ferroan_diag::UDP_PENDING_TELEPORTS,
                Kind::Hard,
                MAX_PENDING_TELEPORTS as u64,
                self.pending_teleports as u64 + 1,
                "udp",
            );
            let failed = teleport::failed_packet(expect.agent_id, FAIL_INCOMPLETE);
            self.send_message(sock, to, &failed, true).await?;
            return Ok(());
        }
        let mut flags = flags;
        if region.godlike {
            flags |= GODLIKE;
        }
        let moved = match self
            .teleport_scene(expect.agent_id, &region, offset, look_at, flags)
            .await
        {
            Ok(moved) => moved,
            Err(_) => {
                let failed = teleport::failed_packet(expect.agent_id, FAIL_PROCESS);
                self.send_message(sock, to, &failed, true).await?;
                return Ok(());
            }
        };
        self.send_local(sock, to, expect, &region, &moved).await?;
        Ok(())
    }

    async fn send_local(
        &mut self,
        sock: &impl DatagramIo,
        to: SocketAddr,
        expect: &CircuitExpect,
        region: &crate::teleport::TeleportRegion,
        moved: &SceneMove,
    ) -> Result<(), CircuitError> {
        let start = teleport::start_packet(moved.flags);
        self.send_message(sock, to, &start, true).await?;
        let local =
            teleport::local_packet(expect.agent_id, moved.position, moved.look_at, moved.flags);
        self.enqueue_task(&local)?;
        self.arrival.position = moved.position;
        self.arrival.look_at = moved.look_at;
        *region
            .position
            .lock()
            .unwrap_or_else(|poison| poison.into_inner()) = moved.position;
        Ok(())
    }

    /// The far half of [`Self::teleport_to`]: the transfer task the source hop
    /// runs, for the viewer's request and the region's server-initiated spec
    /// alike. `DoTeleportInternal` sends its `TeleportStart` from the same
    /// place for both callers (`EntityTransferModule.cs` 1013-1015); the
    /// flags carry whatever the caller passed, folded with `Godlike` here as
    /// `Teleport` folds it (628-633).
    #[allow(clippy::too_many_arguments)]
    fn begin_hop_for(
        &mut self,
        expect: &CircuitExpect,
        handle: u64,
        position: [f32; 3],
        look_at: [f32; 3],
        flags: u32,
        to: SocketAddr,
        region: &crate::teleport::TeleportRegion,
    ) {
        let (Some(hop), Some(tx)) = (self.source_hop.clone(), self.hop_tx.clone()) else {
            return;
        };
        let mut flags = flags;
        if region.godlike {
            flags |= GODLIKE;
        }
        // `else if (sp.Flying)` and `CopyTo`'s camera center and rotations:
        // asked now, so the answer follows every AgentUpdate already queued.
        // Later updates are dropped while in transit.
        let departure = self
            .login_scene
            .as_ref()
            .map(|scene| scene(expect.agent_id, SceneCall::Departure));
        let mut hop_request = HopRequest {
            agent_id: expect.agent_id,
            session_id: expect.session_id,
            region_handle: handle,
            position,
            look_at,
            flags,
            client_ip: to.ip().to_string(),
            pose: HopPose::default(),
            throttle: self.throttle.clone(),
        };
        self.in_transit = true;
        self.bake = None;
        self.note_slot_transit(true);
        self.hop_agent = expect.agent_id;
        let out = HopOut::new(tx);
        tokio::spawn(async move {
            let _settle = SettleOnDrop(out.clone());
            if let Some(departure) = departure
                && let Ok(SceneReply::Departure(departure)) = departure.reply().await
            {
                if departure.flying {
                    hop_request.flags |= IS_FLYING;
                }
                hop_request.pose = departure.pose;
            }
            hop.start(hop_request, out).await;
        });
    }

    /// The world-map replies the region's worker finished. `SendMapBlock` only
    /// queues on the Land category (`LLClientView.cs` 2209 and 2238), so each
    /// reply joins `pending_land` behind the arrival's own land packets. A
    /// name search's alert follows the blocks the way the handler sent it
    /// (MapSearchModule.cs 111-112 and 151, 156-160): `SendAlertMessage` and
    /// `SendAgentAlertMessage` both write on the Task category
    /// (`LLClientView.cs` 3186-3192 and 3232-3243), so each joins
    /// `pending_task`.
    async fn drain_map_blocks(&mut self) -> Result<(), CircuitError> {
        let Some(map_blocks) = self.map_blocks.as_mut() else {
            return Ok(());
        };
        for replies in map_blocks.drain() {
            for message in replies.messages {
                self.pending_land.push_back(encode_payload(&message)?);
            }
            for alert in replies.alerts {
                // The same builders the other alert senders use, so the text
                // field's byte rule — the recording at
                // `fixtures/alert-bytes/str2bytes.txt` — is written once.
                let payload = match alert {
                    MapSearchAlert::ShortName => encode_payload(&alert_message(SHORT_NAME_ALERT))?,
                    MapSearchAlert::NoMatches => {
                        encode_payload(&agent_alert(replies.agent, NO_MATCHES_ALERT, true))?
                    }
                };
                self.pending_task.push_back(payload);
            }
        }
        Ok(())
    }

    async fn drain_hop(&mut self, sock: &impl DatagramIo) -> Result<(), CircuitError> {
        let mut commands = Vec::new();
        if let Some(rx) = self.hop_rx.as_mut() {
            while let Ok(command) = rx.try_recv() {
                commands.push(command);
            }
        }
        for command in commands {
            self.apply_hop(sock, command).await?;
        }
        Ok(())
    }

    fn note_slot_transit(&self, transit: bool) {
        if let Some(slot) = &self.return_slot {
            slot.note_transit(transit);
        }
    }

    async fn apply_hop(
        &mut self,
        sock: &impl DatagramIo,
        command: HopCommand,
    ) -> Result<(), CircuitError> {
        match command {
            HopCommand::Settle => {
                self.in_transit = false;
                self.note_slot_transit(false);
                Ok(())
            }
            HopCommand::Start { flags, done } => {
                let sent = self
                    .send_reliable(sock, &teleport::start_packet(flags))
                    .await?;
                let _ = done.send(sent);
                Ok(())
            }
            HopCommand::Failed { reason, done } => {
                let sent = self
                    .send_reliable(sock, &teleport::failed_packet(self.hop_agent, &reason))
                    .await?;
                let _ = done.send(sent);
                Ok(())
            }
            HopCommand::Map { message, done } => {
                // `SendMapBlock` only queues on the land category.
                let queued = self.peer.is_some();
                if queued {
                    self.pending_land.push_back(encode_payload(&message)?);
                }
                let _ = done.send(queued);
                Ok(())
            }
            HopCommand::Leave { done } => {
                self.leave = true;
                let _ = done.send(true);
                Ok(())
            }
        }
    }

    /// The child update arrived. The region marks root, then this circuit sends
    /// the arrival at the update's position.
    async fn finish_return(
        &mut self,
        agent: Uuid,
        pose: crate::return_hop::ReturnPose,
    ) -> Result<(), CircuitError> {
        if pose.origin.is_nil() {
            self.return_started = false;
            return Ok(());
        }
        self.arrival.look_at = pose.look_at;
        // A full inbound queue does not stop the return. The arrival packet
        // reads the frame. This token carries the position the frame stored,
        // or the mailbox position when the frame did not accept the post.
        let mailbox = pose.position;
        let position = self.complete_scene(agent, pose).await.unwrap_or(mailbox);
        self.arrival.position = position;
        let Some(slot) = self.return_slot.clone() else {
            self.return_started = false;
            return Ok(());
        };
        let (completed, completion) = oneshot::channel();
        if slot
            .promote(RootArrival {
                completed,
                position,
            })
            .await
        {
            self.arrival_completion = Some(completion);
        } else {
            self.return_started = false;
        }
        Ok(())
    }

    /// A child viewer opened the circuit again from another endpoint.
    /// The authorised circuit and its caps stay; only the UDP peer moves.
    async fn retarget_child(
        &mut self,
        sock: &impl DatagramIo,
        from: SocketAddr,
        expect: &CircuitExpect,
        packet: &IncomingPacket,
    ) -> Result<bool, CircuitError> {
        if !self
            .return_slot
            .as_ref()
            .is_some_and(|slot| slot.is_child())
        {
            return Ok(false);
        }
        Self::immediate_ack(sock, from, packet.sequence).await;
        let Ok(code) = packet.decode::<UseCircuitCode>() else {
            return Ok(true);
        };
        if code.circuit_code.code != expect.circuit_code
            || !same_agent(code.circuit_code.id, code.circuit_code.session_id, expect)
        {
            return Ok(true);
        }
        self.peer = Some(from);
        self.seat_bake(expect);
        self.last_received = Instant::now();
        let handshake = self
            .handshake
            .build(self.handshake.estate_owner == expect.agent_id, false);
        self.send_message(sock, from, &handshake, true).await?;
        Ok(true)
    }

    /// A full reliable window answers the hop with false and leaves the circuit up.
    async fn send_reliable<M: Msg>(
        &mut self,
        sock: &impl DatagramIo,
        message: &M,
    ) -> Result<bool, CircuitError> {
        let Some(peer) = self.peer else {
            return Ok(false);
        };
        match self.send_message(sock, peer, message, true).await {
            Ok(()) => Ok(true),
            Err(CircuitError::TooManyUnacked(_)) => Ok(false),
            Err(error) => Err(error),
        }
    }
}

/// Sends settle if the hop task ends without reaching its own clear.
struct SettleOnDrop(HopOut);

impl Drop for SettleOnDrop {
    fn drop(&mut self) {
        self.0.try_settle();
    }
}

fn wire(payload: &Payload, sequence: u32, reliable: bool, resent: bool) -> Vec<u8> {
    let mut bytes = Vec::new();
    packet::build_raw(
        &payload.bytes,
        payload.coding == Coding::Zero,
        sequence,
        reliable,
        resent,
        &[],
        &mut bytes,
    );
    if payload.coding == Coding::Preencoded {
        bytes[0] |= ferroan_protocol::PacketFlags::ZEROCODED;
    }
    bytes
}

/// [`encode_payload`] for an `ImprovedInstantMessage`, with the zero coding
/// taken off (Q625).
///
/// `LLClientView.SendInstantMessage` does not go through the packet pool: it
/// copies a fixed ten-byte header into a fresh UDP buffer and writes the body
/// after it (`LLClientView.cs` 1176-1179). That header is
/// `{ MSG_RELIABLE, 0, 0, 0, 0, 0, 0xff, 0xff, 0, 254 }` and its own comment
/// reads "not doing spec zeroencode on this" (1160-1165), so the packet is
/// reliable and plain. The template marks the message `Zerocoded`, which is
/// what the packet class would do, and the captured server datagram in
/// `fixtures/trailing/improved-instant-message.bin` starts with 0x40 —
/// [`ferroan_protocol::PacketFlags::RELIABLE`] and not
/// [`ferroan_protocol::PacketFlags::ZEROCODED`].
/// `Utils.BytesToString` (`LLClientView.cs` 9133 reads the message through
/// it): the UTF-8 text with one trailing NUL dropped and an embedded one kept.
/// This is not [`ferroan_protocol::field_str`], which stops at the first NUL
/// and is what the fixed fields use, and not
/// [`ferroan_protocol::field_to_string`], which is what 9132 reads the name
/// through and the two text reads of this packet are the two the review of
/// Q625 named.
fn message_str(bytes: &[u8]) -> String {
    let bytes = bytes.strip_suffix(&[0]).unwrap_or(bytes);
    String::from_utf8_lossy(bytes).into_owned()
}

fn im_payload(
    message: &ferroan_protocol::msgs::ImprovedInstantMessage,
) -> Result<Payload, CircuitError> {
    Ok(Payload {
        coding: Coding::Plain,
        ..encode_payload(message)?
    })
}

fn encode_payload<M: Msg>(message: &M) -> Result<Payload, CircuitError> {
    let mut writer = Writer::new();
    M::ID.encode(&mut writer.buf);
    message.encode_body(&mut writer);
    if writer.buf.len() + packet::HEADER_SIZE > MAX_DATAGRAM {
        ferroan_diag::refuse(
            UDP_DATAGRAM,
            Kind::Hard,
            MAX_DATAGRAM as u64,
            (writer.buf.len() + packet::HEADER_SIZE) as u64,
            "udp",
        );
        return Err(CircuitError::TooLarge);
    }
    Ok(Payload {
        bytes: writer.buf,
        coding: if M::ZEROCODED {
            Coding::Zero
        } else {
            Coding::Plain
        },
        reliable: true,
    })
}

fn rez_request(message: &ObjectAdd) -> AddedPrim {
    let data = &message.object_data;
    AddedPrim {
        group: message.agent_data.group_id,
        pcode: data.p_code,
        state: data.state,
        path_curve: data.path_curve,
        profile_curve: data.profile_curve,
        path_begin: data.path_begin,
        path_end: data.path_end,
        path_scale_x: data.path_scale_x,
        path_scale_y: data.path_scale_y,
        path_shear_x: data.path_shear_x,
        path_shear_y: data.path_shear_y,
        path_twist: data.path_twist,
        path_twist_begin: data.path_twist_begin,
        path_radius_offset: data.path_radius_offset,
        path_taper_x: data.path_taper_x,
        path_taper_y: data.path_taper_y,
        path_revolutions: data.path_revolutions,
        path_skew: data.path_skew,
        profile_begin: data.profile_begin,
        profile_end: data.profile_end,
        profile_hollow: data.profile_hollow,
        ray_start: data.ray_start.to_array(),
        ray_end: data.ray_end.to_array(),
        ray_target: data.ray_target_id,
        ray_end_is_intersection: data.ray_end_is_intersection,
        scale: data.scale.to_array(),
        rotation: data.rotation.to_array(),
        add_flags: data.add_flags,
    }
}

/// The `parcel.update-text` bound (docs/LIMITS.md): the bytes one `Variable`
/// string field of a `ParcelPropertiesUpdate` may carry. The pin bounds none;
/// it stores whatever a reliable packet holds. The first field over the bound
/// refuses the whole update, reported through `ferroan_diag`.
/// The template gives the packet's four text fields a one-byte length
/// (`Variable 1` in message_template.msg), so a decoded string can never
/// exceed 255 bytes and the pin stores at most that. The check is a backstop
/// at the copy site: if a template move widens a field, the update reports
/// `parcel.update-text` instead of growing the parcel past the headroom
/// `parcel.text` keeps (docs/LIMITS.md).
const PARCEL_UPDATE_TEXT_MAX: usize = 255;

fn update_text_within_bounds(bytes: &[u8], field: &'static str) -> bool {
    if bytes.len() > PARCEL_UPDATE_TEXT_MAX {
        ferroan_diag::refuse(
            ferroan_diag::PARCEL_UPDATE_TEXT,
            Kind::Hard,
            PARCEL_UPDATE_TEXT_MAX as u64,
            bytes.len() as u64,
            field,
        );
        return false;
    }
    true
}

/// The args `LLClientView.HandleParcelPropertiesUpdate` (10908-10930) builds
/// from the packet: every field is always set from it, the media details and
/// the avatar settings are not in the packet so they stay at their defaults
/// and the flag stays true. The packet's `Flags` field is not read by the
/// handler (docs/found/Q647.md).
fn parcel_update_args(
    data: &ferroan_protocol::msgs::parcel_properties_update::ParcelData,
) -> ferroan_scene::parcels::edit::LandUpdateArgs {
    ferroan_scene::parcels::edit::LandUpdateArgs {
        auth_buyer: data.auth_buyer_id,
        category: data.category,
        desc: field_str(&data.desc),
        group: data.group_id,
        landing_type: data.landing_type,
        media_auto_scale: data.media_auto_scale,
        media_id: data.media_id,
        media_url: field_str(&data.media_url),
        music_url: field_str(&data.music_url),
        name: field_str(&data.name),
        parcel_flags: data.parcel_flags,
        pass_hours: data.pass_hours,
        pass_price: data.pass_price,
        sale_price: data.sale_price,
        snapshot: data.snapshot_id,
        user_location: data.user_location.to_array(),
        user_look_at: data.user_look_at.to_array(),
        without_media_details: true,
        ..Default::default()
    }
}

fn same_agent(agent_id: Uuid, session_id: Uuid, expect: &CircuitExpect) -> bool {
    agent_id == expect.agent_id && session_id == expect.session_id
}

/// One bound of a `ParcelDivide` or `ParcelJoin` selection, as
/// `HandleParcelDivide` (`LLClientView.cs` 10886-10889) rounds it:
/// `(int)MathF.Round(value)`. `MathF.Round` is midpoint to even and the cast
/// saturates, so a NaN bound answers 0 and an infinity an `i32` limit — the
/// same two facts `ferroan-scene`'s `round_half_to_even` records for
/// `ParcelPropertiesRequest`. A bound past the region edge is refused at the
/// scene, where `GetLandObject` throws in the pin.
fn divide_bound(value: f32) -> i32 {
    value.round_ties_even() as i32
}
fn valid_packet_ids(packet: &IncomingPacket, expect: &CircuitExpect) -> bool {
    // NeedValidateIDs is every template message whose AgentData block carries
    // both ids. A short body cannot hold them and is dropped before ACKs.
    let Some(check) = ferroan_protocol::id_check(packet.id) else {
        return true;
    };
    let (Some(agent), Some(session)) = (
        uuid_at(&packet.body, check.agent),
        uuid_at(&packet.body, check.session),
    ) else {
        return false;
    };
    same_agent(agent, session, expect)
}

fn uuid_at(body: &[u8], offset: usize) -> Option<Uuid> {
    let bytes = body.get(offset..offset + 16)?;
    let mut raw = [0u8; 16];
    raw.copy_from_slice(bytes);
    Some(Uuid::from_bytes(raw))
}
/// Remembered UseCircuitCode datagrams for logins that have not started serving.
/// One slot per source address for 40 ordinary roots and the 21 staff bypass places.
pub const PENDING_LOGINS: usize = 61;
/// Datagrams kept for one pending login. Pin8's queue is unbounded.
const PENDING_BURST_CAP: usize = 32;
/// `LLUDPServer.PacketReceived` stores the pending queue with a 60 second expiry.
const PENDING_LOGIN_TTL: Duration = Duration::from_secs(60);
const INBOX_CAP: usize = 128;
/// Refused `AgentAnimation` posts kept on one circuit. C# `packetInbox` is
/// unbounded. One viewer sends a short burst of starts and stops; the
/// circuit inbox holds 128 datagrams of every kind, so 64 covers that burst
/// while `region.scene-inbound` stays full.
const INBOUND_RETRY_CAP: usize = 64;

struct Datagram {
    from: SocketAddr,
    bytes: Vec<u8>,
}

/// Packets from one source that arrived before its serve was registered.
/// The first is `UseCircuitCode`. Later ones are the viewer's login burst
/// (`CompleteAgentMovement`, `AgentThrottle`), which Pin8 keeps in
/// `m_pendingCache` and replays once the client exists.
struct PendingLogin {
    from: SocketAddr,
    /// When this `UseCircuitCode` was stored. A resend does not refresh it.
    seen: Instant,
    packets: VecDeque<Vec<u8>>,
}

struct Inbox {
    queue: Mutex<VecDeque<Datagram>>,
    notify: Notify,
}

impl Inbox {
    fn new() -> Self {
        Self {
            queue: Mutex::new(VecDeque::new()),
            notify: Notify::new(),
        }
    }

    fn push(&self, datagram: Datagram) {
        let mut queue = self
            .queue
            .lock()
            .unwrap_or_else(|poison| poison.into_inner());
        if queue.len() >= INBOX_CAP {
            ferroan_diag::refuse(
                UDP_CIRCUIT_INBOX,
                Kind::Hard,
                INBOX_CAP as u64,
                (queue.len() + 1) as u64,
                "udp",
            );
            return;
        }
        queue.push_back(datagram);
        self.notify.notify_one();
    }

    fn pop(&self) -> Option<Datagram> {
        self.queue
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
            .pop_front()
    }
}

struct UnboundServe {
    id: u64,
    expect: CircuitExpect,
    inbox: Arc<Inbox>,
}

/// A circuit code accepted before its lookups. The pending `UseCircuitCode`
/// for this login stays past the 60 second cache until the login is served
/// or `until`, when the connect wait has one.
#[derive(Clone, Copy)]
struct ReservedLogin {
    id: u64,
    expect: CircuitExpect,
    until: Option<Instant>,
}

struct Fan {
    bound: HashMap<SocketAddr, u64>,
    senders: HashMap<u64, Arc<Inbox>>,
    unbound: VecDeque<UnboundServe>,
    pending: VecDeque<PendingLogin>,
    reserved: Vec<ReservedLogin>,
}

struct SharedUdp {
    socket: CountingSocket,
    fan: Mutex<Fan>,
}

struct PublishedThrottle {
    generation: u64,
    share: ThrottleShare,
}

/// Category trees the simulation service can pack and scale while a circuit runs.
struct ThrottleBoard {
    slots: Mutex<HashMap<Uuid, PublishedThrottle>>,
    generation: AtomicU64,
}

impl ThrottleBoard {
    fn new() -> Arc<Self> {
        Arc::new(Self {
            slots: Mutex::new(HashMap::new()),
            generation: AtomicU64::new(1),
        })
    }

    fn publish(self: &Arc<Self>, agent: Uuid, share: ThrottleShare) -> ThrottleLease {
        let generation = self.generation.fetch_add(1, Ordering::Relaxed);
        self.slots
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
            .insert(agent, PublishedThrottle { generation, share });
        ThrottleLease {
            board: Arc::clone(self),
            agent,
            generation,
        }
    }

    /// Publish `share`, after applying a stored child `AgentData` blob at factor 1.
    ///
    /// The apply happens before the tree is visible and before the serve reads
    /// a viewer `AgentThrottle`. `CopyFrom` does this once the presence exists
    /// (`ScenePresence.cs` 5332–5333, after `Scene.cs` 4805–4809).
    fn publish_applying(
        self: &Arc<Self>,
        agent: Uuid,
        share: ThrottleShare,
        slot: Option<&crate::return_hop::ReturnSlot>,
    ) -> ThrottleLease {
        if let Some(blob) = slot.and_then(crate::return_hop::ReturnSlot::child_throttles) {
            share.set_throttles(&blob, 1.0);
        }
        self.publish(agent, share)
    }

    fn share(&self, agent: Uuid) -> Option<ThrottleShare> {
        self.slots
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
            .get(&agent)
            .map(|slot| slot.share.clone())
    }
}

/// Removes this generation's published tree when the circuit, or the test, ends.
pub struct ThrottleLease {
    board: Arc<ThrottleBoard>,
    agent: Uuid,
    generation: u64,
}

impl Drop for ThrottleLease {
    fn drop(&mut self) {
        let mut slots = self
            .board
            .slots
            .lock()
            .unwrap_or_else(|poison| poison.into_inner());
        if slots
            .get(&self.agent)
            .is_some_and(|slot| slot.generation == self.generation)
        {
            slots.remove(&self.agent);
        }
    }
}

struct CircuitInner {
    shared: Arc<SharedUdp>,
    handshake: Mutex<HandshakeConfig>,
    timing: Mutex<CircuitTiming>,
    reader: Mutex<Option<tokio::task::JoinHandle<()>>>,
    next_id: AtomicU64,
    /// One parent bucket for every circuit on this listener.
    scene_throttle: Mutex<Arc<SceneThrottle>>,
    /// Live category trees, keyed by the agent the circuit is serving.
    throttles: Arc<ThrottleBoard>,
    /// Shared by every serve on this socket. Empty until [`CircuitServer::enable_chat`].
    chat: Mutex<Option<RegionChat>>,
    /// Login metadata awaiting its serve. It cannot receive chat.
    waiting_chat: Mutex<HashMap<Uuid, (RegionChat, String)>>,
    /// Login posts its landed pose here and reads that record back.
    login_scene: Mutex<Option<LoginScene>>,
    /// Name lookups for `UUIDNameRequest`. Empty until the region installs its cache.
    names: Mutex<Option<RegionNames>>,
    /// World-map blocks for `MapBlockRequest`. Empty until the region installs it.
    world_map: Mutex<Option<WorldMap>>,
    /// Seats for server-initiated teleports (Q482c), one per served agent.
    /// Empty until the region installs its hub together with the home source.
    teleport_hub: Mutex<Option<ServerTeleportHub>>,
    /// The region's home read for `ServerTeleport::Home`. Empty with the hub.
    home_source: Mutex<Option<Arc<dyn HomeSource>>>,
}

impl Drop for CircuitInner {
    fn drop(&mut self) {
        if let Some(reader) = self
            .reader
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
            .take()
        {
            reader.abort();
        }
    }
}

/// One viewer's packets, taken from the shared UDP socket.
struct SessionSock {
    shared: Arc<SharedUdp>,
    id: u64,
    inbox: Arc<Inbox>,
}

impl SessionSock {
    fn copy_in(&self, buf: &mut [u8]) -> io::Result<Option<(usize, SocketAddr)>> {
        let Some(datagram) = self.inbox.pop() else {
            return Ok(None);
        };
        if datagram.bytes.len() > buf.len() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "datagram exceeds the receive buffer",
            ));
        }
        buf[..datagram.bytes.len()].copy_from_slice(&datagram.bytes);
        Ok(Some((datagram.bytes.len(), datagram.from)))
    }
}

impl Drop for SessionSock {
    fn drop(&mut self) {
        let mut fan = self
            .shared
            .fan
            .lock()
            .unwrap_or_else(|poison| poison.into_inner());
        fan.bound.retain(|_, id| *id != self.id);
        fan.senders.remove(&self.id);
        fan.unbound.retain(|waiter| waiter.id != self.id);
    }
}

impl DatagramIo for SessionSock {
    async fn recv_from(&self, buf: &mut [u8]) -> io::Result<(usize, SocketAddr)> {
        loop {
            if let Some(datagram) = self.copy_in(buf)? {
                return Ok(datagram);
            }
            self.inbox.notify.notified().await;
        }
    }

    fn try_recv_from(&self, buf: &mut [u8]) -> io::Result<Option<(usize, SocketAddr)>> {
        self.copy_in(buf)
    }

    async fn send_to(&self, buf: &[u8], to: SocketAddr) -> io::Result<usize> {
        self.shared.socket.send_to(buf, to).await
    }
}

fn use_circuit(bytes: &[u8]) -> Option<IncomingPacket> {
    let packet = packet::parse_packet(bytes).ok()?;
    (packet.id == UseCircuitCode::ID).then_some(packet)
}

fn expect_matches(packet: &IncomingPacket, expect: &CircuitExpect) -> bool {
    let Ok(code) = packet.decode::<UseCircuitCode>() else {
        return false;
    };
    code.circuit_code.code == expect.circuit_code
        && same_agent(code.circuit_code.id, code.circuit_code.session_id, expect)
}

fn datagram_matches(bytes: &[u8], expect: &CircuitExpect) -> bool {
    use_circuit(bytes).is_some_and(|packet| expect_matches(&packet, expect))
}

/// Same circuit code, agent and session. A resend may carry a new sequence.
fn login_matches(packet: &IncomingPacket, stored: &[u8]) -> bool {
    let Ok(next) = packet.decode::<UseCircuitCode>() else {
        return false;
    };
    let Some(stored) = use_circuit(stored) else {
        return false;
    };
    let Ok(first) = stored.decode::<UseCircuitCode>() else {
        return false;
    };
    next.circuit_code.code == first.circuit_code.code
        && next.circuit_code.id == first.circuit_code.id
        && next.circuit_code.session_id == first.circuit_code.session_id
}

fn reservation_holds(item: &ReservedLogin, packet: &IncomingPacket, now: Instant) -> bool {
    item.until.is_none_or(|until| now < until) && expect_matches(packet, &item.expect)
}

fn pending_is_reserved(login: &PendingLogin, reserved: &[ReservedLogin], now: Instant) -> bool {
    let Some(bytes) = login.packets.front() else {
        return false;
    };
    let Some(packet) = use_circuit(bytes) else {
        return false;
    };
    reserved
        .iter()
        .any(|item| reservation_holds(item, &packet, now))
}

/// Drop pending logins older than 60 seconds. A code reserved at accept stays
/// until that login is served or its connect deadline passes.
fn expire_pending(fan: &mut Fan, now: Instant) {
    let reserved = fan.reserved.clone();
    fan.pending.retain(|login| {
        now.saturating_duration_since(login.seen) < PENDING_LOGIN_TTL
            || pending_is_reserved(login, &reserved, now)
    });
}

fn release_reservation(fan: &mut Fan, expect: &CircuitExpect) {
    fan.reserved.retain(|item| {
        item.expect.agent_id != expect.agent_id
            || item.expect.session_id != expect.session_id
            || item.expect.circuit_code != expect.circuit_code
    });
}

/// Route one datagram. Returns a source and sequence to ACK when the datagram
/// is kept for a serve that has not started. A matching waiter ACKs it itself.
///
/// An unbound serve is matched before any pending login from the same
/// endpoint, so a new `UseCircuitCode` is not swallowed by one nobody claimed.
/// While a login is waiting, later packets from that endpoint stay in its
/// burst. A `UseCircuitCode` with the same code, agent and session is
/// acknowledged and not queued again. Any other `UseCircuitCode` replaces the
/// entry and drops the old burst. An unreserved entry expires after 60
/// seconds. A code reserved at accept stays until that login is served or
/// its login-connect deadline passes. A serve that accepts a different code
/// drops the old burst as well.
fn route(shared: &SharedUdp, from: SocketAddr, bytes: Vec<u8>) -> Option<(SocketAddr, u32)> {
    let mut fan = shared
        .fan
        .lock()
        .unwrap_or_else(|poison| poison.into_inner());
    if let Some(id) = fan.bound.get(&from).copied() {
        if let Some(inbox) = fan.senders.get(&id) {
            inbox.push(Datagram { from, bytes });
        }
        return None;
    }
    if bytes.len() > MAX_DATAGRAM {
        ferroan_diag::refuse(
            UDP_DATAGRAM,
            Kind::Hard,
            MAX_DATAGRAM as u64,
            bytes.len() as u64,
            "udp",
        );
        ferroan_diag::log_malformed("udp", &bytes, "datagram exceeds udp.datagram");
        return None;
    }
    let now = Instant::now();
    expire_pending(&mut fan, now);
    if let Some(packet) = use_circuit(&bytes)
        && let Some(pos) = fan
            .unbound
            .iter()
            .position(|waiter| expect_matches(&packet, &waiter.expect))
        && let Some(waiter) = fan.unbound.remove(pos)
    {
        // The new code won. Drop the burst HandleUseCircuitCode would remove
        // when the earlier login is no longer the one being accepted.
        fan.pending.retain(|login| login.from != from);
        fan.bound.insert(from, waiter.id);
        waiter.inbox.push(Datagram { from, bytes });
        return None;
    }
    if let Some(pos) = fan.pending.iter().position(|queued| queued.from == from) {
        if let Some(packet) = use_circuit(&bytes) {
            let same = fan
                .pending
                .get(pos)
                .and_then(|login| login.packets.front())
                .is_some_and(|stored| login_matches(&packet, stored));
            if same {
                // A live resend must not be the oldest login when the cache is full.
                if let Some(login) = fan.pending.remove(pos) {
                    fan.pending.push_back(login);
                }
                return Some((from, packet.sequence));
            }
            fan.pending.remove(pos);
            fan.pending.push_back(PendingLogin {
                from,
                seen: now,
                packets: VecDeque::from([bytes]),
            });
            return Some((from, packet.sequence));
        }
        let login = fan.pending.get_mut(pos)?;
        if login.packets.len() >= PENDING_BURST_CAP {
            ferroan_diag::refuse(
                UDP_PENDING_LOGIN_BURST,
                Kind::Hard,
                PENDING_BURST_CAP as u64,
                (login.packets.len() + 1) as u64,
                "udp",
            );
            return None;
        }
        login.packets.push_back(bytes);
        return None;
    }
    let packet = use_circuit(&bytes)?;
    if fan.pending.len() >= PENDING_LOGINS {
        ferroan_diag::drop_bound(
            UDP_PENDING_LOGINS,
            Kind::Hard,
            PENDING_LOGINS as u64,
            (fan.pending.len() + 1) as u64,
            "udp",
        );
        fan.pending.pop_front();
    }
    fan.pending.push_back(PendingLogin {
        from,
        seen: now,
        packets: VecDeque::from([bytes]),
    });
    Some((from, packet.sequence))
}

async fn read_loop(shared: Arc<SharedUdp>) {
    let mut buf = [0u8; MAX_DATAGRAM + 1];
    loop {
        let received = shared.socket.recv_from(&mut buf).await;
        let (len, from) = match received {
            Ok(pair) => pair,
            Err(_) => {
                tokio::time::sleep(Duration::from_millis(1)).await;
                continue;
            }
        };
        let bytes = buf[..len].to_vec();
        if let Some((to, sequence)) = route(&shared, from, bytes) {
            State::immediate_ack(&shared.socket, to, sequence).await;
        }
    }
}

/// One accepted login's circuit code. Dropping it allows the 60 second expiry.
pub struct LoginReservation {
    shared: Arc<SharedUdp>,
    id: u64,
}

impl Drop for LoginReservation {
    fn drop(&mut self) {
        let mut fan = self
            .shared
            .fan
            .lock()
            .unwrap_or_else(|poison| poison.into_inner());
        fan.reserved.retain(|item| item.id != self.id);
    }
}

/// One UDP listener with the region settings to announce.
///
/// Several logins share the socket. Each serve receives only its own peer,
/// plus the UseCircuitCode that opened it and the packets that arrived while
/// that login was still waiting. A login packet that arrives before its serve
/// is acknowledged and kept, with that burst, for that serve.
pub struct CircuitServer {
    inner: Arc<CircuitInner>,
}

impl Clone for CircuitServer {
    fn clone(&self) -> Self {
        Self {
            inner: Arc::clone(&self.inner),
        }
    }
}

impl CircuitServer {
    pub async fn bind() -> Result<Self, CircuitError> {
        Self::bind_at(SocketAddr::from((Ipv4Addr::LOCALHOST, 0))).await
    }
    pub async fn bind_at(address: SocketAddr) -> Result<Self, CircuitError> {
        Ok(Self {
            inner: Arc::new(CircuitInner {
                shared: Arc::new(SharedUdp {
                    socket: CountingSocket::bind(address).await?,
                    fan: Mutex::new(Fan {
                        bound: HashMap::new(),
                        senders: HashMap::new(),
                        unbound: VecDeque::new(),
                        pending: VecDeque::new(),
                        reserved: Vec::new(),
                    }),
                }),
                handshake: Mutex::new(HandshakeConfig::for_region(Uuid::nil())),
                timing: Mutex::new(CircuitTiming::default()),
                reader: Mutex::new(None),
                next_id: AtomicU64::new(1),
                scene_throttle: Mutex::new(SceneThrottle::configured(CircuitThrottle::default())),
                throttles: ThrottleBoard::new(),
                chat: Mutex::new(None),
                waiting_chat: Mutex::new(HashMap::new()),
                login_scene: Mutex::new(None),
                names: Mutex::new(None),
                world_map: Mutex::new(None),
                teleport_hub: Mutex::new(None),
                home_source: Mutex::new(None),
            }),
        })
    }

    /// Arm the frame thread that owns login poses. Later serves post there.
    pub fn set_login_scene(&self, scene: LoginScene) {
        *self
            .inner
            .login_scene
            .lock()
            .unwrap_or_else(|poison| poison.into_inner()) = Some(scene);
    }

    /// Record inbound and outbound datagrams. The region keeps running when this fails.
    pub fn open_datagram_log(&self, path: &std::path::Path) -> io::Result<()> {
        let log = DatagramLog::create(path)?;
        self.inner.shared.socket.set_log(Arc::new(log));
        Ok(())
    }

    /// Turn on local chat for every serve that later calls [`Self::attach_chat`].
    pub fn enable_chat(&self) {
        let mut chat = self
            .inner
            .chat
            .lock()
            .unwrap_or_else(|poison| poison.into_inner());
        if chat.is_none() {
            *chat = Some(RegionChat::new());
        }
    }

    /// Where a deliverer outside the serves reads this listener's chat seats
    /// at the moment it delivers: every live circuit seated for chat then,
    /// or nobody before [`Self::enable_chat`] or once the server is gone. The
    /// source holds the server weakly, so it never keeps the socket open.
    pub fn chat_audience_source(&self) -> crate::chat::AudienceSource {
        let inner = Arc::downgrade(&self.inner);
        Arc::new(move || {
            let chat = inner.upgrade().and_then(|inner| {
                inner
                    .chat
                    .lock()
                    .unwrap_or_else(|poison| poison.into_inner())
                    .clone()
            });
            match chat {
                Some(chat) => chat.audience(),
                None => crate::chat::ChatAudience::empty(),
            }
        })
    }

    /// Record the login pose and name. A valid UseCircuitCode seats the viewer for chat.
    /// `owner` is the circuit generation. A view child already seated keeps its pose.
    pub fn attach_chat(&self, agent: Uuid, name: String, position: [f32; 3], owner: Uuid) {
        let chat = self
            .inner
            .chat
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
            .clone();
        let Some(chat) = chat else {
            return;
        };
        let scene = self
            .inner
            .login_scene
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
            .clone();
        if let Some(scene) = scene {
            let pose = LoginPose {
                position,
                rotation: LOGIN_ROTATION,
                velocity: [0.0, 0.0, 0.0],
                control_flags: 0,
                draw_distance: LOGIN_DRAW_DISTANCE,
            };
            let _ = scene(agent, SceneCall::Pose(pose, owner));
        }
        self.inner
            .waiting_chat
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
            .insert(agent, (chat, name));
    }

    /// Keep `names` when this circuit has none yet, so creator inserts and
    /// `UUIDNameRequest` share one cache. A second install is left unused.
    pub fn install_names(&self, names: RegionNames) {
        let mut slot = self
            .inner
            .names
            .lock()
            .unwrap_or_else(|poison| poison.into_inner());
        if slot.is_none() {
            *slot = Some(names);
        }
    }

    /// Answer `UUIDNameRequest` on every later serve, from `source`. Call it
    /// on the tokio runtime: it starts the region's lookup queue. A cache
    /// already installed is left as it was.
    pub fn enable_names(&self, source: Arc<dyn crate::NameSource>) {
        self.install_names(RegionNames::start(source));
    }

    /// Keep `world` when this listener has none yet. A second install leaves
    /// the installed map as it was — [`Self::install_names`] leaves its cache
    /// the same way — and ends the discarded map's worker: `WorldMap::start`
    /// spawns on every call, and a worker whose map was never stored would
    /// otherwise run for the life of the process holding state nothing reads.
    /// A clone of the installed map shares its worker, which the discard
    /// leaves running.
    pub fn install_world_map(&self, world: WorldMap) {
        let mut slot = self
            .inner
            .world_map
            .lock()
            .unwrap_or_else(|poison| poison.into_inner());
        if slot.is_none() {
            *slot = Some(world);
        } else if let Some(stored) = slot.as_ref() {
            world.displaced(stored);
        }
    }

    /// Answer `MapBlockRequest` and `MapNameRequest` on every later serve, from
    /// `source` and `names`. Call it on the tokio runtime: it starts the
    /// region's map-block worker, which is the one thread `MapBlocksProcess`
    /// runs on, and the name worker `MapSearchModule`'s handler waits on here.
    /// A world map already installed is left as it was; the map this call
    /// starts is then discarded, and its workers end with the discard, so a
    /// repeated call leaves no worker running.
    pub fn enable_world_map(
        &self,
        source: Arc<dyn crate::world_map::MapBlockSource>,
        names: Arc<dyn crate::world_map::MapNameSource>,
        scope: Uuid,
        region_name: String,
    ) {
        self.install_world_map(WorldMap::start(source, names, scope, region_name));
    }

    /// Seat server-initiated teleports on every later serve (Q482c): `hub` is
    /// the region's seat map, whose deliver function the frame's teleport sink
    /// points at, and `home` resolves `ServerTeleport::Home`'s `GridUserInfo`
    /// read (`EntityTransferModule.TeleportHome` 1722, 1742). The region
    /// installs both before logins are enabled, the way it installs the
    /// parcel sink; a hub installed later seats only the serves that start
    /// after it. An installed hub or source is left as it was.
    pub fn install_server_teleport(&self, hub: ServerTeleportHub, home: Arc<dyn HomeSource>) {
        let mut slot = self
            .inner
            .teleport_hub
            .lock()
            .unwrap_or_else(|poison| poison.into_inner());
        if slot.is_none() {
            *slot = Some(hub);
        }
        let mut home_slot = self
            .inner
            .home_source
            .lock()
            .unwrap_or_else(|poison| poison.into_inner());
        if home_slot.is_none() {
            *home_slot = Some(home);
        }
    }

    /// `Scene.CacheUserName` for a resident of this grid: the arrival's names.
    pub fn cache_arrival_name(&self, agent: Uuid, first: &str, last: &str) {
        let names = self
            .inner
            .names
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
            .clone();
        if let Some(names) = names {
            names.add_arrival(agent, first, last);
        }
    }

    fn take_waiting_chat(&self, agent: Uuid) -> Option<(RegionChat, String)> {
        self.inner
            .waiting_chat
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
            .remove(&agent)
    }
    pub fn with_udp_counters(self, udp: Arc<UdpCounters>) -> Self {
        self.inner.shared.socket.set_counters(udp);
        self
    }
    pub fn with_handshake(self, handshake: HandshakeConfig) -> Self {
        *self
            .inner
            .handshake
            .lock()
            .unwrap_or_else(|poison| poison.into_inner()) = handshake;
        self
    }
    pub fn with_timing(self, timing: CircuitTiming) -> Result<Self, CircuitError> {
        if !timing.valid() {
            return Err(CircuitError::InvalidTiming);
        }
        *self
            .inner
            .timing
            .lock()
            .unwrap_or_else(|poison| poison.into_inner()) = timing;
        Ok(self)
    }
    /// Set the listener's client and scene caps. Circuits opened before this
    /// call keep the previous scene bucket, so call it before serving.
    pub fn with_throttle(self, caps: CircuitThrottle) -> Self {
        *self
            .inner
            .scene_throttle
            .lock()
            .unwrap_or_else(|poison| poison.into_inner()) = SceneThrottle::configured(caps);
        self
    }
    /// `GetThrottlesPacked(1)` for the agent whose circuit is serving.
    pub fn pack_agent_throttles(&self, agent: Uuid) -> Option<[u8; 28]> {
        self.inner.throttles.share(agent)?.pack_array()
    }

    /// `SetThrottles` on that circuit. False when no tree is published.
    /// A short or non-numeric blob leaves the rates unchanged.
    pub fn set_agent_throttles(&self, agent: Uuid, data: &[u8], factor: f32) -> bool {
        let Some(share) = self.inner.throttles.share(agent) else {
            return false;
        };
        share.set_throttles(data, factor);
        true
    }

    /// The seven requested drips, Resend through Asset.
    pub fn agent_throttle_drips(&self, agent: Uuid) -> Option<[f32; 7]> {
        self.inner.throttles.share(agent)?.requested_drips()
    }

    /// Publish a stock tree for `agent` until the lease drops.
    /// A circuit serve of the same agent replaces it.
    pub fn open_agent_throttle(&self, agent: Uuid) -> ThrottleLease {
        let scene = Arc::clone(
            &self
                .inner
                .scene_throttle
                .lock()
                .unwrap_or_else(|poison| poison.into_inner()),
        );
        let share = ThrottleShare::open(Arc::clone(&scene), scene.client_max(), 1.0);
        self.inner.throttles.publish(agent, share)
    }

    pub fn local_addr(&self) -> Result<SocketAddr, CircuitError> {
        Ok(self.inner.shared.socket.local_addr()?)
    }

    /// Reserve `expect` when the login is accepted, before the group and
    /// avatar lookups. A pending `UseCircuitCode` for that code is kept past
    /// the 60 second cache until this login is served or `until`. `None`
    /// means the login has no connect deadline. Drop the reservation when
    /// the accepted login is discarded.
    pub fn reserve_login(&self, expect: CircuitExpect, until: Option<Instant>) -> LoginReservation {
        let id = self.inner.next_id.fetch_add(1, Ordering::Relaxed);
        let mut fan = self
            .inner
            .shared
            .fan
            .lock()
            .unwrap_or_else(|poison| poison.into_inner());
        fan.reserved.push(ReservedLogin { id, expect, until });
        LoginReservation {
            shared: Arc::clone(&self.inner.shared),
            id,
        }
    }

    /// Logins reserved at accept and not yet released by the serve.
    pub fn reserved_logins(&self) -> usize {
        self.inner
            .shared
            .fan
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
            .reserved
            .len()
    }

    fn ensure_reader(&self) {
        let mut reader = self
            .inner
            .reader
            .lock()
            .unwrap_or_else(|poison| poison.into_inner());
        if reader.is_some() {
            return;
        }
        let shared = Arc::clone(&self.inner.shared);
        *reader = Some(tokio::spawn(async move { read_loop(shared).await }));
    }

    fn open_session(&self, expect: CircuitExpect) -> SessionSock {
        self.ensure_reader();
        let id = self.inner.next_id.fetch_add(1, Ordering::Relaxed);
        let inbox = Arc::new(Inbox::new());
        let mut fan = self
            .inner
            .shared
            .fan
            .lock()
            .unwrap_or_else(|poison| poison.into_inner());
        fan.senders.insert(id, Arc::clone(&inbox));
        expire_pending(&mut fan, Instant::now());
        if let Some(pos) = fan.pending.iter().position(|queued| {
            queued
                .packets
                .front()
                .is_some_and(|bytes| datagram_matches(bytes, &expect))
        }) && let Some(login) = fan.pending.remove(pos)
        {
            fan.bound.insert(login.from, id);
            let source = login.from;
            for bytes in login.packets {
                inbox.push(Datagram {
                    from: source,
                    bytes,
                });
            }
        } else {
            fan.unbound.push_back(UnboundServe {
                id,
                expect,
                inbox: Arc::clone(&inbox),
            });
        }
        // The login is being served, so a later pending entry for this code
        // keeps the ordinary 60 second expiry.
        release_reservation(&mut fan, &expect);
        SessionSock {
            shared: Arc::clone(&self.inner.shared),
            id,
            inbox,
        }
    }
    /// Serve one authorized viewer until LogoutReply. Datagram errors are
    /// tolerated until inactivity. The outer deadline is only a test guard.
    #[cfg(test)]
    pub async fn serve_one(
        &self,
        expect: CircuitExpect,
        timeout: Duration,
    ) -> Result<(), CircuitError> {
        tokio::time::timeout(
            timeout,
            self.serve_one_with_arrival(expect, ArrivalConfig::default()),
        )
        .await
        .map_err(|_| CircuitError::Timeout)?
    }

    /// Serve an accepted login with its actual start position and the region's
    /// current handle and channel/version. Sends arrival once after the viewer
    /// completes movement; later scene traffic remains with its task.
    pub async fn serve_one_with_arrival(
        &self,
        expect: CircuitExpect,
        arrival: ArrivalConfig,
    ) -> Result<(), CircuitError> {
        self.serve_with_reporting(expect, arrival, None, None, None)
            .await
    }

    /// Serve one accepted generation and notify its dispatcher exactly once
    /// when validated movement makes it root. The dispatcher must complete or
    /// drop the token after bounded service work before arrival can be sent.
    /// Keep the receiver local to this generation; do not forward it to a
    /// detached task that could outlive circuit replacement or logout.
    pub async fn serve_one_with_arrival_reporting(
        &self,
        expect: CircuitExpect,
        arrival: ArrivalConfig,
        root_arrival: oneshot::Sender<RootArrival>,
    ) -> Result<(), CircuitError> {
        self.serve_with_reporting(expect, arrival, Some(root_arrival), None, None)
            .await
    }

    /// A ViaLogin circuit waits for the region's login-connect deadline until
    /// its first valid UseCircuitCode; thereafter ordinary inactivity applies.
    pub async fn serve_login(
        &self,
        expect: CircuitExpect,
        arrival: ArrivalConfig,
        root_arrival: oneshot::Sender<RootArrival>,
        connected: oneshot::Sender<()>,
        stop: oneshot::Receiver<CircuitStop>,
    ) -> Result<(), CircuitError> {
        self.serve_with_reporting(
            expect,
            arrival,
            Some(root_arrival),
            Some(connected),
            Some(stop),
        )
        .await
    }

    async fn serve_with_reporting(
        &self,
        expect: CircuitExpect,
        arrival: ArrivalConfig,
        root_arrival: Option<oneshot::Sender<RootArrival>>,
        connected: Option<oneshot::Sender<()>>,
        stop: Option<oneshot::Receiver<CircuitStop>>,
    ) -> Result<(), CircuitError> {
        let chat = self.take_waiting_chat(expect.agent_id);
        if !arrival.valid() {
            return Err(CircuitError::InvalidArrival);
        }
        let session = self.open_session(expect);
        let mut handshake = self
            .inner
            .handshake
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
            .clone();
        if handshake.region_id.is_nil() {
            handshake.region_id = expect.region_id;
        }
        let timing = *self
            .inner
            .timing
            .lock()
            .unwrap_or_else(|poison| poison.into_inner());
        let login_scene = self
            .inner
            .login_scene
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
            .clone();
        let scene = Arc::clone(
            &self
                .inner
                .scene_throttle
                .lock()
                .unwrap_or_else(|poison| poison.into_inner()),
        );
        let names = self
            .inner
            .names
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
            .as_ref()
            .map(RegionNames::circuit);
        let world_map = self
            .inner
            .world_map
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
            .clone();
        let teleport_hub = self
            .inner
            .teleport_hub
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
            .clone();
        let home = self
            .inner
            .home_source
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
            .clone();
        serve_socket_reporting(
            &session,
            expect,
            handshake,
            arrival,
            timing,
            self.inner.shared.socket.counters(),
            scene,
            ServeExtra {
                root_arrival,
                connected,
                // A login that arrived early is already queued on `session`.
                pending: None,
                stop,
                chat,
                login_scene,
                names,
                world_map,
                teleport_hub,
                home,
                throttles: Some(Arc::clone(&self.inner.throttles)),
                #[cfg(test)]
                seated: None,
            },
        )
        .await
    }
}

/// Signals that belong to one serve and are absent in the plain test helper.
struct ServeExtra<'a> {
    root_arrival: Option<oneshot::Sender<RootArrival>>,
    connected: Option<oneshot::Sender<()>>,
    pending: Option<&'a PendingUseCircuit>,
    stop: Option<oneshot::Receiver<CircuitStop>>,
    chat: Option<(RegionChat, String)>,
    login_scene: Option<LoginScene>,
    names: Option<(CircuitNames, mpsc::Receiver<(Uuid, UserName)>)>,
    world_map: Option<WorldMap>,
    /// The region's server-teleport hub and home read (Q482c). The serve seats
    /// the agent on the hub when the viewer opens, the way it takes the chat
    /// seat. Absent in tests and on a circuit the region has not armed.
    teleport_hub: Option<ServerTeleportHub>,
    home: Option<Arc<dyn HomeSource>>,
    throttles: Option<Arc<ThrottleBoard>>,
    /// A viewer already seated, so the first reliable send can be its chat.
    #[cfg(test)]
    seated: Option<SeatedViewer>,
}

#[cfg(test)]
struct SeatedViewer {
    peer: SocketAddr,
    seat: ChatSeat,
}

#[cfg(test)]
async fn serve_socket(
    sock: &impl DatagramIo,
    expect: CircuitExpect,
    handshake: HandshakeConfig,
    arrival: ArrivalConfig,
    timing: CircuitTiming,
) -> Result<(), CircuitError> {
    serve_socket_reporting(
        sock,
        expect,
        handshake,
        arrival,
        timing,
        None,
        SceneThrottle::stock(),
        ServeExtra {
            root_arrival: None,
            connected: None,
            pending: None,
            stop: None,
            chat: None,
            login_scene: None,
            names: None,
            world_map: None,
            teleport_hub: None,
            home: None,
            throttles: None,
            #[cfg(test)]
            seated: None,
        },
    )
    .await
}

fn take_stop(stop: &mut Option<oneshot::Receiver<CircuitStop>>) -> Option<CircuitStop> {
    let rx = stop.as_mut()?;
    match rx.try_recv() {
        Ok(kind) => {
            *stop = None;
            Some(kind)
        }
        Err(oneshot::error::TryRecvError::Empty) => None,
        Err(oneshot::error::TryRecvError::Closed) => {
            *stop = None;
            None
        }
    }
}

#[allow(clippy::too_many_arguments)]
async fn serve_socket_reporting(
    sock: &impl DatagramIo,
    expect: CircuitExpect,
    handshake: HandshakeConfig,
    arrival: ArrivalConfig,
    timing: CircuitTiming,
    udp: Option<Arc<UdpCounters>>,
    scene: Arc<SceneThrottle>,
    mut extra: ServeExtra<'_>,
) -> Result<(), CircuitError> {
    let mut state = State::with_scene(handshake, arrival, timing, scene)?;
    let _throttle_lease = extra.throttles.as_ref().map(|board| {
        board.publish_applying(
            expect.agent_id,
            state.throttle.clone(),
            state.return_slot.as_ref(),
        )
    });
    state.udp = udp;
    state.root_arrival = extra.root_arrival;
    state.connection_opened = extra.connected;
    state.login_scene = extra.login_scene;
    // The 386 bridges answer off this loop, as C#'s async packet registration
    // does; the channel carries finished answers back to the select loop.
    let mut group_rx = None;
    if state.login_scene.is_some() {
        let (tx, rx) = mpsc::channel(MAX_GROUP_UPDATES);
        state.group = Some(GroupUpdates {
            tx,
            inflight: Arc::new(AtomicUsize::new(0)),
        });
        group_rx = Some(rx);
    }
    let mut name_rx = match extra.names {
        Some((names, rx)) => {
            state.names = Some(names);
            Some(rx)
        }
        None => None,
    };
    state.map_blocks = extra
        .world_map
        .map(|world| CircuitWorldMap::new(world, expect.agent_id));
    let mut hop_rx = state.hop_rx.take();
    let entity_wake = state.feed.as_ref().map(|feed| Arc::clone(&feed.wake));
    state.pending_chat = extra.chat;
    state.pending_hub = extra.teleport_hub;
    state.home_source = extra.home;
    #[cfg(test)]
    if let Some(seated) = extra.seated {
        state.peer = Some(seated.peer);
        state.chat = Some(seated.seat);
    }
    // One byte past the cap so Linux `recvfrom` can report an oversize datagram
    // instead of silently truncating it to `MAX_DATAGRAM`.
    let mut buf = [0u8; MAX_DATAGRAM + 1];
    loop {
        match state.maintain(sock).await {
            Ok(()) => {}
            Err(CircuitError::Departed) => return Ok(()),
            Err(error) => return Err(error),
        }
        if let Some(kind) = take_stop(&mut extra.stop) {
            return state.finish_close(sock, &expect, kind).await;
        }
        // Only a serve that has not mapped a peer may consume a UseCircuitCode
        // saved while the previous circuit was still running.
        if state.peer.is_none() {
            let queued = extra.pending.and_then(|slot| {
                // INFALLIBLE: the pending slot is locked only to push or take one datagram.
                #[allow(clippy::unwrap_used)]
                slot.lock().unwrap().take()
            });
            if let Some((from, bytes)) = queued {
                if let Ok(packet) = packet::parse_packet(&bytes)
                    && state
                        .handle(sock, from, &expect, &packet, bytes.len())
                        .await?
                {
                    return Ok(());
                }
                continue;
            }
        }
        let wait = state.time_until_work();
        if wait.is_zero() {
            continue;
        }
        let return_wait = state.return_wait;
        let return_slot = state.return_slot.clone();
        // Reporting belongs to the scene transition, not the UDP transport.
        // Keep ACKs, pings, retries and inactivity alive while services finish.
        // A dropped stop sender is not a shutdown: the branch then stays pending.
        let received = tokio::select! {
            biased;
            stopped = std::future::poll_fn(|cx| match extra.stop.as_mut() {
                Some(rx) => std::pin::Pin::new(rx).poll(cx),
                None => std::task::Poll::Pending,
            }), if extra.stop.is_some() => {
                extra.stop = None;
                if let Ok(kind) = stopped {
                    return state.finish_close(sock, &expect, kind).await;
                }
                continue;
            }
            command = async {
                match hop_rx.as_mut() {
                    Some(rx) => rx.recv().await,
                    None => std::future::pending().await,
                }
            }, if hop_rx.is_some() => {
                match command {
                    Some(command) => {
                        state.apply_hop(sock, command).await?;
                        if state.leave {
                            return Ok(());
                        }
                    }
                    None => hop_rx = None,
                }
                continue;
            }
            bound = async {
                match state.chat.as_mut() {
                    Some(seat) => seat.rx.recv().await,
                    None => std::future::pending().await,
                }
            }, if state.chat.is_some() => {
                if let Some(bound) = bound
                    && let Some(peer) = state.peer
                {
                    match bound {
                        ViewerBound::Chat(message) => {
                            state.send_message(sock, peer, &message, true).await?;
                        }
                        ViewerBound::Alert(message) => {
                            // `SendAgentAlertMessage` queues on the task category.
                            state.enqueue_task(&message)?;
                        }
                    }
                } else {
                    state.chat = None;
                }
                continue;
            }
            server_command = async {
                match state.teleport_seat.as_mut() {
                    Some(seat) => seat.rx.recv().await,
                    None => std::future::pending().await,
                }
            }, if state.teleport_seat.is_some() => {
                if let Some(command) = server_command
                    && let Some(peer) = state.peer
                {
                    state
                        .server_teleport_command(sock, peer, &expect, command)
                        .await?;
                } else {
                    state.teleport_seat = None;
                }
                continue;
            }
            answer = async {
                match name_rx.as_mut() {
                    Some(rx) => rx.recv().await,
                    None => std::future::pending().await,
                }
            }, if name_rx.is_some() && state.peer.is_some() => {
                match answer {
                    Some((id, name)) => state.enqueue_name(id, &name)?,
                    None => name_rx = None,
                }
                continue;
            }
            group_answer = async {
                match group_rx.as_mut() {
                    Some(rx) => rx.recv().await,
                    None => std::future::pending().await,
                }
            }, if group_rx.is_some() => {
                match group_answer {
                    Some(data) => {
                        state.send_agent_data_update(&expect, data)?;
                    }
                    None => group_rx = None,
                }
                continue;
            }
            _ = async {
                match &mut state.arrival_completion {
                    Some(completion) => { let _ = completion.await; }
                    None => std::future::pending::<()>().await,
                }
            } => {
                state.arrival_completion = None;
                if let Some(peer) = state.peer {
                    state.send_arrival(sock, peer, &expect).await?;
                }
                continue;
            }
            pose = async {
                if return_wait {
                    match &return_slot {
                        Some(slot) => slot.wait_update(crate::return_hop::UPDATE_WAIT).await,
                        None => std::future::pending().await,
                    }
                } else {
                    std::future::pending().await
                }
            } => {
                state.return_wait = false;
                if let Some(pose) = pose {
                    state.finish_return(expect.agent_id, pose).await?;
                } else {
                    // The update did not arrive. A later movement can try again.
                    state.return_started = false;
                }
                continue;
            }
            _ = async {
                match &entity_wake {
                    Some(wake) => wake.notified().await,
                    None => std::future::pending().await,
                }
            }, if entity_wake.is_some() && state.peer.is_some() => {
                // An offer is waiting. `maintain` takes it on the next pass.
                continue;
            }
            received = tokio::time::timeout(wait, sock.recv_from(&mut buf)) => received,
        };
        let (mut len, mut from) = match received {
            Ok(Ok(received)) => received,
            Ok(Err(_)) => {
                // Includes Windows WSAECONNRESET; back off to avoid spinning
                // on a persistently failing socket until inactivity expires.
                tokio::time::sleep(Duration::from_millis(1)).await;
                continue;
            }
            Err(_) => continue,
        };
        // Pin8 replays the pending-login queue before the send loop runs again,
        // so AgentThrottle is applied before CompleteMovement's land pass drains.
        // One pass stops after a full inbox. The outer loop then runs
        // maintenance and can observe CircuitStop, instead of a busy endpoint
        // holding pings, resends, acks and the land and task drains.
        let mut drain_budget = INBOX_CAP;
        loop {
            if len > MAX_DATAGRAM {
                ferroan_diag::refuse(
                    UDP_DATAGRAM,
                    Kind::Hard,
                    MAX_DATAGRAM as u64,
                    len as u64,
                    "udp",
                );
                ferroan_diag::log_malformed("udp", &buf[..len], "datagram exceeds udp.datagram");
            } else if let Ok(packet) = packet::parse_packet(&buf[..len]) {
                if state.peer.is_some_and(|peer| peer != from) && packet.id == UseCircuitCode::ID {
                    if state.retarget_child(sock, from, &expect, &packet).await? {
                        break;
                    }
                    // Store before the ACK so a test that waits for the ACK can already
                    // see the datagram queued for the replacement serve.
                    if let Some(slot) = extra.pending {
                        // INFALLIBLE: the pending slot is locked only to push or take one datagram.
                        #[allow(clippy::unwrap_used)]
                        {
                            *slot.lock().unwrap() = Some((from, buf[..len].to_vec()));
                        }
                    }
                    State::immediate_ack(sock, from, packet.sequence).await;
                    break;
                }
                if state.handle(sock, from, &expect, &packet, len).await? {
                    return Ok(());
                }
            }
            drain_budget = drain_budget.saturating_sub(1);
            if drain_budget == 0 {
                break;
            }
            match sock.try_recv_from(&mut buf)? {
                Some(next) => {
                    len = next.0;
                    from = next.1;
                }
                None => break,
            }
        }
    }
}

impl Drop for State {
    fn drop(&mut self) {
        self.set_unacked_gauge(0);
    }
}

#[cfg(test)]
#[path = "circuit_root_tests.rs"]
mod root_tests;

#[cfg(test)]
#[path = "circuit_timing_tests.rs"]
mod timing_tests;

#[cfg(test)]
#[path = "circuit_tests.rs"]
mod regression_tests;

#[cfg(test)]
mod derez_collect_tests {
    use super::collect_derez;
    use std::collections::{HashMap, HashSet};
    use std::sync::Mutex;
    use uuid::Uuid;

    /// `refuse_hits` reads the `udp.derez-transactions` counter, which lives
    /// in `ferroan_diag`'s process-global state - one `OnceLock<Mutex<State>>`
    /// shared by every test in this binary - and `cargo test` runs a binary's
    /// tests on parallel threads. The fuzz test below drives `collect_derez`
    /// past the cap and so raises that counter while the cap test reads it
    /// around its own single refusal; a refusal from the fuzz landing between
    /// two of those reads reddens the cap test on any runner busy enough to
    /// interleave them (PR #675's CI leg went red exactly there). The two
    /// tests that touch the counter hold this lock for their whole bodies,
    /// the way the groups bound probes serialise on `BOUNDS_SERIAL`
    /// (`crates/ferroan-services/src/groups/tests.rs`), so no sibling can
    /// land a refusal between two reads. The crate's other tests never reach
    /// the guard: the only other test that feeds `DeRezObject` packets through
    /// the production caller keeps at most one transaction pending, under the
    /// cap of eight, so the guard never fires for it.
    static DEREZ_SERIAL: Mutex<()> = Mutex::new(());

    /// Takes [`DEREZ_SERIAL`], surviving a sibling's panic: a run that already
    /// has a failure reports that failure, not a poison error here.
    fn lock_derez_serial() -> std::sync::MutexGuard<'static, ()> {
        DEREZ_SERIAL
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
    }

    #[test]
    fn a_split_delete_waits_until_every_packet_and_ignores_a_repeat() {
        let transaction = Uuid::from_u128(7);
        let mut pending = HashMap::new();
        assert!(collect_derez(&mut pending, transaction, 3, 0, vec![1]).is_none());
        assert!(collect_derez(&mut pending, transaction, 3, 0, vec![9]).is_none());
        assert_eq!(pending[&transaction].ids, vec![1]);
        // The completing packet's count is the one that finishes the set.
        let ids = collect_derez(&mut pending, transaction, 2, 1, vec![2, 3]).unwrap();
        assert_eq!(ids, vec![1, 2, 3]);
        assert!(pending.is_empty());
        assert_eq!(
            collect_derez(&mut pending, transaction, 1, 0, vec![4]).unwrap(),
            vec![4]
        );
    }

    fn refuse_hits() -> u64 {
        let prefix =
            "ferroan_limit_hits_total{limit=\"udp.derez-transactions\",action=\"refuse\"} ";
        ferroan_diag::metrics()
            .lines()
            .find_map(|line| line.strip_prefix(prefix)?.parse().ok())
            .unwrap_or(0)
    }

    /// A ninth unfinished transaction is refused. An open one still finishes,
    /// a repeated packet number is not a new transaction, and a single packet
    /// never enters the map.
    #[test]
    fn a_new_derez_transaction_past_the_cap_is_refused() {
        // Serialised against the fuzz test below; see DEREZ_SERIAL.
        let _serial = lock_derez_serial();
        let before = refuse_hits();
        let mut pending = HashMap::new();
        for n in 0..super::MAX_DEREZ_TRANSACTIONS {
            let id = Uuid::from_u128(n as u128);
            assert!(collect_derez(&mut pending, id, 2, 0, vec![n as u32]).is_none());
        }
        assert_eq!(pending.len(), super::MAX_DEREZ_TRANSACTIONS);
        assert_eq!(refuse_hits(), before);
        let extra = Uuid::from_u128(100);
        assert!(collect_derez(&mut pending, extra, 2, 0, vec![9]).is_none());
        assert!(!pending.contains_key(&extra));
        assert_eq!(pending.len(), super::MAX_DEREZ_TRANSACTIONS);
        assert_eq!(refuse_hits(), before + 1);
        let open = Uuid::from_u128(0);
        assert!(collect_derez(&mut pending, open, 2, 0, vec![99]).is_none());
        assert_eq!(refuse_hits(), before + 1);
        assert_eq!(pending[&open].ids, vec![0]);
        let ids = collect_derez(&mut pending, open, 2, 1, vec![1]).unwrap();
        assert_eq!(ids, vec![0, 1]);
        assert_eq!(pending.len(), super::MAX_DEREZ_TRANSACTIONS - 1);
        assert!(collect_derez(&mut pending, extra, 2, 0, vec![9]).is_none());
        assert!(pending.contains_key(&extra));
        assert_eq!(refuse_hits(), before + 1);
        assert_eq!(
            collect_derez(&mut pending, Uuid::from_u128(200), 1, 0, vec![4]).unwrap(),
            vec![4]
        );
        assert!(!pending.contains_key(&Uuid::from_u128(200)));
        assert_eq!(pending.len(), super::MAX_DEREZ_TRANSACTIONS);
    }

    /// splitmix64, the generator the other fuzz rounds use: seeded once, so
    /// every run replays the same packet sequence and a finding names its
    /// iteration.
    struct FuzzRng(u64);

    impl FuzzRng {
        fn next(&mut self) -> u64 {
            self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
            let mut z = self.0;
            z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
            z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
            z ^ (z >> 31)
        }

        fn below(&mut self, n: usize) -> usize {
            (self.next() % n as u64) as usize
        }

        fn pick<'a, T>(&mut self, items: &'a [T]) -> &'a T {
            &items[self.below(items.len())]
        }
    }

    /// `HandlerDeRezObject` (`LLClientView.cs` 9218–9276 at Pin10) as a model:
    /// a count above 1 collects by transaction, ignores a repeated packet
    /// number, and answers only when the count has all arrived; a count of 0
    /// or 1 answers at once. The one deliberate difference is Ferroan's
    /// documented bound: a new transaction past `MAX_DEREZ_TRANSACTIONS` is
    /// refused and not stored (`udp.derez-transactions`), while the pin keeps
    /// every unfinished transaction for the life of the circuit.
    struct PinModel {
        entries: HashMap<Uuid, (HashSet<u8>, Vec<u32>)>,
    }

    impl PinModel {
        fn step(
            &mut self,
            transaction: Uuid,
            count: u8,
            number: u8,
            ids: Vec<u32>,
        ) -> Option<Vec<u32>> {
            if count <= 1 {
                return Some(ids);
            }
            if !self.entries.contains_key(&transaction)
                && self.entries.len() >= super::MAX_DEREZ_TRANSACTIONS
            {
                return None;
            }
            let entry = self.entries.entry(transaction).or_default();
            if !entry.0.insert(number) {
                return None;
            }
            entry.1.extend_from_slice(&ids);
            if entry.0.len() >= usize::from(count) {
                self.entries.remove(&transaction).map(|(_, done)| done)
            } else {
                None
            }
        }
    }

    /// Seeded fuzz (Q579): adversarial `DeRezObject` sequences through the
    /// collector. Every packet draws a transaction from a twelve-id pool (so
    /// transactions collide, complete and reopen), a `PacketCount` of 0..=255
    /// and a `PacketNumber` of 0..=255 as the packet's own bytes carry, and a
    /// list of at most 1024 ids — over what a 4096-byte datagram can hold
    /// ((4096 − the 6-byte header, the 2-byte message number, the 32-byte
    /// `AgentData` and the 51-byte `AgentBlock`) / 4 = 1001 `ObjectDataBlock`s,
    /// rounded up), because the collector never sees the datagram bound itself
    /// and the bound it lives under is compositional. The pin model receives
    /// the same sequence and must agree at every step — the completion
    /// answer, and, entry by entry, what the collector stores: which
    /// transactions are held, their distinct packet numbers, and their
    /// accumulated ids in arrival order; after every step the collector's
    /// own bounds are asserted: at most
    /// `MAX_DEREZ_TRANSACTIONS` entries, and at most
    /// `MAX_DEREZ_TRANSACTIONS × 256 × 1024` ids held across them.
    #[test]
    fn the_collector_matches_the_pin_and_stays_bounded_on_fuzzed_sequences() {
        // Serialised against the cap test above; see DEREZ_SERIAL.
        let _serial = lock_derez_serial();
        let mut rng = FuzzRng(0x0579_0000_0000_0003);
        let transactions: Vec<Uuid> = (0..12u128).map(|n| Uuid::from_u128(n + 1)).collect();
        let mut pending = HashMap::new();
        let mut model = PinModel {
            entries: HashMap::new(),
        };
        let held_ceiling = super::MAX_DEREZ_TRANSACTIONS * 256 * 1024;
        for iteration in 0..10_000usize {
            let transaction = *rng.pick(&transactions);
            let count = rng.below(256) as u8;
            let number = rng.below(256) as u8;
            let id_count = rng.below(1025);
            let ids: Vec<u32> = (0..id_count).map(|_| rng.next() as u32).collect();
            let got = collect_derez(&mut pending, transaction, count, number, ids.clone());
            let want = model.step(transaction, count, number, ids);
            assert_eq!(got, want, "iteration {iteration}");
            // The stored state agrees with the model entry by entry, as the
            // doc above promises: the answer alone would not catch a stored
            // divergence — a repeated packet's ids appended, a refused
            // transaction kept, a completion that left the entry behind —
            // that no later answer would reveal.
            assert_eq!(
                pending.len(),
                model.entries.len(),
                "iteration {iteration}: held transaction count"
            );
            for (id, held) in &pending {
                let expected = model.entries.get(id).unwrap_or_else(|| {
                    panic!("iteration {iteration}: the collector holds {id}, the model dropped it")
                });
                assert_eq!(
                    &held.seen, &expected.0,
                    "iteration {iteration}: {id} packet numbers"
                );
                assert_eq!(
                    &held.ids, &expected.1,
                    "iteration {iteration}: {id} accumulated ids"
                );
            }
            for id in model.entries.keys() {
                assert!(
                    pending.contains_key(id),
                    "iteration {iteration}: the model holds {id}, the collector dropped it"
                );
            }
            assert!(
                pending.len() <= super::MAX_DEREZ_TRANSACTIONS,
                "iteration {iteration}: {} transactions held",
                pending.len()
            );
            let held: usize = pending.values().map(|entry| entry.ids.len()).sum();
            assert!(
                held <= held_ceiling,
                "iteration {iteration}: {held} ids held across the transactions"
            );
        }
    }
}

/// A viewer seated before `UseCircuitCode`, so object chat is this circuit's
/// first reliable datagram. The seat is created immediately. [`SeatedSend::datagrams`]
/// moves that seat into the serve loop, which sends `ViewerBound::Chat` with
/// [`State::send_message`].
#[cfg(test)]
pub(crate) struct SeatedSend {
    io: Arc<ChatIo>,
    peer: SocketAddr,
    seat: Option<ChatSeat>,
    viewer: Uuid,
}

#[cfg(test)]
struct ChatIo {
    peer: SocketAddr,
    sent: Mutex<Vec<Vec<u8>>>,
}

#[cfg(test)]
impl DatagramIo for ChatIo {
    async fn recv_from(&self, _buf: &mut [u8]) -> io::Result<(usize, SocketAddr)> {
        std::future::pending().await
    }

    async fn send_to(&self, buf: &[u8], to: SocketAddr) -> io::Result<usize> {
        if to != self.peer {
            return Err(io::Error::from(io::ErrorKind::AddrNotAvailable));
        }
        self.sent
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
            .push(buf.to_vec());
        Ok(buf.len())
    }
}

#[cfg(test)]
impl SeatedSend {
    pub(crate) fn prepare(hub: &RegionChat, viewer: Uuid, name: &str) -> Self {
        let peer = "127.0.0.1:9000".parse().unwrap_or_else(|_| {
            panic!("the object-say viewer address is a fixed loopback endpoint");
        });
        Self {
            io: Arc::new(ChatIo {
                peer,
                sent: Mutex::new(Vec::new()),
            }),
            peer,
            seat: Some(hub.seat(viewer, name.to_owned())),
            viewer,
        }
    }

    /// Run the serve until it has sent a `ChatFromSimulator` for every message
    /// already queued on the seat, and return every `ChatFromSimulator`
    /// datagram it sent, in send order. The queue length is read before the
    /// seat moves into the serve, so the count is the whole delivery. A short
    /// settle after that count still collects anything the serve adds.
    pub(crate) async fn datagrams(mut self) -> Vec<Vec<u8>> {
        let Some(seat) = self.seat.take() else {
            panic!("the seated viewer was already taken");
        };
        let queued = seat.rx.len();
        let io = Arc::clone(&self.io);
        let peer = self.peer;
        let viewer = self.viewer;
        let task = tokio::spawn(async move {
            let _ = serve_socket_reporting(
                io.as_ref(),
                CircuitExpect {
                    agent_id: viewer,
                    session_id: Uuid::nil(),
                    circuit_code: 1,
                    region_id: Uuid::nil(),
                },
                HandshakeConfig::for_region(Uuid::nil()),
                ArrivalConfig::default(),
                CircuitTiming::default(),
                None,
                SceneThrottle::stock(),
                ServeExtra {
                    root_arrival: None,
                    connected: None,
                    pending: None,
                    stop: None,
                    chat: None,
                    login_scene: None,
                    names: None,
                    world_map: None,
                    teleport_hub: None,
                    home: None,
                    throttles: None,
                    seated: Some(SeatedViewer { peer, seat }),
                },
            )
            .await;
        });
        let start = Instant::now();
        while self.io.chat_bytes().len() < queued {
            if start.elapsed() > Duration::from_secs(2) {
                task.abort();
                panic!("the circuit did not send ChatFromSimulator for every queued message");
            }
            tokio::task::yield_now().await;
        }
        for _ in 0..64 {
            tokio::task::yield_now().await;
        }
        task.abort();
        self.io.chat_bytes()
    }
}

#[cfg(test)]
impl ChatIo {
    fn chat_bytes(&self) -> Vec<Vec<u8>> {
        self.sent
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
            .iter()
            .filter(|bytes| {
                ferroan_protocol::parse_packet(bytes)
                    .is_ok_and(|packet| packet.id == ferroan_protocol::msgs::ChatFromSimulator::ID)
            })
            .cloned()
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;
    use std::net::SocketAddr;
    use std::sync::{Arc, Mutex};
    use std::time::{Duration, Instant};

    use ferroan_protocol::msgs::{
        ChatFromSimulator, ChatFromViewer, CompletePingCheck, LogoutReply, LogoutRequest,
        PacketAck, RegionHandshake, StartPingCheck, UseCircuitCode,
    };
    use ferroan_protocol::{Msg, PacketFlags, build_packet, field_str, parse_packet, str_field};
    use tokio::net::UdpSocket;
    use uuid::Uuid;

    use super::{
        CircuitExpect, CircuitServer, LOGIN_DRAW_DISTANCE, LOGIN_ROTATION, LoginPose, SceneCall,
        SceneMove, SceneReply,
    };

    fn expect_agent() -> CircuitExpect {
        CircuitExpect {
            agent_id: Uuid::from_u128(1),
            session_id: Uuid::from_u128(2),
            circuit_code: 42,
            region_id: Uuid::from_u128(9),
        }
    }

    fn use_circuit(agent: u128, session: u128, code: u32) -> UseCircuitCode {
        let mut message = UseCircuitCode::default();
        message.circuit_code.code = code;
        message.circuit_code.id = Uuid::from_u128(agent);
        message.circuit_code.session_id = Uuid::from_u128(session);
        message
    }

    async fn send<M: Msg>(sock: &UdpSocket, to: SocketAddr, seq: u32, message: &M, reliable: bool) {
        let mut bytes = Vec::new();
        build_packet(message, seq, reliable, false, &[], &mut bytes);
        sock.send_to(&bytes, to).await.unwrap();
    }

    async fn recv(
        sock: &UdpSocket,
        buf: &mut [u8],
        budget: Duration,
    ) -> Option<ferroan_protocol::IncomingPacket> {
        let Ok(Ok((len, _))) = tokio::time::timeout(budget, sock.recv_from(buf)).await else {
            return None;
        };
        parse_packet(&buf[..len]).ok()
    }

    #[tokio::test]
    async fn the_bot_completes_the_handshake_and_logs_out() {
        let server = CircuitServer::bind().await.unwrap();
        let addr = server.local_addr().unwrap();
        let expect = expect_agent();
        let running =
            tokio::spawn(async move { server.serve_one(expect, Duration::from_secs(20)).await });
        let http = ferroan_bot::login::http_client().unwrap();
        let mut session = ferroan_bot::Session::connect(
            addr,
            ferroan_bot::Agent {
                agent_id: expect.agent_id,
                session_id: expect.session_id,
                circuit_code: expect.circuit_code,
            },
        )
        .await
        .unwrap();
        session
            .run_until_ready(&http, "", Duration::from_secs(8))
            .await
            .unwrap();
        assert_eq!(session.region_id(), Some(expect.region_id));
        session.logout(Duration::from_secs(8)).await.unwrap();
        running.await.unwrap().unwrap();
    }

    #[tokio::test]
    async fn two_viewers_complete_the_handshake_together() {
        let server = CircuitServer::bind().await.unwrap();
        let addr = server.local_addr().unwrap();
        let first = expect_agent();
        let second = CircuitExpect {
            agent_id: Uuid::from_u128(3),
            session_id: Uuid::from_u128(4),
            circuit_code: 43,
            region_id: first.region_id,
        };
        let left_server = server.clone();
        let right_server = server.clone();
        let left_task =
            tokio::spawn(
                async move { left_server.serve_one(first, Duration::from_secs(20)).await },
            );
        let right_task = tokio::spawn(async move {
            right_server
                .serve_one(second, Duration::from_secs(20))
                .await
        });
        let http = ferroan_bot::login::http_client().unwrap();
        let mut left = ferroan_bot::Session::connect(
            addr,
            ferroan_bot::Agent {
                agent_id: first.agent_id,
                session_id: first.session_id,
                circuit_code: first.circuit_code,
            },
        )
        .await
        .unwrap();
        let mut right = ferroan_bot::Session::connect(
            addr,
            ferroan_bot::Agent {
                agent_id: second.agent_id,
                session_id: second.session_id,
                circuit_code: second.circuit_code,
            },
        )
        .await
        .unwrap();
        let (left_ready, right_ready) = tokio::join!(
            left.run_until_ready(&http, "", Duration::from_secs(8)),
            right.run_until_ready(&http, "", Duration::from_secs(8)),
        );
        left_ready.unwrap();
        right_ready.unwrap();
        assert_eq!(left.region_id(), Some(first.region_id));
        assert_eq!(right.region_id(), Some(second.region_id));
        let (left_out, right_out) = tokio::join!(
            left.logout(Duration::from_secs(8)),
            right.logout(Duration::from_secs(8)),
        );
        left_out.unwrap();
        right_out.unwrap();
        left_task.await.unwrap().unwrap();
        right_task.await.unwrap().unwrap();
    }

    #[tokio::test]
    async fn a_refused_agent_gets_no_handshake_and_a_ping_is_answered() {
        let server = CircuitServer::bind().await.unwrap();
        let addr = server.local_addr().unwrap();
        let expect = expect_agent();
        let running =
            tokio::spawn(async move { server.serve_one(expect, Duration::from_secs(4)).await });

        let stranger = UdpSocket::bind("127.0.0.1:0").await.unwrap();
        send(&stranger, addr, 1, &use_circuit(99, 2, 42), true).await;
        let mut buf = [0u8; 4096];
        let start = Instant::now();
        while start.elapsed() < Duration::from_millis(350) {
            if let Some(packet) = recv(&stranger, &mut buf, Duration::from_millis(50)).await {
                assert_ne!(
                    packet.id,
                    RegionHandshake::ID,
                    "refused agent was handed a region"
                );
            }
        }

        let viewer = UdpSocket::bind("127.0.0.1:0").await.unwrap();
        send(&viewer, addr, 1, &use_circuit(1, 2, 42), true).await;
        let mut handshake = None;
        let start = Instant::now();
        while handshake.is_none() && start.elapsed() < Duration::from_secs(2) {
            let Some(packet) = recv(&viewer, &mut buf, Duration::from_millis(200)).await else {
                continue;
            };
            if packet.id == RegionHandshake::ID {
                handshake = Some(packet);
            }
        }
        let handshake = handshake.expect("RegionHandshake");
        assert!(handshake.reliable());
        let decoded = handshake.decode::<RegionHandshake>().unwrap();
        assert_eq!(decoded.region_info2.region_id, Uuid::from_u128(9));
        assert_eq!(decoded.region_info3.cpu_class_id, 9);
        assert_eq!(decoded.region_info3.cpu_ratio, 1);

        let mut ping = StartPingCheck::default();
        ping.ping_id.ping_id = 11;
        ping.ping_id.oldest_unacked = 1;
        send(&viewer, addr, 2, &ping, false).await;
        let mut pong = None;
        let start = Instant::now();
        while pong.is_none() && start.elapsed() < Duration::from_secs(2) {
            let Some(packet) = recv(&viewer, &mut buf, Duration::from_millis(200)).await else {
                continue;
            };
            if packet.id == CompletePingCheck::ID {
                pong = Some(packet);
            }
        }
        let pong = pong
            .expect("CompletePingCheck")
            .decode::<CompletePingCheck>()
            .unwrap();
        assert_eq!(pong.ping_id.ping_id, 11);

        let mut request = LogoutRequest::default();
        request.agent_data.agent_id = Uuid::from_u128(1);
        request.agent_data.session_id = Uuid::from_u128(2);
        send(&viewer, addr, 3, &request, true).await;
        let mut reply = None;
        let start = Instant::now();
        while reply.is_none() && start.elapsed() < Duration::from_secs(2) {
            let Some(packet) = recv(&viewer, &mut buf, Duration::from_millis(200)).await else {
                continue;
            };
            if packet.id == LogoutReply::ID {
                reply = Some(packet);
            }
        }
        let reply = reply.expect("LogoutReply").decode::<LogoutReply>().unwrap();
        assert_eq!(reply.agent_data.agent_id, Uuid::from_u128(1));
        assert_eq!(reply.agent_data.session_id, Uuid::from_u128(2));
        assert_eq!(reply.inventory_data.len(), 1);
        assert_eq!(reply.inventory_data[0].item_id, Uuid::nil());
        running.await.unwrap().unwrap();
    }

    #[tokio::test]
    async fn a_channel_zero_say_is_reliable_and_heard_by_both_viewers() {
        let server = CircuitServer::bind().await.unwrap();
        server.enable_chat();
        let poses = Arc::new(Mutex::new(HashMap::<Uuid, [f32; 3]>::new()));
        let store = Arc::clone(&poses);
        server.set_login_scene(Arc::new(move |agent, call| {
            let mut poses = store.lock().unwrap_or_else(|poison| poison.into_inner());
            let result: crate::circuit::SceneResult = match call {
                SceneCall::Pose(pose, _) => {
                    poses.insert(agent, pose.position);
                    Ok(SceneReply::Pose(pose))
                }
                SceneCall::Complete(crate::return_hop::ReturnPose { position, .. }) => {
                    poses.insert(agent, position);
                    Ok(SceneReply::Pose(LoginPose {
                        position,
                        rotation: LOGIN_ROTATION,
                        velocity: [0.0, 0.0, 0.0],
                        control_flags: 0,
                        draw_distance: LOGIN_DRAW_DISTANCE,
                    }))
                }
                SceneCall::Teleport(request) => {
                    poses.insert(agent, request.position);
                    Ok(SceneReply::Moved(SceneMove {
                        position: request.position,
                        look_at: request.look_at,
                        flags: request.flags,
                    }))
                }
                SceneCall::AgentUpdate(_)
                | SceneCall::InventoryOffer(_)
                | SceneCall::AlwaysRun(_)
                | SceneCall::AgentAnimation(_)
                | SceneCall::SetAppearance(_)
                | SceneCall::HandshakeReply(_)
                | SceneCall::InitialLand
                | SceneCall::ParcelRequest(_)
                | SceneCall::PropertiesFamily { .. }
                | SceneCall::ObjectSelect(_)
                | SceneCall::DeRezDelete { .. }
                | SceneCall::DeRezTake { .. }
                | SceneCall::Objects(_)
                | SceneCall::ObjectAdd(_)
                | SceneCall::RezObject(_)
                | SceneCall::ObjectName(_)
                | SceneCall::ObjectDescription(_)
                | SceneCall::ObjectSaleInfo(_)
                | SceneCall::ObjectBuy { .. }
                | SceneCall::ParcelPropertiesUpdate { .. }
                | SceneCall::ParcelSetOtherCleanTime { .. }
                | SceneCall::ParcelDwellRequest { .. }
                | SceneCall::ParcelDivide { .. }
                | SceneCall::ParcelInfoRequest(_)
                | SceneCall::ParcelReturnObjects { .. }
                | SceneCall::ParcelAccessRequest { .. }
                | SceneCall::ParcelAccessUpdate { .. }
                | SceneCall::ModifyTerrain(_)
                | SceneCall::ParcelSelectObjects { .. }
                | SceneCall::ObjectDeselect(_)
                | SceneCall::MultipleObjectUpdate(_)
                | SceneCall::PrimAppearance(_)
                | SceneCall::PrimFlags(_)
                | SceneCall::PrimPermissions(_)
                | SceneCall::ObjectLink { .. }
                | SceneCall::ObjectDelink(_)
                | SceneCall::EconomyDataRequest
                | SceneCall::MoneyBalance { .. }
                | SceneCall::RequestPayPrice { .. }
                | SceneCall::SitRequest { .. }
                | SceneCall::AgentSit
                | SceneCall::ObjectDuplicate { .. }
                | SceneCall::ParcelBuy(_)
                | SceneCall::SetRegionInfo(_)
                | SceneCall::SetTerrainTextures(_)
                | SceneCall::SetTerrainHeights(_)
                | SceneCall::SetRegionTerrain(_)
                | SceneCall::RefreshMapVisibility
                | SceneCall::ChangeEstateCovenant(_)
                | SceneCall::EstateCovenantRequest
                | SceneCall::RequestRegionInfo
                | SceneCall::SetRegionDebug(_)
                | SceneCall::CommitEstateTerrainTexture
                | SceneCall::EstateAccessDelta(_)
                | SceneCall::BakeTerrain
                | SceneCall::SoundTrigger { .. }
                | SceneCall::EstateInfoRequest { .. } => Ok(SceneReply::Applied),
                SceneCall::AgentDataUpdateRequest => Ok(SceneReply::Missing),
                SceneCall::Departure => Ok(SceneReply::Departure(crate::circuit::SceneDeparture {
                    flying: false,
                    pose: crate::source_hop::HopPose::default(),
                })),
                SceneCall::Arrive(pose, _) => {
                    let position = *poses.entry(agent).or_insert(pose.position);
                    Ok(SceneReply::Pose(LoginPose { position, ..pose }))
                }
                SceneCall::Read => match poses.get(&agent).copied() {
                    Some(position) => Ok(SceneReply::Pose(LoginPose {
                        position,
                        rotation: LOGIN_ROTATION,
                        velocity: [0.0, 0.0, 0.0],
                        control_flags: 0,
                        draw_distance: LOGIN_DRAW_DISTANCE,
                    })),
                    None => Ok(SceneReply::Missing),
                },
                SceneCall::Places(ids) => {
                    let places = ids
                        .into_iter()
                        .filter_map(|id| poses.get(&id).copied().map(|position| (id, position)))
                        .collect();
                    Ok(SceneReply::Places(places))
                }
            };
            result.into()
        }));
        let addr = server.local_addr().unwrap();
        let speaker = expect_agent();
        let listener = CircuitExpect {
            agent_id: Uuid::from_u128(3),
            session_id: Uuid::from_u128(4),
            circuit_code: 43,
            region_id: speaker.region_id,
        };
        server.attach_chat(
            speaker.agent_id,
            "Test User".to_string(),
            [128.0, 128.0, 23.0],
            Uuid::nil(),
        );
        server.attach_chat(
            listener.agent_id,
            "Chat Bot".to_string(),
            [130.0, 128.0, 23.0],
            Uuid::nil(),
        );
        let speaker_server = server.clone();
        let listener_server = server.clone();
        let speaker_task = tokio::spawn(async move {
            speaker_server
                .serve_one(speaker, Duration::from_secs(20))
                .await
        });
        let listener_task = tokio::spawn(async move {
            listener_server
                .serve_one(listener, Duration::from_secs(20))
                .await
        });
        let left = UdpSocket::bind("127.0.0.1:0").await.unwrap();
        let right = UdpSocket::bind("127.0.0.1:0").await.unwrap();
        send(&left, addr, 1, &use_circuit(1, 2, 42), true).await;
        let mut buf = [0u8; 4096];
        assert!(wait_for(&left, &mut buf, RegionHandshake::ID).await);
        let mut said = ChatFromViewer::default();
        said.agent_data.agent_id = speaker.agent_id;
        said.agent_data.session_id = speaker.session_id;
        said.chat_data.message = str_field("before connect");
        said.chat_data.type_ = 1;
        said.chat_data.channel = 0;
        send(&left, addr, 2, &said, true).await;
        // The echo establishes that publication finished while the second
        // login had a pose but had not sent UseCircuitCode.
        let echo = wait_for_chat(&left, addr, &mut buf).await;
        assert_eq!(
            echo.decode::<ChatFromSimulator>()
                .unwrap()
                .chat_data
                .message,
            b"before connect\0"
        );
        send(&right, addr, 1, &use_circuit(3, 4, 43), true).await;
        assert!(wait_for(&right, &mut buf, RegionHandshake::ID).await);
        for (seq, channel, text, expected_type) in
            [(3, 0, "ferroan harness chat", 1), (4, i32::MAX, "debug", 6)]
        {
            said.chat_data.channel = channel;
            said.chat_data.message = str_field(text);
            send(&left, addr, seq, &said, true).await;
            for viewer in [&left, &right] {
                let packet = wait_for_chat(viewer, addr, &mut buf).await;
                assert!(packet.reliable());
                assert_eq!(packet.flags & PacketFlags::ZEROCODED, 0);
                let decoded = packet.decode::<ChatFromSimulator>().unwrap();
                assert_eq!(field_str(&decoded.chat_data.from_name), "Test User");
                assert_eq!(decoded.chat_data.source_id, speaker.agent_id);
                assert_eq!(decoded.chat_data.owner_id, speaker.agent_id);
                assert_eq!(decoded.chat_data.source_type, 1);
                assert_eq!(decoded.chat_data.chat_type, expected_type);
                assert_eq!(decoded.chat_data.audible, 1);
                assert_eq!(decoded.chat_data.message, str_field(text));
                assert_eq!(decoded.chat_data.position.to_array(), [128.0, 128.0, 23.0]);
            }
        }
        let mut request = LogoutRequest::default();
        request.agent_data.agent_id = speaker.agent_id;
        request.agent_data.session_id = speaker.session_id;
        send(&left, addr, 5, &request, true).await;
        request.agent_data.agent_id = listener.agent_id;
        request.agent_data.session_id = listener.session_id;
        send(&right, addr, 2, &request, true).await;
        assert!(wait_for(&left, &mut buf, LogoutReply::ID).await);
        assert!(wait_for(&right, &mut buf, LogoutReply::ID).await);
        speaker_task.await.unwrap().unwrap();
        listener_task.await.unwrap().unwrap();
    }

    fn name_request_packet(id: Uuid) -> ferroan_protocol::IncomingPacket {
        use ferroan_protocol::msgs::{UUIDNameRequest, uuid_name_request};
        let mut request = UUIDNameRequest::default();
        request
            .uuid_name_block
            .push(uuid_name_request::UUIDNameBlock { id });
        let mut bytes = Vec::new();
        build_packet(&request, 1, true, false, &[], &mut bytes);
        parse_packet(&bytes).unwrap()
    }

    fn named_state(id: Uuid) -> super::State {
        let region =
            crate::names::RegionNames::start(Arc::new(crate::names::tests::Fake::default()));
        region.cache_found(id, crate::names::UserName::new("Chat", "Bot"));
        let mut state = super::State::new(
            crate::HandshakeConfig::for_region(Uuid::nil()),
            crate::ArrivalConfig::default(),
        );
        state.names = Some(region.circuit().0);
        state
    }

    /// A cached name is answered on the task outbox, until it holds
    /// `MAX_NAME_REPLIES` packets.
    #[tokio::test]
    async fn a_name_reply_waits_on_the_task_outbox_up_to_its_bound() {
        let id = Uuid::from_u128(0x79);
        let mut state = named_state(id);
        state.request_names(&name_request_packet(id)).unwrap();
        assert_eq!(state.pending_task.len(), 1);
        while state.pending_task.len() < super::MAX_NAME_REPLIES {
            let payload = state.pending_task[0].clone();
            state.pending_task.push_back(payload);
        }
        state.request_names(&name_request_packet(id)).unwrap();
        assert_eq!(state.pending_task.len(), super::MAX_NAME_REPLIES);
    }

    /// `HandleUUIDNameRequest` ignores a presence in transit.
    #[tokio::test]
    async fn a_name_request_in_transit_is_ignored() {
        let id = Uuid::from_u128(0x7a);
        let mut state = named_state(id);
        state.in_transit = true;
        state.request_names(&name_request_packet(id)).unwrap();
        assert!(state.pending_task.is_empty());
    }

    /// `UUIDNameRequest` with a known and an unknown id: one reliable,
    /// plain `UUIDNameReply` for the known one, none for the other.
    #[tokio::test]
    async fn a_name_request_answers_the_known_id_only() {
        use ferroan_protocol::msgs::{UUIDNameReply, UUIDNameRequest, uuid_name_request};
        let server = CircuitServer::bind().await.unwrap();
        let known = Uuid::from_u128(0x77);
        let unknown = Uuid::from_u128(0x78);
        server.enable_names(Arc::new(crate::names::tests::Fake::with_account(
            known, "Chat", "Bot",
        )));
        let addr = server.local_addr().unwrap();
        let agent = expect_agent();
        let serving = server.clone();
        let task =
            tokio::spawn(async move { serving.serve_one(agent, Duration::from_secs(20)).await });
        let sock = UdpSocket::bind("127.0.0.1:0").await.unwrap();
        send(&sock, addr, 1, &use_circuit(1, 2, 42), true).await;
        let mut buf = [0u8; 4096];
        assert!(wait_for(&sock, &mut buf, RegionHandshake::ID).await);
        let mut request = UUIDNameRequest::default();
        for id in [unknown, known] {
            request
                .uuid_name_block
                .push(uuid_name_request::UUIDNameBlock { id });
        }
        send(&sock, addr, 2, &request, true).await;
        let mut replies = Vec::new();
        let start = Instant::now();
        while start.elapsed() < Duration::from_secs(1) {
            if let Some(packet) = recv(&sock, &mut buf, Duration::from_millis(100)).await
                && packet.id == UUIDNameReply::ID
            {
                assert!(packet.reliable());
                assert_eq!(packet.flags & PacketFlags::ZEROCODED, 0);
                replies.push(packet.decode::<UUIDNameReply>().unwrap());
            }
        }
        assert_eq!(replies.len(), 1, "{replies:?}");
        let block = &replies[0].uuid_name_block;
        assert_eq!(block.len(), 1);
        assert_eq!(block[0].id, known);
        assert_eq!(block[0].first_name, b"Chat\0");
        assert_eq!(block[0].last_name, b"Bot\0");
        let mut logout = LogoutRequest::default();
        logout.agent_data.agent_id = agent.agent_id;
        logout.agent_data.session_id = agent.session_id;
        send(&sock, addr, 3, &logout, true).await;
        assert!(wait_for(&sock, &mut buf, LogoutReply::ID).await);
        task.await.unwrap().unwrap();
    }

    /// `AgentDataUpdateRequest` (386) answers with one reliable, zero-coded
    /// `AgentDataUpdate` (387) carrying the scene's active group, when the
    /// scene has the groups module registered.
    #[tokio::test]
    async fn an_agent_data_update_request_is_answered_from_the_scene() {
        use ferroan_protocol::msgs::{AgentDataUpdate, AgentDataUpdateRequest};
        let server = CircuitServer::bind().await.unwrap();
        server.set_login_scene(Arc::new(|_agent, call| {
            let result: crate::circuit::SceneResult = match call {
                SceneCall::AgentDataUpdateRequest => {
                    Ok(SceneReply::AgentDataUpdate(super::SceneAgentData {
                        first_name: "Chat".to_string(),
                        last_name: "Bot".to_string(),
                        group_title: "Member".to_string(),
                        group_name: "East".to_string(),
                        active_group_id: Uuid::from_u128(0x0a),
                        group_powers: 33554440,
                    }))
                }
                _ => Ok(SceneReply::Missing),
            };
            result.into()
        }));
        let addr = server.local_addr().unwrap();
        let agent = expect_agent();
        let serving = server.clone();
        let task =
            tokio::spawn(async move { serving.serve_one(agent, Duration::from_secs(20)).await });
        let sock = UdpSocket::bind("127.0.0.1:0").await.unwrap();
        send(&sock, addr, 1, &use_circuit(1, 2, 42), true).await;
        let mut buf = [0u8; 4096];
        assert!(wait_for(&sock, &mut buf, RegionHandshake::ID).await);
        let mut request = AgentDataUpdateRequest::default();
        request.agent_data.agent_id = agent.agent_id;
        request.agent_data.session_id = agent.session_id;
        send(&sock, addr, 2, &request, true).await;
        let mut replies = Vec::new();
        let start = Instant::now();
        while start.elapsed() < Duration::from_secs(1) {
            if let Some(packet) = recv(&sock, &mut buf, Duration::from_millis(100)).await
                && packet.id == AgentDataUpdate::ID
            {
                assert!(packet.reliable());
                assert_ne!(packet.flags & PacketFlags::ZEROCODED, 0);
                replies.push(packet.decode::<AgentDataUpdate>().unwrap());
            }
        }
        assert_eq!(replies.len(), 1, "{replies:?}");
        let data = &replies[0].agent_data;
        assert_eq!(data.agent_id, agent.agent_id);
        assert_eq!(data.first_name, b"Chat\0");
        assert_eq!(data.last_name, b"Bot\0");
        assert_eq!(data.group_title, b"Member\0");
        assert_eq!(data.group_name, b"East\0");
        assert_eq!(data.active_group_id, Uuid::from_u128(0x0a));
        assert_eq!(data.group_powers, 33554440);
        let mut logout = LogoutRequest::default();
        logout.agent_data.agent_id = agent.agent_id;
        logout.agent_data.session_id = agent.session_id;
        send(&sock, addr, 3, &logout, true).await;
        assert!(wait_for(&sock, &mut buf, LogoutReply::ID).await);
        task.await.unwrap().unwrap();
    }

    /// The shipped configuration leaves the groups module unregistered: the
    /// scene answers [`SceneReply::Missing`] and the circuit sends nothing
    /// for 386.
    #[tokio::test]
    async fn an_agent_data_update_request_without_the_module_is_unanswered() {
        use ferroan_protocol::msgs::{AgentDataUpdate, AgentDataUpdateRequest};
        let server = CircuitServer::bind().await.unwrap();
        server.set_login_scene(Arc::new(|_agent, _call| {
            let result: crate::circuit::SceneResult = Ok(SceneReply::Missing);
            result.into()
        }));
        let addr = server.local_addr().unwrap();
        let agent = expect_agent();
        let serving = server.clone();
        let task =
            tokio::spawn(async move { serving.serve_one(agent, Duration::from_secs(20)).await });
        let sock = UdpSocket::bind("127.0.0.1:0").await.unwrap();
        send(&sock, addr, 1, &use_circuit(1, 2, 42), true).await;
        let mut buf = [0u8; 4096];
        assert!(wait_for(&sock, &mut buf, RegionHandshake::ID).await);
        let mut request = AgentDataUpdateRequest::default();
        request.agent_data.agent_id = agent.agent_id;
        request.agent_data.session_id = agent.session_id;
        send(&sock, addr, 2, &request, true).await;
        let start = Instant::now();
        while start.elapsed() < Duration::from_millis(600) {
            let Some(packet) = recv(&sock, &mut buf, Duration::from_millis(100)).await else {
                continue;
            };
            assert_ne!(packet.id, AgentDataUpdate::ID, "387 leaked without a scene");
        }
        let mut logout = LogoutRequest::default();
        logout.agent_data.agent_id = agent.agent_id;
        logout.agent_data.session_id = agent.session_id;
        send(&sock, addr, 3, &logout, true).await;
        assert!(wait_for(&sock, &mut buf, LogoutReply::ID).await);
        task.await.unwrap().unwrap();
    }

    async fn wait_for(sock: &UdpSocket, buf: &mut [u8], id: ferroan_protocol::MsgId) -> bool {
        let start = Instant::now();
        while start.elapsed() < Duration::from_secs(2) {
            if let Some(packet) = recv(sock, buf, Duration::from_millis(200)).await
                && packet.id == id
            {
                return true;
            }
        }
        false
    }

    async fn wait_for_chat(
        sock: &UdpSocket,
        addr: SocketAddr,
        buf: &mut [u8],
    ) -> ferroan_protocol::IncomingPacket {
        let start = Instant::now();
        while start.elapsed() < Duration::from_secs(2) {
            if let Some(packet) = recv(sock, buf, Duration::from_millis(200)).await
                && packet.id == ChatFromSimulator::ID
            {
                let ack = PacketAck {
                    packets: vec![ferroan_protocol::msgs::packet_ack::Packets {
                        id: packet.sequence,
                    }],
                    ..Default::default()
                };
                send(sock, addr, 0, &ack, false).await;
                return packet;
            }
        }
        panic!("ChatFromSimulator did not arrive");
    }

    #[tokio::test]
    async fn an_unacked_handshake_is_resent_and_not_sent_twice() {
        let server = CircuitServer::bind().await.unwrap();
        let addr = server.local_addr().unwrap();
        let expect = expect_agent();
        let running =
            tokio::spawn(async move { server.serve_one(expect, Duration::from_secs(4)).await });
        let viewer = UdpSocket::bind("127.0.0.1:0").await.unwrap();
        send(&viewer, addr, 1, &use_circuit(1, 2, 42), true).await;
        // Same sequence again: a viewer resend, not a second circuit.
        send(&viewer, addr, 1, &use_circuit(1, 2, 42), true).await;

        let mut buf = [0u8; 4096];
        let mut handshake_seq = None;
        let mut resent = false;
        let mut packet_acks = 0u32;
        let start = Instant::now();
        while start.elapsed() < Duration::from_millis(1400) {
            let Some(packet) = recv(&viewer, &mut buf, Duration::from_millis(100)).await else {
                continue;
            };
            if packet.id == PacketAck::ID {
                packet_acks += 1;
                assert!(!packet.resent());
            }
            if packet.id == RegionHandshake::ID {
                match handshake_seq {
                    None => handshake_seq = Some(packet.sequence),
                    Some(seq) => assert_eq!(packet.sequence, seq, "a second handshake was sent"),
                }
                if packet.resent() {
                    resent = true;
                }
            }
        }
        assert!(handshake_seq.is_some(), "missing RegionHandshake");
        assert!(resent, "RegionHandshake was not resent");
        assert!(packet_acks >= 1, "UseCircuitCode was not acked");

        let mut request = LogoutRequest::default();
        request.agent_data.agent_id = Uuid::from_u128(1);
        request.agent_data.session_id = Uuid::from_u128(2);
        send(&viewer, addr, 2, &request, true).await;
        let start = Instant::now();
        let mut saw_logout = false;
        while !saw_logout && start.elapsed() < Duration::from_secs(2) {
            if let Some(packet) = recv(&viewer, &mut buf, Duration::from_millis(200)).await
                && packet.id == LogoutReply::ID
            {
                saw_logout = true;
            }
        }
        assert!(saw_logout);
        running.await.unwrap().unwrap();
    }

    #[tokio::test]
    async fn foreign_use_circuit_code_is_acked_and_served_next() {
        let server = std::sync::Arc::new(CircuitServer::bind().await.unwrap());
        let addr = server.local_addr().unwrap();
        let expect = expect_agent();
        let first = {
            let server = std::sync::Arc::clone(&server);
            tokio::spawn(async move { server.serve_one(expect, Duration::from_secs(5)).await })
        };
        let viewer = UdpSocket::bind("127.0.0.1:0").await.unwrap();
        send(&viewer, addr, 1, &use_circuit(1, 2, 42), true).await;
        let mut buf = [0u8; 4096];
        let mut saw_handshake = false;
        let start = Instant::now();
        while !saw_handshake && start.elapsed() < Duration::from_secs(2) {
            if let Some(packet) = recv(&viewer, &mut buf, Duration::from_millis(200)).await
                && packet.id == RegionHandshake::ID
            {
                saw_handshake = true;
            }
        }
        assert!(saw_handshake);

        let other = UdpSocket::bind("127.0.0.1:0").await.unwrap();
        send(&other, addr, 4, &use_circuit(1, 2, 42), true).await;
        let mut acked = false;
        let start = Instant::now();
        while !acked && start.elapsed() < Duration::from_secs(2) {
            if let Some(packet) = recv(&other, &mut buf, Duration::from_millis(200)).await
                && packet.id == PacketAck::ID
            {
                assert_eq!(packet.sequence, 0);
                assert!(!packet.reliable());
                acked = true;
            }
        }
        assert!(acked, "foreign UseCircuitCode was not acked");

        let mut ping = StartPingCheck::default();
        ping.ping_id.ping_id = 3;
        send(&viewer, addr, 2, &ping, false).await;
        let mut pong = false;
        let start = Instant::now();
        while !pong && start.elapsed() < Duration::from_secs(2) {
            if let Some(packet) = recv(&viewer, &mut buf, Duration::from_millis(200)).await
                && packet.id == CompletePingCheck::ID
            {
                pong = true;
            }
        }
        assert!(pong, "mapped viewer lost the circuit");

        let mut request = LogoutRequest::default();
        request.agent_data.agent_id = expect.agent_id;
        request.agent_data.session_id = expect.session_id;
        send(&viewer, addr, 3, &request, true).await;
        first.await.unwrap().unwrap();

        let second = {
            let server = std::sync::Arc::clone(&server);
            tokio::spawn(async move { server.serve_one(expect, Duration::from_secs(5)).await })
        };
        let mut handed = false;
        let start = Instant::now();
        while !handed && start.elapsed() < Duration::from_secs(2) {
            if let Some(packet) = recv(&other, &mut buf, Duration::from_millis(200)).await
                && packet.id == RegionHandshake::ID
            {
                handed = true;
            }
        }
        assert!(handed, "queued UseCircuitCode was not served");
        let mut request = LogoutRequest::default();
        request.agent_data.agent_id = expect.agent_id;
        request.agent_data.session_id = expect.session_id;
        send(&other, addr, 5, &request, true).await;
        second.await.unwrap().unwrap();
    }

    #[test]
    fn the_unacked_gauge_is_the_sum_of_open_circuits_and_clears_on_drop() {
        use std::sync::Arc;
        use std::sync::atomic::Ordering;

        use ferroan_protocol::reliability::Resend;

        use super::{Coding, Payload, State, UdpCounters};
        use crate::{ArrivalConfig, HandshakeConfig};

        let udp = Arc::new(UdpCounters::default());
        let mut first = State::new(
            HandshakeConfig::for_region(Uuid::nil()),
            ArrivalConfig::default(),
        );
        let mut second = State::new(
            HandshakeConfig::for_region(Uuid::nil()),
            ArrivalConfig::default(),
        );
        first.udp = Some(Arc::clone(&udp));
        second.udp = Some(Arc::clone(&udp));
        let now = std::time::Instant::now();
        let payload = Payload {
            bytes: vec![1],
            coding: Coding::Plain,
            reliable: true,
        };
        first
            .unacked
            .insert(1, payload.clone(), now, Resend::DEFAULT)
            .unwrap();
        first
            .unacked
            .insert(2, payload.clone(), now, Resend::DEFAULT)
            .unwrap();
        second
            .unacked
            .insert(3, payload, now, Resend::DEFAULT)
            .unwrap();
        first.publish_unacked();
        second.publish_unacked();
        assert_eq!(udp.unacked.load(Ordering::Relaxed), 3);
        first.unacked.acknowledge([1]);
        first.publish_unacked();
        assert_eq!(udp.unacked.load(Ordering::Relaxed), 2);
        drop(first);
        assert_eq!(udp.unacked.load(Ordering::Relaxed), 1);
        drop(second);
        assert_eq!(udp.unacked.load(Ordering::Relaxed), 0);
    }
}

#[cfg(test)]
mod image_seq_tests {
    use super::ImageSequences;

    #[test]
    fn an_image_sequence_must_increase_until_the_map_resets() {
        let mut seq = ImageSequences::default();
        assert!(seq.accept(1_000, 7, 5));
        assert!(!seq.accept(1_000, 7, 5));
        assert!(!seq.accept(1_000, 7, 4));
        assert!(seq.accept(1_000, 7, 6));
        assert!(seq.accept(1_000, 8, 1));
        assert!(seq.accept(20_000, 7, 7));
        assert!(!seq.accept(31_001, 7, 1));
        assert!(seq.accept(61_002, 7, 1));
    }

    #[test]
    fn a_new_image_local_id_past_the_cap_is_refused() {
        let mut seq = ImageSequences::default();
        for id in 0..super::MAX_IMAGE_SEQUENCES as u32 {
            assert!(seq.accept(1_000, id, 1));
        }
        assert!(!seq.accept(1_000, super::MAX_IMAGE_SEQUENCES as u32, 1));
        assert_eq!(seq.last.len(), super::MAX_IMAGE_SEQUENCES);
        assert!(seq.accept(1_000, 0, 2));
        assert!(seq.accept(31_001, 7, 1));
        assert_eq!(seq.last.len(), 1);
    }
}
