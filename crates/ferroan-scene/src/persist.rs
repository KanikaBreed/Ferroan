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
//   Source/OpenSim.Data.SQLite/SQLiteSimulationData.cs
//     (StoreObject, RemoveObject, fillPrimRow, fillShapeRow, fillItemRow,
//      StorePrimInventory, StoreLandObject, fillLandRow)
//   Source/OpenSim.Region.Framework/Scenes/SceneObjectGroup.cs
//     (HasGroupChanged, isTimeToPersist, ProcessBackup)
//   Source/OpenSim.Region.Framework/Scenes/Scene.cs
//     (PeriodicBackup, UseBackup, the backup frame, Backup)
//   Source/OpenSim.Framework/LandData.cs
//   Source/OpenSim.Region.CoreModules/World/Land/LandManagementModule.cs
//     (CreateDefaultParcel)
//   OpenSim-NGC/OpenSim-Tranquillity @ 41f18f983bb2bfc82e033fed410d361ba57d5aa4
// Ferroan changes: Copyright (c) 2026 Ferroan contributors,
// SPDX-License-Identifier: MIT

//! SQLite backup of one region's prims and its default parcel.
//!
//! [`persists`] and [`periodic_due`] decide which groups a backup includes.
//! The frame queues a [`BackupBatch`] and does not run SQL. [`save_groups`]
//! replaces each part's prim, shape and task-inventory rows by UUID, and
//! leaves a part that left the group. [`remove_group`] deletes one group.
//! [`store_default_parcel_if_absent`] writes the whole-region parcel when the
//! region has no land row, and no other land.

use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use ferroan_db::Pool;
use ferroan_diag::{
    Kind, OBJECT_TASK_ITEMS, REGION_BACKUP_FRAMES, REGION_LINKSET_PRIMS, REGION_OBJECTS, refuse,
};
use uuid::Uuid;

use crate::error::ObjectError;
use crate::objects::{
    InventoryItem, MAX_LINKSET_PRIMS, MAX_REGION_OBJECTS, MAX_TASK_ITEMS, ObjectGroup, ObjectPart,
};

/// `Scene.cs` `DEFAULT_MIN_TIME_FOR_PERSISTENCE`, in seconds.
pub const DEFAULT_MIN_SECONDS: i64 = 60;
/// `Scene.cs` `DEFAULT_MAX_TIME_FOR_PERSISTENCE`, in seconds.
pub const DEFAULT_MAX_SECONDS: i64 = 600;
/// One second in `DateTime` ticks. The scene multiplies the second counts by this.
pub const TICKS_PER_SECOND: i64 = 10_000_000;
/// `Scene.cs` `m_update_backup`.
pub const DEFAULT_BACKUP_FRAMES: u64 = 200;
/// Largest accepted `UpdateStorageEveryNFrames`. Zero is refused because the frame test divides by it.
pub const MAX_BACKUP_FRAMES: u64 = 1_000_000;

const DEFAULT_PARCEL_FLAGS: u32 = 1 | 2 | 8 | 64 | (1 << 13) | (1 << 27) | (1 << 29);
const DEFAULT_PARCEL_AREA: i64 = 65_536;
const DEFAULT_BITMAP_LEN: usize = 512;

/// `[Startup] UseSceneBackup`, `PeriodicBackup` and the persistence window.
/// `PeriodicBackup` is the scene property, not an ini key. It starts true.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BackupPolicy {
    pub use_backup: bool,
    pub periodic: bool,
    pub every_n_frames: u64,
    pub min_ticks: i64,
    pub max_ticks: i64,
}

impl Default for BackupPolicy {
    fn default() -> Self {
        Self {
            use_backup: true,
            periodic: true,
            every_n_frames: DEFAULT_BACKUP_FRAMES,
            min_ticks: DEFAULT_MIN_SECONDS * TICKS_PER_SECOND,
            max_ticks: DEFAULT_MAX_SECONDS * TICKS_PER_SECOND,
        }
    }
}

/// Groups to store and root uuids to remove. The frame builds this. A region
/// task writes it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct BackupBatch {
    pub save: Vec<ObjectGroup>,
    pub delete: Vec<Uuid>,
}

/// One backup the region task writes, in queue order. `done` is the shutdown
/// ack. A periodic backup leaves it empty. `finish` tells the writer to exit
/// after this batch, while the circuit may still hold a sender.
pub struct QueuedBackup {
    pub batch: BackupBatch,
    pub done: Option<tokio::sync::oneshot::Sender<Result<(), String>>>,
    pub finish: bool,
}

/// What [`crate::stored_scene::StoredScene::collect_backup`] selected.
#[derive(Clone, Debug, Default)]
pub(crate) struct PreparedBackup {
    pub batch: BackupBatch,
    pub full: Vec<u32>,
    pub roots: Vec<u32>,
}

/// The inputs of `ProcessBackup` and `isTimeToPersist`. Times are ticks.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BackupFacts {
    pub backup: bool,
    pub deleted: bool,
    pub in_transit: bool,
    pub uuid_zero: bool,
    pub temporary: bool,
    pub selected: bool,
    pub attachment: bool,
    pub dirty: bool,
    pub use_backup: bool,
    pub forced: bool,
    pub shutting_down: bool,
    pub min_ticks: i64,
    pub max_ticks: i64,
    pub now: i64,
    pub last_changed: i64,
    pub first_changed: i64,
}

/// The parcel identity for one default-parcel write. The other fields are the
/// `LandData` constructor and `CreateDefaultParcel`'s 256 m bitmap.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DefaultParcel {
    pub id: Uuid,
    pub owner: Uuid,
    pub claim_date: i32,
    pub local_id: i32,
}

/// Frozen `DateTime.UtcNow.Ticks` for the column fixture. Pin9's `edit`
/// comparison assigns this one value to every part. A live backup reads the
/// clock inside each part copy (`SceneObjectPart.cs` 2475) and leaves the
/// live revision unchanged.
pub const BACKUP_COPY_TICKS: i64 = 6_380_000_000_000_740_200;

/// Low 32 bits, the same truncation as an unchecked C# `(int)` cast of a `long`.
pub fn backup_copy_crc(ticks: i64) -> i32 {
    ticks as i32
}

/// Assign one revision per part copy. Each call reads the clock, matching
/// `SceneObjectPart.Copy` (`SceneObjectPart.cs` 2475). The caller does not
/// write the revision back onto the live part.
pub fn stamp_backup_copy(group: &mut ObjectGroup, mut clock: impl FnMut() -> i64) {
    for part in &mut group.parts {
        part.pseudo_crc = Some(backup_copy_crc(clock()));
    }
}

/// `HasGroupChanged` scales the scene window by `2.0f` when the region has no
/// root agent. The multiply is a float multiply. An occupied region keeps the
/// scene ticks.
pub fn persist_window(min_ticks: i64, max_ticks: i64, empty_region: bool) -> (i64, i64) {
    if !empty_region {
        return (min_ticks, max_ticks);
    }
    let factor = 2.0f32;
    (
        (min_ticks as f32 * factor) as i64,
        (max_ticks as f32 * factor) as i64,
    )
}

