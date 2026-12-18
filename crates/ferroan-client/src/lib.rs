// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT

//! The region side of one LLUDP circuit, the seed capability and an event queue.
//!
//! Category token buckets gate resends, land and task sends. Empty event polls
//! wait for the C# hold deadline.

#![cfg_attr(test, allow(clippy::unwrap_used, clippy::expect_used, clippy::panic))]

mod agent_animations;
mod appearance;
mod arrival;
mod caps;
mod chat;
mod circuit;
mod datagram_log;
mod entity_feed;
mod estate_owner_message;
mod material;
mod task_batch;
pub use material::{Face, packet as material_packet};
pub use task_batch::{TaskBatch, TaskPackets, object_animation_payload, object_property_packets};
mod event_queue;
mod handshake;
mod json_rpc_root;
mod names;
mod return_hop;
mod server_teleport;
mod source_hop;
mod teleport;
mod throttle;
mod viewer_bakes;
mod world_map;

pub use agent_animations::{AgentAnimations, Anim};
pub use appearance::{
    AvatarWire, DEFAULT_TEXTURE as DEFAULT_AVATAR_TEXTURE, LiveAvatar, StoredAppearance,
};
pub use arrival::{
    ArrivalConfig, LandLayer, ParcelOverlayChunk, VIA_LOGIN, land_at_complete, land_at_initial,
};
pub use caps::{
    CapAnswer, CapExchange, CapGrantSet, CapService, CapTarget, CapsError, CapsRegistry,
    CapsServer, SeedFlags, UploaderRoutes,
};
pub use chat::{
    AudienceSource, ChatAudience, ChatListener, deliver_object_chat, deliver_script_say,
};
pub use circuit::{
    AddedPrim, AgentMotionUpdate, AppearanceUpdate, CircuitError, CircuitExpect, CircuitServer,
    CircuitStop, CircuitTiming, ExtraPhysicsUpdate, FlagUpdate, InventoryRez, LoginPose,
    LoginReservation, LoginScene, MAX_NAME_REPLIES, MovementComplete, ObjectEdit, PENDING_LOGINS,
    ParcelQuery, PermissionUpdate, RootArrival, SceneAgentData, SceneAnswer, SceneCall,
    SceneDeparture, SceneMove, SceneRefused, SceneReply, SceneResult, ShapeUpdate, TeleportRequest,
    UdpCounters,
};
pub use entity_feed::{
    AVATAR_TERSE_LEN, AvatarPacket, EntityFeed, EntityUpdates, PropertySend, agent_alert,
    agent_alert_message, alert_message, attached_sound_gain_change, avatar_animation,
    blue_box_message, coarse_update, kill_packets, triggered_sound,
};
pub use estate_owner_message::{
    EstateAccessDeltaMessage, RegionDebugMessage, RegionTerrainMessage, SetRegionInfoMessage,
    TerrainHeightsMessage, TerrainTextureMessage,
};
pub use event_queue::EventQueueError;
pub use handshake::{HandshakeConfig, StoredHandshake};
pub use names::{
    MAX_CIRCUIT_LOOKUPS, MAX_NAME_CACHE, MAX_NAME_LOOKUPS, NameFuture, NameSource, RegionNames,
    UserName,
};
pub use return_hop::{ROOT_WAIT, ReturnPose, ReturnSlot, UPDATE_WAIT};
pub use server_teleport::{
    HomeInfo, HomeOutcome, HomeSource, SERVER_TELEPORT_QUEUE, ServerTeleportCommand,
    ServerTeleportHub,
};
pub use source_hop::{
    CONNECT_INNER, FinishEvent, HopOut, HopPose, HopRequest, INTERNAL, NOT_FOUND, RESOLVE_FAILED,
    SourceHop, caps_seed, connect_reason, offline_map_block, teleport_finish_event,
};
pub use teleport::{IS_FLYING, TeleportRegion, VIA_LOCATION};
pub use throttle::{
    CLIENT_MAX_BPS, CLIENT_MAX_BPS_RANGE, CircuitThrottle, LEGACY_REGION_SIZE, SCENE_MAX_BPS,
    ThrottleShare, child_throttle_factor,
};
pub use viewer_bakes::{BakeSnapshot, CacheItem, TEXTURE_COUNT, WornLayer};
pub use world_map::{
    CircuitWorldMap, MAX_MAP_NAME_QUEUE, MAX_NAME_SEARCH, MapBlockRequestData, MapBlockRequested,
    MapBlockRow, MapBlockSource, MapNameRequestData, MapNameRequested, MapNameSource,
    MapSearchAlert, NO_MATCHES_ALERT, REGION_SIZE, SHORT_NAME_ALERT, WorldMap,
};
