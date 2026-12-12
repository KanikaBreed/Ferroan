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
// Ported to Rust for Ferroan from TerrainData, OpenSimTerrainCompressor,
// LLClientView.SendLayerData and OpenMetaverse.BitPack at
// KanikaBreed/OpenSim-Tranquillity @ c70fee205f64ee8672a8d607cef6a733931da951.
// Copyright (c) 2026 Ferroan contributors
// SPDX-License-Identifier: MIT

//! Read-only region terrain, the prim load, region settings, object XML and
//! the frame thread. The frame ticks at the shipped `FrameTime`,
//! stores the login presence, and answers a forwarded chat with those positions.
//! A landing updates the position. An `AgentUpdate` stores movement intent on
//! that presence. Each tick integrates that intent with the walking stand-in,
//! and the movement animation follows it ([`animation`]).
//! Each viewer has an entity-update queue. A second update for the same local
//! id merges flags. The default prioritizer places that viewer's avatar first,
//! then other avatars, attachments, and prims by distance. Beside it, each
//! viewer gets the other avatars' full updates, appearances and kills
//! ([`avatars`]), and every 50th frame the minimap dots ([`coarse`]). This
//! crate does not write those packets.
//!
//! An OAR load reads the control file and the region a path belongs to ([`oar`]).
//! Estate settings and access lists are [`write_estate`]. Linking one region
//! is [`link_region`].
//! [`oar::load_oar_assets`] uploads `assets/` members from that walk.
//! Estate edits, terrain upload, physics and wind `LayerData` are later rows.
//! `ferroan-region` keeps this load at startup. Stored prims have full update blocks ([`prim_update`]).
//! Initial data queues them in link order. Q65c3 drains them onto the wire.
//! An OAR load's creator, owner and group rewrite is [`oar_owners`].
//! Region environment settings load, store and remove are [`environment`].
//! Startup applies a stored document and does not write one.
//! Region settings load is [`open_region_settings`] and the writer is
//! [`store_region_settings`]. Startup does not call that writer; the OAR load
//! rows do, where `RegionSettings.Save()` calls it.

#![cfg_attr(test, allow(clippy::unwrap_used, clippy::expect_used, clippy::panic))]

pub mod animation;
pub mod avatars;
mod bits;
pub mod buy;
pub mod client_flags;
pub mod coarse;
mod compress;
mod compressed_update;
pub mod create_update;
pub mod crossing;
mod culling;
pub mod descendents;
pub mod entity_queue;
mod environment;
mod error;
mod estate;
mod estate_store;
mod frame;
mod gltf;
pub mod health;
mod height;
pub mod iar;
mod initial;
pub mod inventory_rez;
pub mod inventory_transfer;
pub mod land_id;
mod link;
pub mod linkset_store;
pub mod media_write;
mod merge;
pub mod money;
mod motion;
pub mod npc;
pub mod oar;
pub mod oar_owners;
mod obb;
mod object_change;
pub mod object_permissions;
pub mod object_properties;
mod objects;
pub mod parcels;
mod payloads;
mod persist;
mod prim_appearance;
mod prim_flags;
pub mod prim_update;
pub mod prioritizer;
mod raw32;
pub mod region_info;
mod region_start;
mod rez;
mod row_cell;
mod script_clock;
pub mod set_appearance;
mod settings;
mod sim_stats;
mod sky;
mod store;
mod stored_scene;
mod viewer_cache;
mod viewer_environment;
pub use stored_scene::{
    MEDIA_MIN_FACE_BYTES, MEDIA_REPLY_CAP, MediaFacts, PhysicsScaleLimits, PrimScaleLimits,
};
pub use xml::media_face_osd;
pub mod take;
pub mod terse;
#[cfg(test)]
mod test_store;
mod walk;
#[cfg(test)]
mod walk_capture;
mod water;
pub mod wind;
pub mod wind_volumes;
mod xml;