/// `UpdateStorageEveryNFrames`. Zero and a value past [`MAX_BACKUP_FRAMES`] are refused.
pub fn backup_interval(configured: i64) -> Result<u64, ObjectError> {
    let observed = u64::try_from(configured).unwrap_or(0);
    if configured < 1 || observed > MAX_BACKUP_FRAMES {
        refuse(
            REGION_BACKUP_FRAMES,
            Kind::Hard,
            MAX_BACKUP_FRAMES,
            observed,
            "backup",
        );
        return Err(ObjectError::Store(format!(
            "backup interval {configured} is outside 1..={MAX_BACKUP_FRAMES}"
        )));
    }
    Ok(observed)
}

/// The frame counter has already moved. Due when periodic backup is on and the
/// frame divides the interval. An interval of zero is not due.
pub fn periodic_due(periodic_backup: bool, frame: u64, every_n_frames: u64) -> bool {
    periodic_backup && every_n_frames != 0 && frame.is_multiple_of(every_n_frames)
}

/// `ProcessBackup`'s decision to call `StoreObject`. A forced save still stores
/// a selected group and an attachment that is already marked for backup. It
/// does not store a temporary, deleted, in-transit or zero-uuid group, a group
/// that is not marked for backup, a clean group, or any group when backup is
/// off. An attachment is never marked for backup in practice: the seat's
/// `DetachFromBackup` (`AttachmentsModule.cs` 709) clears the flag before
/// `ProcessBackup`'s `!Backup` return (`SceneObjectGroup.cs` 3224–3229), so
/// the builder reads the registry and a forced save never stores a worn group
/// (Q571a).
pub fn persists(facts: &BackupFacts) -> bool {
    if !facts.backup || facts.deleted || facts.in_transit || facts.uuid_zero || facts.temporary {
        return false;
    }
    if !facts.dirty || !facts.use_backup {
        return false;
    }
    facts.forced || time_to_persist(facts)
}

fn time_to_persist(facts: &BackupFacts) -> bool {
    if facts.selected || facts.deleted || facts.attachment || !facts.dirty {
        return false;
    }
    if facts.shutting_down {
        return true;
    }
    let (min_ticks, max_ticks) = if facts.min_ticks == 0 || facts.max_ticks == 0 {
        (
            DEFAULT_MIN_SECONDS * TICKS_PER_SECOND,
            DEFAULT_MAX_SECONDS * TICKS_PER_SECOND,
        )
    } else {
        (facts.min_ticks, facts.max_ticks)
    };
    let last = if facts.last_changed == 0 {
        facts.now
    } else {
        facts.last_changed
    };
    let first = if facts.first_changed == 0 {
        facts.now
    } else {
        facts.first_changed
    };
    facts.now.saturating_sub(last) > min_ticks || facts.now.saturating_sub(first) > max_ticks
}

/// Replace each part's prim, shape and task-inventory rows. `parts[0]` is the
/// root, and its uuid is the scene group id. Each part is deleted by UUID
/// before it is inserted, which is how a linked part leaves its old
/// `SceneGroupID`. A part that left the group stays until [`remove_group`].
pub async fn save_groups(
    pool: &Pool,
    region: Uuid,
    groups: &[ObjectGroup],
) -> Result<(), ObjectError> {
    check_counts(groups)?;
    let Some(sqlite) = pool.sqlite() else {
        return Err(ObjectError::Store("connection is not SQLite".to_owned()));
    };
    let region_text = uuid_text(region);
    let mut tx = sqlite.begin().await.map_err(store)?;
    for group in groups {
        let Some(root) = group.parts.first() else {
            continue;
        };
        let group_id = uuid_text(root.uuid);
        for part in &group.parts {
            delete_part(&mut tx, &uuid_text(part.uuid)).await?;
        }
        for (index, part) in group.parts.iter().enumerate() {
            let start = if index == 0 {
                group.rez_parameter.as_deref()
            } else {
                None
            };
            insert_prim(&mut tx, part, &group_id, &region_text, start).await?;
            insert_shape(&mut tx, part).await?;
            for item in &part.items {
                insert_item(&mut tx, part, item).await?;
            }
        }
    }
    tx.commit().await.map_err(store)?;
    Ok(())
}

/// `RemoveObject`. The group's prims, shapes and task items are deleted. Land is left in place.
pub async fn remove_group(pool: &Pool, region: Uuid, group: Uuid) -> Result<(), ObjectError> {
    let Some(sqlite) = pool.sqlite() else {
        return Err(ObjectError::Store("connection is not SQLite".to_owned()));
    };
    let mut tx = sqlite.begin().await.map_err(store)?;
    delete_group(&mut tx, &uuid_text(group), &uuid_text(region)).await?;
    tx.commit().await.map_err(store)?;
    Ok(())
}

/// `StoreLandObject` for the default whole-region parcel, and only when this
/// region has no land row. A second call does not write another parcel, and
/// this path writes no access row. The bitmap is the 256 m square.
pub async fn store_default_parcel_if_absent(
    pool: &Pool,
    region: Uuid,
    parcel: &DefaultParcel,
) -> Result<(), ObjectError> {
    let Some(sqlite) = pool.sqlite() else {
        return Err(ObjectError::Store("connection is not SQLite".to_owned()));
    };
    let region_text = uuid_text(region);
    let mut tx = sqlite.begin().await.map_err(store)?;
    let count: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM land WHERE RegionUUID = ?1 COLLATE NOCASE")
            .bind(&region_text)
            .fetch_one(&mut *tx)
            .await
            .map_err(store)?;
    if count == 0 {
        insert_default_parcel(&mut tx, &region_text, parcel).await?;
    }
    tx.commit().await.map_err(store)?;
    Ok(())
}

fn check_counts(groups: &[ObjectGroup]) -> Result<(), ObjectError> {
    let mut prims = 0u64;
    for group in groups {
        let count = group.parts.len() as u64;
        prims = prims.saturating_add(count);
        if count > MAX_LINKSET_PRIMS {
            refuse(
                REGION_LINKSET_PRIMS,
                Kind::Hard,
                MAX_LINKSET_PRIMS,
                count,
                "backup",
            );
            return Err(ObjectError::Linkset {
                configured: MAX_LINKSET_PRIMS,
                observed: count,
            });
        }
        for part in &group.parts {
            let items = part.items.len() as u64;
            if items > MAX_TASK_ITEMS {
                refuse(
                    OBJECT_TASK_ITEMS,
                    Kind::Hard,
                    MAX_TASK_ITEMS,
                    items,
                    "backup",
                );
                return Err(ObjectError::TaskItems {
                    configured: MAX_TASK_ITEMS,
                    observed: items,
                });
            }
        }
    }
    if prims > MAX_REGION_OBJECTS {
        refuse(
            REGION_OBJECTS,
            Kind::Hard,
            MAX_REGION_OBJECTS,
            prims,
            "backup",
        );
        return Err(ObjectError::Objects {
            configured: MAX_REGION_OBJECTS,
            observed: prims,
        });
    }
    Ok(())
}

async fn delete_group(
    tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
    group: &str,
    region: &str,
) -> Result<(), ObjectError> {
    sqlx::query(
        "DELETE FROM primitems WHERE primID IN (SELECT UUID FROM prims WHERE SceneGroupID = ?1 AND RegionUUID = ?2)",
    )
    .bind(group)
    .bind(region)
    .execute(&mut **tx)
    .await
    .map_err(store)?;
    sqlx::query(
        "DELETE FROM primshapes WHERE UUID IN (SELECT UUID FROM prims WHERE SceneGroupID = ?1 AND RegionUUID = ?2)",
    )
    .bind(group)
    .bind(region)
    .execute(&mut **tx)
    .await
    .map_err(store)?;
    sqlx::query("DELETE FROM prims WHERE SceneGroupID = ?1 AND RegionUUID = ?2")
        .bind(group)
        .bind(region)
        .execute(&mut **tx)
        .await
        .map_err(store)?;
    Ok(())
}

/// `StoreObject` finds a part by UUID. Task items for that part are replaced,
/// matching `StorePrimInventory`.
async fn delete_part(
    tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
    uuid: &str,
) -> Result<(), ObjectError> {
    sqlx::query("DELETE FROM primitems WHERE primID = ?1")
        .bind(uuid)
        .execute(&mut **tx)
        .await
        .map_err(store)?;
    sqlx::query("DELETE FROM primshapes WHERE UUID = ?1")
        .bind(uuid)
        .execute(&mut **tx)
        .await
        .map_err(store)?;
    sqlx::query("DELETE FROM prims WHERE UUID = ?1")
        .bind(uuid)
        .execute(&mut **tx)
        .await
        .map_err(store)?;
    Ok(())
}

async fn insert_prim(
    tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
    part: &ObjectPart,
    group: &str,
    region: &str,
    start: Option<&str>,
) -> Result<(), ObjectError> {
    let (sound, gain) = if part.sound.is_nil() {
        (uuid_text(Uuid::nil()), 0.0)
    } else {
        (uuid_text(part.sound), part.sound_gain)
    };
    let keyframe = part.raw.keyframe_motion.clone().unwrap_or_default();
    // `SerializeAnimations` returns null when the part has no animation list.
    let animations = part.raw.sopanims.as_deref();
    let vehicle = part
        .raw
        .vehicle
        .clone()
        .filter(|text| !text.is_empty())
        .unwrap_or_default();
    let inertia = part
        .raw
        .phys_inertia
        .clone()
        .filter(|text| !text.is_empty())
        .unwrap_or_default();
    sqlx::query(
        "INSERT INTO prims (
            UUID, RegionUUID, CreationDate, Name, LinkNumber, SceneGroupID, Text, Description,
            SitName, TouchName, ObjectFlags, CreatorID, OwnerID, GroupID, LastOwnerID, RezzerID,
            OwnerMask, NextOwnerMask, GroupMask, EveryoneMask, BaseMask,
            PositionX, PositionY, PositionZ, GroupPositionX, GroupPositionY, GroupPositionZ,
            VelocityX, VelocityY, VelocityZ, AngularVelocityX, AngularVelocityY, AngularVelocityZ,
            AccelerationX, AccelerationY, AccelerationZ, RotationX, RotationY, RotationZ, RotationW,
            SitTargetOffsetX, SitTargetOffsetY, SitTargetOffsetZ,
            SitTargetOrientW, SitTargetOrientX, SitTargetOrientY, SitTargetOrientZ, SitTargetActive,
            standtargetx, standtargety, standtargetz, sitactrange,
            ColorR, ColorG, ColorB, ColorA, PayPrice, PayButton1, PayButton2, PayButton3, PayButton4,
            TextureAnimation, ParticleSystem,
            CameraEyeOffsetX, CameraEyeOffsetY, CameraEyeOffsetZ,
            CameraAtOffsetX, CameraAtOffsetY, CameraAtOffsetZ,
            LoopedSound, LoopedSoundGain, ForceMouselook, ScriptAccessPin, AllowedDrop, DieAtEdge,
            SalePrice, SaleType, ClickAction, Material, CollisionSound, CollisionSoundVolume,
            VolumeDetect, MediaURL, AttachedPosX, AttachedPosY, AttachedPosZ, DynAttrs,
            PhysicsShapeType, Density, GravityModifier, Friction, Restitution, KeyframeMotion,
            PassTouches, PassCollisions, RotationAxisLocks, Vehicle, PhysInertia, pseudocrc,
            sopanims, linksetdata, StartStr
        ) VALUES (
            ?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16,
            ?17, ?18, ?19, ?20, ?21, ?22, ?23, ?24, ?25, ?26, ?27, ?28, ?29, ?30, ?31, ?32,
            ?33, ?34, ?35, ?36, ?37, ?38, ?39, ?40, ?41, ?42, ?43, ?44, ?45, ?46, ?47, ?48,
            ?49, ?50, ?51, ?52, ?53, ?54, ?55, ?56, ?57, ?58, ?59, ?60, ?61, ?62, ?63, ?64,
            ?65, ?66, ?67, ?68, ?69, ?70, ?71, ?72, ?73, ?74, ?75, ?76, ?77, ?78, ?79, ?80,
            ?81, ?82, ?83, ?84, ?85, ?86, ?87, ?88, ?89, ?90, ?91, ?92, ?93, ?94, ?95, ?96,
            ?97, ?98, ?99, ?100, ?101, ?102
        )",
    )
    .bind(uuid_text(part.uuid))
    .bind(region)
    .bind(i64::from(part.creation_date))
    .bind(&part.name)
    .bind(i64::from(part.link_num))
    .bind(group)
    .bind(&part.text)
    .bind(&part.description)
    .bind(&part.sit_name)
    .bind(&part.touch_name)
    .bind(i64::from(part.flags))
    .bind(&part.creator_id)
    .bind(uuid_text(part.owner_id))
    .bind(uuid_text(part.group_id))
    .bind(uuid_text(part.last_owner_id))
    .bind(uuid_text(part.rezzer_id))
    .bind(i64::from(part.owner_mask))
    .bind(i64::from(part.next_owner_mask))
    .bind(i64::from(part.group_mask))
    .bind(i64::from(part.everyone_mask))
    .bind(i64::from(part.base_mask))
    .bind(f64::from(part.offset[0]))
    .bind(f64::from(part.offset[1]))
    .bind(f64::from(part.offset[2]))
    .bind(f64::from(part.group_position[0]))
    .bind(f64::from(part.group_position[1]))
    .bind(f64::from(part.group_position[2]))
    .bind(f64::from(part.velocity[0]))
    .bind(f64::from(part.velocity[1]))
    .bind(f64::from(part.velocity[2]))
    .bind(f64::from(part.angular_velocity[0]))
    .bind(f64::from(part.angular_velocity[1]))
    .bind(f64::from(part.angular_velocity[2]))
    .bind(f64::from(part.acceleration[0]))
    .bind(f64::from(part.acceleration[1]))
    .bind(f64::from(part.acceleration[2]))
    .bind(f64::from(part.rotation[0]))
    .bind(f64::from(part.rotation[1]))
    .bind(f64::from(part.rotation[2]))
    .bind(f64::from(part.rotation[3]))
    .bind(f64::from(part.sit_target_position[0]))
    .bind(f64::from(part.sit_target_position[1]))
    .bind(f64::from(part.sit_target_position[2]))
    .bind(f64::from(part.sit_target_rotation[3]))
    .bind(f64::from(part.sit_target_rotation[0]))
    .bind(f64::from(part.sit_target_rotation[1]))
    .bind(f64::from(part.sit_target_rotation[2]))
    .bind(explicit_sit(part))
    .bind(f64::from(part.stand_offset[0]))
    .bind(f64::from(part.stand_offset[1]))
    .bind(f64::from(part.stand_offset[2]))
    .bind(f64::from(part.sit_active_range))
    .bind(channel(part.color, 16))
    .bind(channel(part.color, 8))
    .bind(channel(part.color, 0))
    .bind(channel(part.color, 24))
    .bind(i64::from(part.pay_price[0]))
    .bind(i64::from(part.pay_price[1]))
    .bind(i64::from(part.pay_price[2]))
    .bind(i64::from(part.pay_price[3]))
    .bind(i64::from(part.pay_price[4]))
    .bind(STANDARD.encode(&part.texture_animation))
    .bind(STANDARD.encode(&part.particles))
    .bind(f64::from(part.camera_eye[0]))
    .bind(f64::from(part.camera_eye[1]))
    .bind(f64::from(part.camera_eye[2]))
    .bind(f64::from(part.camera_at[0]))
    .bind(f64::from(part.camera_at[1]))
    .bind(f64::from(part.camera_at[2]))
    .bind(sound)
    .bind(gain)
    .bind(bit(part.force_mouselook))
    .bind(i64::from(part.script_access_pin))
    .bind(bit(part.allowed_drop))
    .bind(bit(part.die_at_edge))
    .bind(i64::from(part.sale_price))
    .bind(i64::from(part.sale_type))
    .bind(i64::from(part.click_action))
    .bind(i64::from(part.material))
    .bind(uuid_text(part.collision_sound))
    .bind(f64::from(part.collision_sound_volume))
    .bind(bit(part.volume_detect))
    .bind(&part.media_url)
    .bind(f64::from(part.attached_pos[0]))
    .bind(f64::from(part.attached_pos[1]))
    .bind(f64::from(part.attached_pos[2]))
    .bind(part.raw.dyn_attrs.as_deref())
    .bind(i64::from(part.physics_shape_type))
    .bind(f64::from(part.density))
    .bind(f64::from(part.gravity_modifier))
    .bind(f64::from(part.friction))
    .bind(f64::from(part.restitution))
    .bind(keyframe)
    .bind(bit(part.pass_touches))
    .bind(bit(part.pass_collisions))
    .bind(i64::from(part.rotation_axis_locks))
    .bind(vehicle)
    .bind(inertia)
    .bind(i64::from(part.pseudo_crc.unwrap_or(0)))
    .bind(animations)
    .bind(part.raw.linkset_data.as_deref())
    .bind(start)
    .execute(&mut **tx)
    .await
    .map_err(store)?;
    Ok(())
}