pub use animation::{Anim, AnimationSet, AnimationTransfer, MAX_OTHER_ANIMATIONS, Movement};
pub use avatars::{AvatarFull, AvatarLook, AvatarPacket, MAX_AVATAR_PACKETS};
pub use buy::{
    AgentTaskItem, BuyInbox, BuyJob, COPY_INVENTORY_UNAVAILABLE, ContentsSnapshot, CopyPerms,
    ITEM_NO_TRANSFER, SALE_TYPE_CONTENTS, SALE_TYPE_COPY, SALE_TYPE_NOT, SALE_TYPE_ORIGINAL,
    agent_item_from_task, copy_item_perms, part_creator_fields, removes_from_prim,
};
pub use coarse::{COARSE_EVERY_FRAMES, CoarseLocations, MAX_COARSE_LOCATIONS};
pub use compress::TerrainLayer;
pub use create_update::{CreateUpdateItem, create_update_packet};
pub use crossing::{CROSS_JOBS, CrossInbox, CrossJob};
pub use descendents::{
    FolderRow, ItemRow, descendents_packets, folder_data_block, inventory_crc_real,
    item_data_block, null_folder_block, null_item_block,
};
pub use entity_queue::{
    ANIMATIONS, CANCEL_KILL, ClassifiedUpdate, EntityUpdateQueue, FULL_UPDATE,
    FULL_UPDATE_WITH_ANIM, FieldPacket, KILL, MATERIAL_OVR, MAX_ENTITY_UPDATES, POSITION,
    QueuedUpdate, ROTATION, SCALE, SEND_IN_TRANSIT, TERSE_UPDATE, UPDATE_PROBE, VELOCITY, classify,
};
pub use environment::{
    AppliedRegionEnvironment, EnvironmentError, StoreOnRegionOutcome, apply_region_environment,
    load_region_environment, open_region_environment, remove_region_environment, store_on_region,
    store_region_environment,
};
pub use error::{ObjectError, TerrainError};
pub use estate::{
    EstateAccess, EstateError, MAX_ESTATE_MANAGERS, estate_region_flags, open_estate,
    open_estate_on, open_stored_estate_on,
};
pub use estate_store::{EstateBan, StoredEstate, link_region, load_estate, write_estate};
pub use ferroan_physics::CameraReply;
pub use region_info::{EstateInfo, RegionInfoModel, RegionInfoSettings};
// The frame's script-thread types cross to the region walk through the
// scene's own API (`RegionScriptOutcome`), so the walk names them here and
// the engine stays linked through the scene alone (P4.17, D123). The frame's
// rez path carries the routing types too: the script-start refusal names the
// owning object and reads the region's engine layout (D125, Q294).
pub use ferroan_scripting::{EngineLayout, HostSay, RegionNote, RegionSink, RezRouting};
pub use frame::{
    CHILD_NOTICE_QUEUE, ChildNotice, ChildPass, ChildViewStored, ChildViewUpdate, DeleteRights,
    HopReturn, Leaving, LocalTeleport, MovedAway, ParcelSender, Pending, Presence, Seat,
    TELEPORT_IS_FLYING, TeleportStored, TerrainFrame, ViewerLink, landed_z,
};
pub use height::{Heightmap, REVISION_V2_GZIP, movement_z};
pub use initial::{DEFAULT_INITIAL_TERRAIN, InitialTerrain};
pub use linkset_store::{LINKSETDATA_MAX, LinksetStore, LinksetStoreEntry};
pub use media_write::{MediaError, MediaWrite};
pub use merge::{MERGE_MASK, clip_bounding_size, merge_with_bounding};
pub use motion::{Applied, MAX_DRAW_DISTANCE, Motion, MotionUpdate, ReturnData, clock_ms};
pub use oar::{
    ArchiveCandidate, ArchivePermissions, ArchivedRegion, LoadOarOptions, LoadOarParse,
    LoadOarRegion, MemberKind, OarEntry, OarEstateWrite, OarReport, OarSceneSettings, OarSettings,
    OarSettingsLoad, OarSettingsOutcome, OarSource, OarTerrain, PermissionClass, SaveError,
    SaveMember, SaveOarOptions, SaveOarParse, SaveObject, SaveRegion, SaveReport, ScenesGroup,
    SimulatorRegion, archivable, can_archive_object, create_control_file, land_data_path, load_oar,
    load_oar_settings, load_oar_terrain, load_oar_terrain_baked, load_oar_with, member_plan,
    object_body, object_filename, object_path, parse_load_oar, parse_save_oar, save_oar,
    save_oar_to_file, save_object, terrain_body,
};
pub use object_change::PrimEdit;
pub use objects::{
    InventoryItem, MAX_LINKSET_PRIMS, MAX_REGION_OBJECTS, ObjectGroup, ObjectPart, ObjectRaw,
    ObjectShape, ObjectStoreKind, load_objects, load_objects_limited, omv_uuid, open_objects,
};
pub use payloads::{
    DynAttrs, Keyframe, KeyframeMotion, LinksetData, LinksetEntry, MaterialOverride, MediaFace,
    ObjectAnimation, PhysicsInertia, RenderMaterials, Vehicle, media_face_wire,
};
pub use persist::{
    BACKUP_COPY_TICKS, BackupBatch, BackupFacts, BackupPolicy, DEFAULT_BACKUP_FRAMES,
    DEFAULT_MAX_SECONDS, DEFAULT_MIN_SECONDS, DefaultParcel, MAX_BACKUP_FRAMES, QueuedBackup,
    TICKS_PER_SECOND, backup_copy_crc, backup_interval, column_dump, periodic_due, persist_window,
    persists, remove_group, save_groups, stamp_backup_copy, store_default_parcel_if_absent,
};
pub use prim_appearance::{AppearanceEdit, ShapeFields};
pub use prim_flags::{ExtraPhysics, PrimFlagEdit};
pub use prioritizer::{PriorityEntity, PriorityViewer, best_avatar_responsiveness};
pub use raw32::{is_raw32_name, load_raw32};
pub use region_start::{INV_TYPE_LSL, RegionScriptItem, RegionScriptOutcome};
pub use rez::RezRequest;
pub use script_clock::region_clock;
pub use settings::{
    RegionSettings, SettingsSource, SpawnPoint, open_region_settings, store_region_settings,
};
pub use sky::{ASSET_TYPE_TEXTURE, AbsCoefData, FrameError, MCoefData, SkyData};
pub use store::{
    TerrainSource, WorldMap, load_world_map, open_terrain, save_terrain_on_tick,
    store_loaded_baked_terrain,
};
pub use take::{
    ASSET_TYPE_OBJECT, DerezAction, FOLDER_TYPE_LOST_AND_FOUND, FOLDER_TYPE_OBJECT,
    FOLDER_TYPE_TRASH, FolderSpec, INV_TYPE_OBJECT, TakeBundle, TakeInbox, TakeJob, plan_bundles,
};
pub use viewer_environment::ViewerEnvironment;
pub use walk::AVATAR_SIZE_Z;
pub use water::WaterData;
pub use xml::blank_part;
pub use xml::{
    from_coalesced_xml, from_coalesced_xml_data, from_original_xml, from_xml2, to_coalesced_xml,
    to_original_xml, to_original_xml_in_region, to_xml2, to_xml2_in_region,
};