async fn insert_shape(
    tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
    part: &ObjectPart,
) -> Result<(), ObjectError> {
    let shape = &part.shape;
    sqlx::query(
        "INSERT INTO primshapes (
            UUID, Shape, ScaleX, ScaleY, ScaleZ, PCode, PathBegin, PathEnd, PathScaleX, PathScaleY,
            PathShearX, PathShearY, PathSkew, PathCurve, PathRadiusOffset, PathRevolutions,
            PathTaperX, PathTaperY, PathTwist, PathTwistBegin, ProfileBegin, ProfileEnd,
            ProfileCurve, ProfileHollow, State, LastAttachPoint, Texture, ExtraParams, Media, MatOvrd
        ) VALUES (
            ?1, 0, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15,
            ?16, ?17, ?18, ?19, ?20, ?21, ?22, ?23, ?24, ?25, ?26, ?27, ?28, ?29
        )",
    )
    .bind(uuid_text(part.uuid))
    .bind(f64::from(shape.scale[0]))
    .bind(f64::from(shape.scale[1]))
    .bind(f64::from(shape.scale[2]))
    .bind(i64::from(shape.pcode))
    .bind(i64::from(shape.path_begin))
    .bind(i64::from(shape.path_end))
    .bind(i64::from(shape.path_scale_x))
    .bind(i64::from(shape.path_scale_y))
    .bind(i64::from(shape.path_shear_x))
    .bind(i64::from(shape.path_shear_y))
    .bind(i64::from(shape.path_skew))
    .bind(i64::from(shape.path_curve))
    .bind(i64::from(shape.path_radius_offset))
    .bind(i64::from(shape.path_revolutions))
    .bind(i64::from(shape.path_taper_x))
    .bind(i64::from(shape.path_taper_y))
    .bind(i64::from(shape.path_twist))
    .bind(i64::from(shape.path_twist_begin))
    .bind(i64::from(shape.profile_begin))
    .bind(i64::from(shape.profile_end))
    .bind(i64::from(shape.profile_curve))
    .bind(i64::from(shape.profile_hollow))
    .bind(i64::from(shape.state))
    .bind(i64::from(shape.last_attach_point))
    .bind(&shape.texture)
    .bind(&shape.extra_params)
    .bind(part.raw.media.as_deref())
    .bind(part.raw.mat_ovrd.as_deref())
    .execute(&mut **tx)
    .await
    .map_err(store)?;
    Ok(())
}

async fn insert_item(
    tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
    part: &ObjectPart,
    item: &InventoryItem,
) -> Result<(), ObjectError> {
    sqlx::query(
        "INSERT INTO primitems (
            itemID, primID, assetID, parentFolderID, invType, assetType, name, description,
            creationDate, creatorID, ownerID, lastOwnerID, groupID, nextPermissions,
            currentPermissions, basePermissions, everyonePermissions, groupPermissions, flags,
            experienceID
        ) VALUES (
            ?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, ?18, ?19, ?20
        )",
    )
    .bind(uuid_text(item.item_id))
    .bind(uuid_text(part.uuid))
    .bind(uuid_text(item.asset_id))
    .bind(uuid_text(item.parent_id))
    .bind(i64::from(item.inv_type))
    .bind(i64::from(item.asset_type))
    .bind(&item.name)
    .bind(&item.description)
    .bind(i64::from(item.creation_date))
    .bind(&item.creator_id)
    .bind(uuid_text(item.owner_id))
    .bind(uuid_text(item.last_owner_id))
    .bind(uuid_text(item.group_id))
    .bind(i64::from(item.next_permissions))
    .bind(i64::from(item.current_permissions))
    .bind(i64::from(item.base_permissions))
    .bind(i64::from(item.everyone_permissions))
    .bind(i64::from(item.group_permissions))
    .bind(i64::from(item.flags))
    .bind(uuid_text(item.experience_id))
    .execute(&mut **tx)
    .await
    .map_err(store)?;
    Ok(())
}

async fn insert_default_parcel(
    tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
    region: &str,
    parcel: &DefaultParcel,
) -> Result<(), ObjectError> {
    let bitmap = vec![0xff_u8; DEFAULT_BITMAP_LEN];
    let zero = uuid_text(Uuid::nil());
    sqlx::query(
        "INSERT INTO land (
            UUID, RegionUUID, LocalLandID, Bitmap, Name, Desc, OwnerUUID, IsGroupOwned, Area,
            AuctionID, Category, ClaimDate, ClaimPrice, GroupUUID, SalePrice, LandStatus, LandFlags,
            LandingType, MediaAutoScale, MediaTextureUUID, MediaURL, MusicURL, PassHours, PassPrice,
            SnapshotUUID, UserLocationX, UserLocationY, UserLocationZ, UserLookAtX, UserLookAtY,
            UserLookAtZ, AuthbuyerID, OtherCleanTime, Dwell, MediaType, MediaDescription, MediaSize,
            MediaLoop, ObscureMusic, ObscureMedia, SeeAVs, AnyAVSounds, GroupAVSounds, environment
        ) VALUES (
            ?1, ?2, ?3, ?4, 'Your Parcel', '', ?5, ?6, ?7, 0, 0, ?8, 0, ?9, 0, 0, ?10,
            2, 0, ?11, '', '', 0, 0, ?12, 0, 0, 0, 0, 0, 0, ?13, 0, 0, 'none/none', '', '0,0',
            0, 0, 0, 1, 1, 1, ''
        )",
    )
    .bind(uuid_text(parcel.id))
    .bind(region)
    .bind(i64::from(parcel.local_id))
    .bind(&bitmap)
    .bind(uuid_text(parcel.owner))
    .bind("False")
    .bind(DEFAULT_PARCEL_AREA)
    .bind(i64::from(parcel.claim_date))
    .bind(&zero)
    .bind(i64::from(DEFAULT_PARCEL_FLAGS))
    .bind(&zero)
    .bind(&zero)
    .bind(&zero)
    .execute(&mut **tx)
    .await
    .map_err(store)?;
    Ok(())
}

/// NULL when the stored flag matches the offset and rotation. An active target
/// at a zero offset is the state those columns do not give, so it is stored.
fn explicit_sit(part: &ObjectPart) -> Option<i32> {
    let derived = part.sit_target_position.iter().any(|value| *value != 0.0)
        || part.sit_target_rotation[0] != 0.0
        || part.sit_target_rotation[1] != 0.0
        || part.sit_target_rotation[2] != 0.0;
    if part.sit_target_active == derived {
        None
    } else if part.sit_target_active {
        Some(1)
    } else {
        Some(0)
    }
}

fn bit(value: bool) -> i64 {
    i64::from(u8::from(value))
}

fn channel(color: u32, shift: u32) -> i64 {
    i64::from(((color >> shift) & 0xff) as u8)
}

fn uuid_text(id: Uuid) -> String {
    id.as_hyphenated().to_string()
}

fn store(error: sqlx::Error) -> ObjectError {
    ObjectError::Store(error.to_string())
}

/// `quote()` of every column of the five region tables, in `cid` order.
/// Both sides of a comparison call this, so the text does not depend on which
/// process wrote the file. An empty table still has a header line.
///
/// A REAL is the one value whose SQLite text depends on the host: `quote()`
/// and `printf('%!.15g')` take their digits from an 80-bit `long double` on
/// x86 Linux and from double-double arithmetic on macOS and Windows, so even
/// the 15-digit text of a subnormal can end in a different digit. The dump
/// therefore reads each REAL as its double and writes the text itself (see
/// [`real_text`]).
pub async fn column_dump(pool: &Pool) -> Result<String, ObjectError> {
    use sqlx::Row;

    let Some(sqlite) = pool.sqlite() else {
        return Err(ObjectError::Store("connection is not SQLite".to_owned()));
    };
    const TABLES: [&str; 5] = ["prims", "primshapes", "primitems", "land", "landaccesslist"];
    let mut out = String::new();
    for table in TABLES {
        if !out.is_empty() {
            out.push('\n');
        }
        out.push_str(table);
        out.push('\n');
        let info = format!("SELECT name FROM pragma_table_info('{table}') ORDER BY cid");
        let names: Vec<String> = sqlx::query_scalar(&info)
            .fetch_all(sqlite)
            .await
            .map_err(store)?;
        if names.is_empty() {
            continue;
        }
        let exprs: Vec<String> = names
            .iter()
            .map(|name| {
                let column = quote_ident(name);
                format!("quote({column}), CASE WHEN typeof({column}) = 'real' THEN {column} END")
            })
            .collect();
        let order: Vec<String> = names.iter().map(|name| quote_ident(name)).collect();
        let sql = format!(
            "SELECT {} FROM {} ORDER BY {}",
            exprs.join(", "),
            quote_ident(table),
            order.join(", ")
        );
        let rows = sqlx::query(&sql).fetch_all(sqlite).await.map_err(store)?;
        for row in rows {
            for index in 0..names.len() {
                if index > 0 {
                    out.push('\t');
                }
                let base = index * 2;
                let real: Option<f64> = row.try_get(base + 1).map_err(store)?;
                match real {
                    Some(real) if real.is_finite() => out.push_str(&real_text(real)),
                    _ => {
                        let quoted: String = row.try_get(base).map_err(store)?;
                        out.push_str(&quoted);
                    }
                }
            }
            out.push('\n');
        }
    }
    Ok(out)
}

/// The text of one finite REAL in [`column_dump`], built from the stored
/// double alone. It is SQLite's `%!.15g` form with correctly rounded digits
/// when that reads back to the same double, as `quote()` writes it, and
/// otherwise the shortest digits that read back exactly, in `quote()`'s
/// `d.ddde-XX` form. Rust's float formatting is exact, so the text is the same
/// on every host.
fn real_text(value: f64) -> String {
    let short = sqlite_g15(value);
    if short.parse::<f64>().ok() == Some(value) {
        return short;
    }
    let (digits, exponent) = decimal_digits(&format!("{:e}", value.abs()));
    exponent_text(value < 0.0, &digits, exponent)
}

/// SQLite's `printf('%!.15g')` of a finite double: 15 significant digits,
/// fixed notation for decimal exponents -4 to 14 and `d.ddde+XX` otherwise,
/// trailing zeros dropped but at least one digit after the point. A negative
/// zero has no sign, as in SQLite.
fn sqlite_g15(value: f64) -> String {
    if value == 0.0 {
        return "0.0".to_owned();
    }
    let (digits, exponent) = decimal_digits(&format!("{:.14e}", value.abs()));
    let negative = value < 0.0;
    if !(-4..=14).contains(&exponent) {
        return exponent_text(negative, &digits, exponent);
    }
    let mut text = String::new();
    if negative {
        text.push('-');
    }
    let (whole, fraction) = if exponent < 0 {
        let zeros = "0".repeat(exponent.unsigned_abs() as usize - 1);
        ("0".to_owned(), format!("{zeros}{digits}"))
    } else {
        let split = (exponent as usize + 1).min(digits.len());
        (digits[..split].to_owned(), digits[split..].to_owned())
    };
    text.push_str(&whole);
    text.push('.');
    text.push_str(&trimmed_fraction(&fraction));
    text
}

/// The significant digits and decimal exponent of Rust's `{:e}` text of a
/// non-negative double, such as `"6.000000238418579e-1"`.
fn decimal_digits(text: &str) -> (String, i32) {
    let (mantissa, exponent) = text.split_once('e').unwrap_or((text, "0"));
    let digits: String = mantissa.chars().filter(char::is_ascii_digit).collect();
    // Rust always writes an exponent it can read back; zero stands in for none.
    let exponent = exponent.parse::<i32>().unwrap_or(0);
    (digits, exponent)
}

/// `d.ddde+XX` with trailing zeros dropped from the fraction but at least one
/// fraction digit, and at least two exponent digits, as SQLite writes it.
fn exponent_text(negative: bool, digits: &str, exponent: i32) -> String {
    let (first, rest) = digits.split_at(digits.len().min(1));
    let sign = if exponent < 0 { '-' } else { '+' };
    let minus = if negative { "-" } else { "" };
    format!(
        "{minus}{first}.{}e{sign}{:02}",
        trimmed_fraction(rest),
        exponent.unsigned_abs()
    )
}

fn trimmed_fraction(fraction: &str) -> String {
    let trimmed = fraction.trim_end_matches('0');
    if trimmed.is_empty() {
        "0".to_owned()
    } else {
        trimmed.to_owned()
    }
}

fn quote_ident(name: &str) -> String {
    format!("\"{}\"", name.replace('"', "\"\""))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn quiet() -> BackupFacts {
        BackupFacts {
            backup: true,
            deleted: false,
            in_transit: false,
            uuid_zero: false,
            temporary: false,
            selected: false,
            attachment: false,
            dirty: true,
            use_backup: true,
            forced: false,
            shutting_down: false,
            min_ticks: 100,
            max_ticks: 1_000,
            now: 100,
            last_changed: 100,
            first_changed: 100,
        }
    }

    #[test]
    fn the_frame_trigger_is_the_two_hundred_frame_default() {
        assert!(periodic_due(
            true,
            DEFAULT_BACKUP_FRAMES,
            DEFAULT_BACKUP_FRAMES
        ));
        assert!(!periodic_due(
            true,
            DEFAULT_BACKUP_FRAMES - 1,
            DEFAULT_BACKUP_FRAMES
        ));
        assert!(periodic_due(
            true,
            DEFAULT_BACKUP_FRAMES * 2,
            DEFAULT_BACKUP_FRAMES
        ));
        assert!(!periodic_due(
            false,
            DEFAULT_BACKUP_FRAMES,
            DEFAULT_BACKUP_FRAMES
        ));
        assert!(!periodic_due(true, DEFAULT_BACKUP_FRAMES, 0));
        assert_eq!(
            backup_interval(i64::try_from(DEFAULT_BACKUP_FRAMES).unwrap()).unwrap(),
            DEFAULT_BACKUP_FRAMES
        );
        assert!(backup_interval(0).is_err());
        assert!(backup_interval(-1).is_err());
        assert!(backup_interval(i64::try_from(MAX_BACKUP_FRAMES).unwrap() + 1).is_err());
    }

    #[test]
    fn a_forced_save_is_not_the_periodic_window() {
        let mut facts = quiet();
        assert!(!persists(&facts));
        facts.now = 201;
        assert!(persists(&facts));
        facts.forced = true;
        facts.now = 100;
        assert!(persists(&facts));
        facts.use_backup = false;
        assert!(!persists(&facts));
        facts.use_backup = true;
        facts.dirty = false;
        assert!(!persists(&facts));
        facts.dirty = true;
        facts.temporary = true;
        assert!(!persists(&facts));
        facts.temporary = false;
        facts.backup = false;
        assert!(!persists(&facts));
        facts.backup = true;
        facts.deleted = true;
        assert!(!persists(&facts));
        facts.deleted = false;
        facts.in_transit = true;
        assert!(!persists(&facts));
        facts.in_transit = false;
        facts.uuid_zero = true;
        assert!(!persists(&facts));
    }

    #[test]
    fn selected_and_attached_groups_wait_for_the_forced_save() {
        let mut facts = quiet();
        facts.now = 10_000;
        facts.selected = true;
        assert!(!persists(&facts));
        facts.forced = true;
        assert!(persists(&facts));
        facts.forced = false;
        facts.selected = false;
        facts.attachment = true;
        assert!(!persists(&facts));
        facts.forced = true;
        assert!(persists(&facts));
        facts.forced = false;
        facts.attachment = false;
        facts.shutting_down = true;
        facts.now = 100;
        assert!(persists(&facts));
        facts.selected = true;
        assert!(!persists(&facts));
    }

    #[test]
    fn an_empty_region_uses_the_float_factor_of_two() {
        let min = DEFAULT_MIN_SECONDS * TICKS_PER_SECOND;
        let max = DEFAULT_MAX_SECONDS * TICKS_PER_SECOND;
        assert_eq!(persist_window(min, max, false), (min, max));
        let (empty_min, empty_max) = persist_window(min, max, true);
        assert_eq!(empty_min, (min as f32 * 2.0) as i64);
        assert_eq!(empty_max, (max as f32 * 2.0) as i64);
        let mut facts = quiet();
        facts.min_ticks = empty_min;
        facts.max_ticks = empty_max;
        facts.last_changed = 0;
        facts.first_changed = 0;
        facts.now = empty_min + 1;
        assert!(!persists(&facts));
        facts.last_changed = 1;
        facts.first_changed = 1;
        facts.now = empty_min + 1;
        assert!(!persists(&facts));
        facts.now = empty_min + 2;
        assert!(persists(&facts));
        facts.min_ticks = 0;
        facts.max_ticks = 0;
        facts.last_changed = 1;
        facts.first_changed = 1;
        facts.now = min + 1;
        assert!(!persists(&facts));
        facts.now = min + 2;
        assert!(persists(&facts));
    }

    #[test]
    fn a_real_dump_is_the_same_on_every_host() {
        let value = f64::from(0.6_f32);
        // `%!.15g` does not read back, so x86 Linux and macOS `quote()` differ.
        assert_eq!(real_text(value), "6.000000238418579e-01");
        assert_eq!(real_text(-value), "-6.000000238418579e-01");
        // The 15-digit text of this subnormal ends in 6 with an 80-bit
        // `long double` and in 5 with double-double arithmetic; both read
        // back, so the dump must not take either from SQLite.
        let subnormal = f64::from_bits(0xc9);
        assert_eq!(real_text(subnormal), "9.93071948140906e-322");
        assert_eq!(real_text(5e-324), "4.94065645841247e-324");
        assert_eq!(real_text(1.5e300), "1.5e+300");
        assert_eq!(real_text(-0.0), "0.0");
    }

    #[test]
    fn the_real_text_is_sqlite_fifteen_digit_g() {
        // Each expected text is `printf('%!.15g', x)` from SQLite 3.54.
        for (value, text) in [
            (1e15, "1.0e+15"),
            (1e16, "1.0e+16"),
            (1.5e17, "1.5e+17"),
            (1e14, "100000000000000.0"),
            (123_456_789_012_345_680.0, "1.23456789012346e+17"),
            (1e-4, "0.0001"),
            (1.25e-5, "1.25e-05"),
            (0.0, "0.0"),
            (-0.0, "0.0"),
            (0.1, "0.1"),
            (1e100, "1.0e+100"),
            (999_999_999_999_999.4, "999999999999999.0"),
            (9_999_999_999_999_995.0, "1.0e+16"),
            (128.0, "128.0"),
            (0.25, "0.25"),
            (-2.5, "-2.5"),
        ] {
            assert_eq!(sqlite_g15(value), text, "{value:e}");
        }
    }

    #[test]
    fn the_default_parcel_is_the_256_metre_constructor() {
        assert_eq!(DEFAULT_PARCEL_FLAGS, 671_096_907);
        assert_eq!(DEFAULT_PARCEL_AREA, 65_536);
        assert_eq!(DEFAULT_BITMAP_LEN, 512);
    }

    const REGION: &str = "00000000-0000-0000-0000-000000000074";

    fn fixture_dir() -> std::path::PathBuf {
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/persist")
    }

    async fn open_copy(name: &str) -> (ferroan_testkit::TempDir, ferroan_db::Pool) {
        let dir = ferroan_testkit::TempDir::new(&format!("ferroan-persist-{name}"));
        let path = dir.path().join("store.db");
        std::fs::copy(fixture_dir().join("seeded.db"), &path).unwrap();
        let connection = format!("Data Source={};Version=3", path.display());
        let pool =
            ferroan_db::Pool::open(ferroan_db::Backend::Sqlite, &connection, &["RegionStore"])
                .await
                .unwrap();
        (dir, pool)
    }

    #[tokio::test]
    async fn a_dirty_save_matches_the_pin9_column_dump() {
        let expected = std::fs::read_to_string(fixture_dir().join("edited-columns.txt")).unwrap();
        let (dir, pool) = open_copy("dirty").await;
        let region = Uuid::parse_str(REGION).unwrap();
        let mut groups = crate::objects::load_objects(&pool, region).await.unwrap();
        pool.close().await;
        let live = groups.clone();
        assert_eq!(live[0].parts[0].pseudo_crc, Some(7401));
        assert_eq!(live[0].parts[1].pseudo_crc, Some(7402));
        let group = groups.first_mut().unwrap();
        group.parts[0].name = "edited root".to_owned();
        stamp_backup_copy(group, || BACKUP_COPY_TICKS);
        assert_eq!(live[0].parts[0].pseudo_crc, Some(7401));
        assert_eq!(live[0].parts[1].pseudo_crc, Some(7402));
        let connection = format!("Data Source={}/store.db;Version=3", dir.path().display());
        let pool =
            ferroan_db::Pool::open(ferroan_db::Backend::Sqlite, &connection, &["RegionStore"])
                .await
                .unwrap();
        save_groups(&pool, region, &groups).await.unwrap();
        pool.close().await;
        let pool =
            ferroan_db::Pool::open(ferroan_db::Backend::Sqlite, &connection, &["RegionStore"])
                .await
                .unwrap();
        let reloaded = crate::objects::load_objects(&pool, region).await.unwrap();
        let stamped = Some(backup_copy_crc(BACKUP_COPY_TICKS));
        assert_eq!(reloaded[0].parts[0].name, "edited root");
        assert_eq!(reloaded[0].parts[0].pseudo_crc, stamped);
        assert_eq!(reloaded[0].parts[1].pseudo_crc, stamped);
        let dump = column_dump(&pool).await.unwrap();
        pool.close().await;
        assert_eq!(dump, expected);
    }

    #[tokio::test]
    async fn a_backup_copy_reopens_a_separate_clock_reading_for_each_part() {
        let (dir, pool) = open_copy("per-part-crc").await;
        let region = Uuid::parse_str(REGION).unwrap();
        let mut groups = crate::objects::load_objects(&pool, region).await.unwrap();
        pool.close().await;
        let live = groups.clone();
        let group = groups.first_mut().unwrap();
        let first = BACKUP_COPY_TICKS;
        let second = BACKUP_COPY_TICKS + 1;
        let mut step = 0i64;
        stamp_backup_copy(group, || {
            let tick = if step == 0 { first } else { second };
            step += 1;
            tick
        });
        assert_eq!(step, 2);
        assert_eq!(live[0].parts[0].pseudo_crc, Some(7401));
        assert_eq!(live[0].parts[1].pseudo_crc, Some(7402));
        let connection = format!("Data Source={}/store.db;Version=3", dir.path().display());
        let pool =
            ferroan_db::Pool::open(ferroan_db::Backend::Sqlite, &connection, &["RegionStore"])
                .await
                .unwrap();
        save_groups(&pool, region, &groups).await.unwrap();
        pool.close().await;
        let pool =
            ferroan_db::Pool::open(ferroan_db::Backend::Sqlite, &connection, &["RegionStore"])
                .await
                .unwrap();
        let reloaded = crate::objects::load_objects(&pool, region).await.unwrap();
        pool.close().await;
        assert_eq!(
            reloaded[0].parts[0].pseudo_crc,
            Some(backup_copy_crc(first))
        );
        assert_eq!(
            reloaded[0].parts[1].pseudo_crc,
            Some(backup_copy_crc(second))
        );
        assert_ne!(backup_copy_crc(first), backup_copy_crc(second));
    }

    #[tokio::test]
    async fn sopanims_stays_null_and_a_departed_part_remains() {
        let (_dir, pool) = open_copy("rows").await;
        let region = Uuid::parse_str(REGION).unwrap();
        let sqlite = pool.sqlite().unwrap();
        let before: Option<Vec<u8>> = sqlx::query_scalar("SELECT sopanims FROM prims LIMIT 1")
            .fetch_one(sqlite)
            .await
            .unwrap();
        assert!(before.is_none());
        let groups = crate::objects::load_objects(&pool, region).await.unwrap();
        let child = groups[0].parts[1].uuid;
        let root_only = ObjectGroup {
            from_item_id: groups[0].from_item_id,
            rez_parameter: groups[0].rez_parameter.clone(),
            parts: vec![groups[0].parts[0].clone()],
        };
        save_groups(&pool, region, &[root_only]).await.unwrap();
        let sqlite = pool.sqlite().unwrap();
        let anim: Option<Vec<u8>> =
            sqlx::query_scalar("SELECT sopanims FROM prims WHERE UUID = ?1")
                .bind(uuid_text(groups[0].parts[0].uuid))
                .fetch_one(sqlite)
                .await
                .unwrap();
        assert!(anim.is_none());
        let still: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM prims WHERE UUID = ?1")
            .bind(uuid_text(child))
            .fetch_one(sqlite)
            .await
            .unwrap();
        assert_eq!(still, 1);
        let moved = ObjectGroup {
            from_item_id: Uuid::nil(),
            rez_parameter: None,
            parts: vec![groups[0].parts[1].clone()],
        };
        save_groups(&pool, region, &[moved]).await.unwrap();
        let group_id: String = sqlx::query_scalar("SELECT SceneGroupID FROM prims WHERE UUID = ?1")
            .bind(uuid_text(child))
            .fetch_one(sqlite)
            .await
            .unwrap();
        assert_eq!(group_id, uuid_text(child));
        let root_left: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM prims WHERE UUID = ?1")
            .bind(uuid_text(groups[0].parts[0].uuid))
            .fetch_one(sqlite)
            .await
            .unwrap();
        assert_eq!(root_left, 1);
        pool.close().await;
    }

    fn forced_policy() -> BackupPolicy {
        BackupPolicy {
            use_backup: true,
            periodic: true,
            every_n_frames: 200,
            min_ticks: 1,
            max_ticks: 1,
        }
    }

    fn admit_loaded(groups: Vec<crate::ObjectGroup>) -> crate::stored_scene::StoredScene {
        let mut next = 10u32;
        crate::stored_scene::StoredScene::admit(
            std::sync::Arc::new(groups),
            None,
            crate::PhysicsScaleLimits::default(),
            true,
            false,
            || {
                let id = next;
                next += 1;
                id
            },
        )
    }

    async fn reopen_batch(dir: &std::path::Path, batch: &BackupBatch) -> Vec<crate::ObjectGroup> {
        let path = dir.join("store.db");
        let connection = format!("Data Source={};Version=3", path.display());
        let region = Uuid::parse_str(REGION).unwrap();
        let pool =
            ferroan_db::Pool::open(ferroan_db::Backend::Sqlite, &connection, &["RegionStore"])
                .await
                .unwrap();
        save_groups(&pool, region, &batch.save).await.unwrap();
        for uuid in &batch.delete {
            remove_group(&pool, region, *uuid).await.unwrap();
        }
        pool.close().await;
        let pool =
            ferroan_db::Pool::open(ferroan_db::Backend::Sqlite, &connection, &["RegionStore"])
                .await
                .unwrap();
        let groups = crate::objects::load_objects(&pool, region).await.unwrap();
        pool.close().await;
        groups
    }

    #[tokio::test]
    async fn an_extra_physics_block_does_not_delete_the_stored_group() {
        let (dir, pool) = open_copy("extra-physics").await;
        let region = Uuid::parse_str(REGION).unwrap();
        let groups = crate::objects::load_objects(&pool, region).await.unwrap();
        pool.close().await;
        let scene = admit_loaded(groups);
        let id = scene.groups[0].parts[0].local_id;
        scene.apply_flag_edit(&crate::prim_flags::PrimFlagEdit::Flags {
            local_id: id,
            use_physics: false,
            temporary: true,
            phantom: false,
            extra: Some(crate::prim_flags::ExtraPhysics {
                shape_type: 0,
                density: 1000.0,
                friction: 0.6,
                restitution: 0.5,
                gravity_multiplier: 1.0,
            }),
        });
        assert!(scene.take_pending_deletes().is_empty());
        let prepared = scene.collect_backup(i64::MAX, &forced_policy(), true, true, &mut || 0);
        assert!(prepared.batch.delete.is_empty());
        let stored = reopen_batch(dir.path(), &prepared.batch).await;
        assert_eq!(stored.len(), 1);
        assert_eq!(stored[0].parts.len(), 2);
        assert!(
            stored[0]
                .parts
                .iter()
                .all(|part| part.flags & 0x2000_0000 == 0)
        );
    }

    #[tokio::test]
    async fn a_restored_permanent_group_survives_the_writer() {
        let (dir, pool) = open_copy("permanent").await;
        let region = Uuid::parse_str(REGION).unwrap();
        let groups = crate::objects::load_objects(&pool, region).await.unwrap();
        pool.close().await;
        let scene = admit_loaded(groups);
        let id = scene.groups[0].parts[0].local_id;
        let uuid = scene.groups[0].parts[0].uuid;
        scene.apply_flag_edit(&crate::prim_flags::PrimFlagEdit::Flags {
            local_id: id,
            use_physics: false,
            temporary: true,
            phantom: false,
            extra: None,
        });
        let queued = scene.take_pending_deletes();
        assert_eq!(queued, vec![uuid]);
        scene.restore_deletes(&queued);
        scene.apply_flag_edit(&crate::prim_flags::PrimFlagEdit::Flags {
            local_id: id,
            use_physics: false,
            temporary: false,
            phantom: false,
            extra: None,
        });
        assert!(scene.set_text(id, Some("edited root".to_owned()), None));
        scene.restore_deletes(&queued);
        let prepared = scene.collect_backup(i64::MAX, &forced_policy(), true, true, &mut || 0);
        assert!(!prepared.batch.delete.contains(&uuid));
        assert_eq!(prepared.batch.save[0].parts[0].name, "edited root");
        let stored = reopen_batch(dir.path(), &prepared.batch).await;
        assert_eq!(stored.len(), 1);
        assert_eq!(stored[0].parts.len(), 2);
        assert!(
            stored[0]
                .parts
                .iter()
                .any(|part| part.name == "edited root")
        );
        assert!(
            stored[0]
                .parts
                .iter()
                .all(|part| part.flags & 0x2000_0000 == 0)
        );
    }

    /// Q573: a `SetInertiaData` override survives a full backup cycle. The
    /// set itself does not dirty the group (the pin's probe recorded
    /// `HasGroupChanged` false for every case), so a legitimate edit drags
    /// the value into the backup: the parsed one and the exact cell text the
    /// pin's `ToXml2` recorded. The set addresses a child, and the backup
    /// still carries it on the root's row, as the group-level C# method
    /// stores it on `RootPart`. A negative-mass clear from the root nulls the
    /// stored override; the writer then spells the column empty and the
    /// reload reads it back as no value at all.
    #[tokio::test]
    async fn an_inertia_override_round_trips_and_a_clear_empties_the_column() {
        let (dir, pool) = open_copy("inertia").await;
        let region = Uuid::parse_str(REGION).unwrap();
        let groups = crate::objects::load_objects(&pool, region).await.unwrap();
        pool.close().await;
        let scene = admit_loaded(groups);
        let root = scene.groups[0].parts[0].local_id;
        let child = scene.groups[0].parts[1].local_id;
        let fixture: serde_json::Value = serde_json::from_str(
            &std::fs::read_to_string(
                std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                    .join("../../fixtures/regionstore/inertia.json"),
            )
            .unwrap(),
        )
        .unwrap();
        let le = |hex: &str| {
            let bytes: Vec<u8> = (0..hex.len() / 2)
                .map(|i| u8::from_str_radix(&hex[2 * i..2 * i + 2], 16).unwrap())
                .collect();
            f32::from_bits(u32::from_le_bytes(bytes.try_into().unwrap()))
        };
        let le3 = |values: &serde_json::Value| {
            let array = values.as_array().unwrap();
            [
                le(array[0].as_str().unwrap()),
                le(array[1].as_str().unwrap()),
                le(array[2].as_str().unwrap()),
            ]
        };
        let le4 = |values: &serde_json::Value| {
            let array = values.as_array().unwrap();
            [
                le(array[0].as_str().unwrap()),
                le(array[1].as_str().unwrap()),
                le(array[2].as_str().unwrap()),
                le(array[3].as_str().unwrap()),
            ]
        };
        let row = fixture["sets"]
            .as_array()
            .unwrap()
            .iter()
            .find(|set| set["name"] == "row-values")
            .unwrap();
        let data = crate::PhysicsInertia {
            mass: le(row["input"]["mass"].as_str().unwrap()),
            center: le3(&row["input"]["center"]),
            inertia: le3(&row["input"]["inertia"]),
            rotation: le4(&row["input"]["aux"]),
        };
        // The set addresses a child: the group-level C# method stores on the
        // root's row, so the backup has to carry it there.
        assert!(scene.set_inertia_data(child, &data).is_some());
        assert_eq!(
            scene.changed_ticks_for_test(root),
            0,
            "the set does not dirty"
        );
        // A legitimate edit carries the override into the backup.
        assert!(scene.set_text(root, None, Some("edited".to_owned())));
        let prepared = scene.collect_backup(i64::MAX, &forced_policy(), true, true, &mut || 0);
        let stored = reopen_batch(dir.path(), &prepared.batch).await;
        assert_eq!(stored.len(), 1);
        let part = &stored[0].parts[0];
        assert_eq!(part.phys_inertia, Some(data.clone()), "the parsed value");
        assert_eq!(
            part.raw.phys_inertia.as_deref(),
            row["store_cell"].as_str(),
            "the cell text is the recorded ToXml2"
        );
        // A clear: negative mass nulls the stored override.
        let cleared = crate::PhysicsInertia {
            mass: -1.0,
            ..data.clone()
        };
        assert!(scene.set_inertia_data(root, &cleared).is_some());
        assert!(scene.set_text(root, None, Some("edited again".to_owned())));
        let prepared = scene.collect_backup(i64::MAX, &forced_policy(), true, true, &mut || 0);
        let stored = reopen_batch(dir.path(), &prepared.batch).await;
        assert_eq!(stored.len(), 1);
        let part = &stored[0].parts[0];
        assert_eq!(part.phys_inertia, None, "the cleared override");
        assert_eq!(
            part.raw.phys_inertia.as_deref(),
            Some(""),
            "the writer spells a null column empty"
        );
    }
}
